//! `ahwp paper anonymize` (#603): blind-review findings scan and scrubbed copy.
//!
//! The command reports first. Without `-o` it writes nothing and lists every finding:
//! - document summary values that name a person;
//! - document history, memos and change-tracking authors;
//! - paragraphs in the author, affiliation, acknowledgement and bio roles of a paper map;
//! - literal matches of the supplied names, emails and ORCIDs, with paragraph addresses;
//! - a supplied name in the file name.
//!
//! With `-o` it writes a scrubbed copy and never touches the input:
//! 1. the native edit pipeline removes the top-level role paragraphs and the exact supplied
//!    strings into a private staged file;
//! 2. the existing `redact --metadata-only` path clears the summary from that file and
//!    publishes the output atomically (it refuses history, memos and change-tracking authors,
//!    which this command cannot clear either);
//! 3. the output is validated and scanned again.
//!
//! Unmapped self-identifying text is reported, never deleted. The exit code is 1 when findings
//! remain in the scanned file (the output when written), so a submission script can gate on it.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use hwp_cli::paper_map::{PaperMap, PaperRole};
use hwp_model::{Control, Document, HwpChar, Paragraph};
use serde_json::{Value, json};

use crate::commands::{cat, edit, paper_front_matter, redact};
use crate::format::{FileFormat, detect};

/// The map roles whose paragraphs identify the authors (#603 decisions).
const IDENTIFYING_ROLES: [PaperRole; 7] = [
    PaperRole::Author,
    PaperRole::AuthorEn,
    PaperRole::Affiliation,
    PaperRole::AffiliationEn,
    PaperRole::Acknowledgement,
    PaperRole::BioHeading,
    PaperRole::Bio,
];

pub struct AnonymizeRequest<'a> {
    pub input: &'a Path,
    pub map: Option<&'a Path>,
    pub names: &'a [String],
    pub from: Option<&'a Path>,
    pub output: Option<&'a Path>,
    pub json: bool,
}

/// One paragraph found by the scan: its address and, for a top-level paragraph, its index.
struct Located {
    address: String,
    section: usize,
    /// `Some(index)` for a top-level paragraph, which the scrub can delete.
    top_level: Option<usize>,
}

pub fn run(request: &AnonymizeRequest<'_>) -> anyhow::Result<()> {
    let names = needles(request)?;
    let map = request
        .map
        .map(|path| -> anyhow::Result<PaperMap> {
            let bytes = std::fs::read(path).with_context(|| {
                format!(
                    "논문 맵을 열 수 없습니다: {}. ahwp paper inspect -o로 만든 paper-map-v1 파일을 지정하세요",
                    path.display()
                )
            })?;
            serde_json::from_slice(&bytes).with_context(|| {
                format!(
                    "논문 맵이 paper-map-v1 형식이 아닙니다: {}. ahwp paper inspect -o로 다시 만드세요",
                    path.display()
                )
            })
        })
        .transpose()?;
    let format = detect(request.input)?;

    let mut scrubbed = Value::Null;
    let scanned: PathBuf = if let Some(output) = request.output {
        crate::commands::output::reject_output_aliases(output, &[request.input])?;
        scrubbed = scrub(request.input, output, format, map.as_ref(), &names)?;
        let validation = crate::commands::validate::validate_json(output);
        if validation["valid"] != Value::Bool(true) {
            anyhow::bail!(
                "익명화 출력이 구조 검증을 통과하지 못했습니다: {}. {}",
                output.display(),
                validation["errors"]
            );
        }
        output.to_owned()
    } else {
        request.input.to_owned()
    };

    let doc = cat::load_document(&scanned)?;
    let (findings, unresolved) = scan(&scanned, &doc, format, map.as_ref(), &names)?;
    let report = json!({
        "contract": "anonymize-report-v1",
        "input": request.input.display().to_string(),
        "output": request.output.map(|path| path.display().to_string()),
        "needles": names.len(),
        "unresolved_roles": unresolved,
        "scrubbed": scrubbed,
        "findings": findings,
        "clean": findings.is_empty(),
    });
    if request.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_human(&report, &names);
    }
    if !findings.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// The supplied names, emails and ORCIDs: `--names` (comma-separated) then `--from`, without
/// empty entries or duplicates.
fn needles(request: &AnonymizeRequest<'_>) -> anyhow::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    let mut push = |name: &str| {
        let name = name.trim();
        if !name.is_empty() && !names.iter().any(|seen| seen == name) {
            names.push(name.to_owned());
        }
    };
    for name in request.names {
        push(name);
    }
    if let Some(from) = request.from {
        let markdown = std::fs::read_to_string(from).with_context(|| {
            format!(
                "원고를 열 수 없습니다: {}. --from에는 front matter가 있는 Markdown 원고를 지정하세요",
                from.display()
            )
        })?;
        for name in paper_front_matter::author_identifiers(&markdown)? {
            push(&name);
        }
    }
    Ok(names)
}

/// The DocInfo style ids of the identifying roles. A map role whose style is not in this
/// document under the same id and name is unresolved: its paragraphs cannot be told apart.
fn role_styles(doc: &Document, map: Option<&PaperMap>) -> (Vec<(PaperRole, u16)>, Vec<Value>) {
    let (mut styles, mut unresolved) = (Vec::new(), Vec::new());
    let Some(map) = map else {
        return (styles, unresolved);
    };
    for role in IDENTIFYING_ROLES {
        let Some(proposal) = map.roles.get(&role) else {
            continue;
        };
        let style = &proposal.style;
        match doc.header.styles.get(style.id) {
            Some(found) if found.name == style.name => styles.push((role, style.id as u16)),
            _ => unresolved.push(role_name(role)),
        }
    }
    (styles, unresolved)
}

fn role_name(role: PaperRole) -> Value {
    serde_json::to_value(role).unwrap_or(Value::Null)
}

/// Every paragraph in document order (body, table cells, text-box and note lists), with the
/// address `ahwp edit` resolves.
fn paragraphs(doc: &Document) -> Vec<(Located, &Paragraph)> {
    fn walk<'d>(
        para: &'d Paragraph,
        section: usize,
        path: &mut Vec<usize>,
        out: &mut Vec<(Located, &'d Paragraph)>,
    ) {
        let address = std::iter::once(section)
            .chain(path.iter().copied())
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(".");
        out.push((
            Located {
                address,
                section,
                top_level: (path.len() == 1).then(|| path[0]),
            },
            para,
        ));
        for (control_index, control) in para.controls.iter().enumerate() {
            match control {
                Control::Table(table) => {
                    for (cell_index, cell) in table.cells.iter().enumerate() {
                        for (p, child) in cell.paragraphs.iter().enumerate() {
                            path.extend([control_index, cell_index, p]);
                            walk(child, section, path, out);
                            path.truncate(path.len() - 3);
                        }
                    }
                }
                Control::Generic(generic) => {
                    let lists = generic.paragraph_lists.iter();
                    for (seq, child) in lists.flat_map(|l| l.paragraphs.iter()).enumerate() {
                        path.extend([control_index, seq]);
                        walk(child, section, path, out);
                        path.truncate(path.len() - 2);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for (s, section) in doc.sections.iter().enumerate() {
        for (p, para) in section.paragraphs.iter().enumerate() {
            walk(para, s, &mut vec![p], &mut out);
        }
    }
    out
}

fn para_text(para: &Paragraph) -> String {
    para.chars
        .iter()
        .filter_map(|ch| match ch {
            HwpChar::Text(c) => Some(*c),
            _ => None,
        })
        .collect()
}

/// The findings in `path` and the map roles it could not resolve. Values never appear in a
/// finding: a literal match carries the index of the supplied string instead.
fn scan(
    path: &Path,
    doc: &Document,
    format: FileFormat,
    map: Option<&PaperMap>,
    names: &[String],
) -> anyhow::Result<(Vec<Value>, Vec<Value>)> {
    let mut findings = Vec::new();
    let meta = &doc.metadata;
    let named = |text: &Option<String>| {
        text.as_deref()
            .is_some_and(|text| names.iter().any(|name| text.contains(name.as_str())))
    };
    let author_set = |text: &Option<String>| {
        text.as_deref()
            .is_some_and(|text| !text.trim().is_empty() && text != "hwp-cli")
    };
    for (field, present) in [
        ("author", author_set(&meta.author)),
        ("last_saved_by", author_set(&meta.last_saved_by)),
        ("title", named(&meta.title)),
        ("subject", named(&meta.subject)),
        ("keywords", named(&meta.keywords)),
        (
            "description",
            meta.description
                .as_deref()
                .is_some_and(|d| !d.trim().is_empty()),
        ),
    ] {
        if present {
            findings.push(json!({"kind": "summary", "field": field}));
        }
    }
    let locations = redact::name_locations(path, doc, format).map_err(|_| {
        anyhow::anyhow!(
            "문서 이력·메모·변경 추적 작성자가 있는지 끝까지 확인하지 못했습니다: {}. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요",
            path.display()
        )
    })?;
    for (kind, count) in locations {
        findings.push(json!({"kind": kind, "count": count}));
    }
    let (styles, unresolved) = role_styles(doc, map);
    for (located, para) in paragraphs(doc) {
        if let Some((role, _)) = styles.iter().find(|(_, id)| para.style.0 == *id)
            && !para_text(para).trim().is_empty()
        {
            findings.push(json!({
                "kind": "role_paragraph",
                "role": role_name(*role),
                "address": located.address,
            }));
        }
        let text = para_text(para);
        for (needle, name) in names.iter().enumerate() {
            let occurrences = text.matches(name.as_str()).count();
            if occurrences > 0 {
                findings.push(json!({
                    "kind": "literal",
                    "needle": needle,
                    "address": located.address,
                    "occurrences": occurrences,
                }));
            }
        }
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    for (needle, name) in names.iter().enumerate() {
        if file_name.contains(name.as_str()) {
            findings.push(json!({"kind": "file_name", "needle": needle}));
        }
    }
    Ok((findings, unresolved))
}

/// Writes the scrubbed copy and returns what was removed.
fn scrub(
    input: &Path,
    output: &Path,
    format: FileFormat,
    map: Option<&PaperMap>,
    names: &[String],
) -> anyhow::Result<Value> {
    let doc = cat::load_document(input)?;
    let blocked = redact::name_locations(input, &doc, format).map_err(|_| {
        anyhow::anyhow!(
            "문서 이력·메모·변경 추적 작성자가 있는지 끝까지 확인하지 못해 출력을 쓰지 않습니다: {}. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요",
            input.display()
        )
    })?;
    if !blocked.is_empty() {
        let kinds = blocked
            .iter()
            .map(|(kind, n)| format!("{kind} {n}건"))
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::bail!(
            "이름이 남을 수 있지만 이 명령으로 지울 수 없는 위치가 있어 출력을 쓰지 않습니다 ({kinds}). \
             한컴에서 사본의 문서 이력·메모·변경 추적을 지운 뒤 그 사본으로 다시 실행하세요"
        );
    }

    let (styles, _) = role_styles(&doc, map);
    let mut deletes: Vec<(usize, usize)> = paragraphs(&doc)
        .into_iter()
        .filter(|(_, para)| styles.iter().any(|(_, id)| para.style.0 == *id))
        .filter_map(|(located, _)| located.top_level.map(|p| (located.section, p)))
        .collect();
    // Delete from the end so earlier addresses stay valid.
    deletes.sort_unstable_by(|a, b| b.cmp(a));
    deletes.dedup();
    let body_text: String = paragraphs(&doc)
        .iter()
        .map(|(_, para)| para_text(para))
        .collect::<Vec<_>>()
        .join("\n");
    // Longest first, so a name is not left half-removed by a shorter one it contains.
    let mut present: Vec<&String> = names
        .iter()
        .filter(|name| body_text.contains(name.as_str()))
        .collect();
    present.sort_by_key(|name| std::cmp::Reverse(name.chars().count()));

    let mut operations = Vec::new();
    for name in &present {
        operations.push(edit::TypedEditOperation::Replace {
            from: (*name).clone(),
            to: String::new(),
            address: None,
        });
    }
    for (section, paragraph) in &deletes {
        operations.push(edit::TypedEditOperation::DeletePara {
            matching: String::new(),
            address: Some(hwp_convert::address::Address {
                section: *section,
                indices: vec![*paragraph],
                checksum: None,
                chars: None,
            }),
        });
    }

    let staged = staged_path(output, format);
    let _cleanup = RemoveOnDrop(staged.clone());
    let metadata_source = if operations.is_empty() {
        input
    } else {
        let plan =
            edit::EditPlan::from_typed(operations, false, false, false, None, Default::default());
        edit::execute(input, &staged, &plan)?;
        staged.as_path()
    };
    let redact_report = redact::execute(&redact::RedactRequest {
        input: metadata_source,
        output,
        options: hwp_convert::redact::RedactOptions {
            scrub_names: names.to_vec(),
            ..Default::default()
        },
        metadata: redact::MetadataMode::Only,
        report: None,
        dry_run: false,
        verify: false,
        print_dry_run_report: false,
    })?;
    Ok(json!({
        "deleted_paragraphs": deletes.len(),
        "removed_strings": present.len(),
        "metadata": redact_report.get("metadata").cloned().unwrap_or(Value::Null),
    }))
}

/// A private sibling of the output for the edit stage, with the input's extension.
fn staged_path(output: &Path, format: FileFormat) -> PathBuf {
    let ext = match format {
        FileFormat::Hwp5 => "hwp",
        FileFormat::Hwpx => "hwpx",
    };
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    dir.join(format!(".ahwp-anonymize-{}.{ext}", std::process::id()))
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn print_human(report: &Value, names: &[String]) {
    let findings = report["findings"].as_array().cloned().unwrap_or_default();
    if let Some(output) = report["output"].as_str() {
        eprintln!("익명화 사본 저장: {output}");
    }
    for role in report["unresolved_roles"].as_array().into_iter().flatten() {
        println!(
            "맵 역할 {}의 스타일이 이 문서에 없어 해당 문단을 찾지 못했습니다",
            role.as_str().unwrap_or_default()
        );
    }
    for finding in &findings {
        let needle = |key: &str| {
            finding[key]
                .as_u64()
                .and_then(|i| names.get(i as usize))
                .cloned()
                .unwrap_or_default()
        };
        let line = match finding["kind"].as_str().unwrap_or_default() {
            "summary" => format!(
                "문서 정보 {} 항목에 값이 있습니다",
                finding["field"].as_str().unwrap_or_default()
            ),
            "role_paragraph" => format!(
                "{} 역할 문단: at {}",
                finding["role"].as_str().unwrap_or_default(),
                finding["address"].as_str().unwrap_or_default()
            ),
            "literal" => format!(
                "\"{}\" {}회: at {}",
                needle("needle"),
                finding["occurrences"],
                finding["address"].as_str().unwrap_or_default()
            ),
            "file_name" => format!("파일 이름에 \"{}\"이(가) 있습니다", needle("needle")),
            kind => format!("{kind} {}건", finding["count"]),
        };
        println!("{line}");
    }
    if findings.is_empty() {
        println!("익명화 검출 없음");
    } else {
        println!(
            "익명화 검출 {}건 (지정한 역할 밖의 신원 정보는 보고만 하고 지우지 않습니다)",
            findings.len()
        );
    }
}
