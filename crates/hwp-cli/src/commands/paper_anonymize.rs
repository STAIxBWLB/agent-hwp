//! `ahwp paper anonymize` (#603): blind-review findings scan and scrubbed copy.
//!
//! The command reports first. Without `-o` it writes nothing and lists every finding:
//! - document summary values that name a person, and any description;
//! - document history, memos and change-tracking authors;
//! - paragraphs in the author, affiliation, acknowledgement and bio roles of a paper map;
//! - literal matches of the supplied names, emails and ORCIDs, with paragraph addresses;
//! - places that hold a match or a role paragraph but have no edit address (captions, raw-backed
//!   lists), reported as unsupported locations;
//! - a supplied string in the preview text or anywhere else in the stored bytes, and a stored
//!   preview image, whose pixels no scan can read (a regenerated one is trusted);
//! - a supplied string in the file name.
//!
//! With `-o` it writes a scrubbed copy and never touches the input. Every stage runs inside the
//! shared output helper's owner-only staging workspace, removed afterwards:
//! 1. the model drops the role paragraphs and the exact supplied strings, and redact's
//!    source-preserving writer (`write_masked`) writes it, regenerating both previews from the
//!    scrubbed model, so no stale preview survives. The HWPX path rebuilds the changed sections
//!    from the model and never rewrites raw XML;
//! 2. the existing `redact --metadata-only` path applies the anonymize policy to the summary;
//! 3. the candidate is staged beside the destination, validated with `ahwp validate` and
//!    rescanned there; only then is it published. A failure leaves an existing destination as
//!    it was.
//!
//! Unmapped self-identifying text is reported, never deleted. The exit code is 1 when findings
//! remain or a map role could not be resolved, so a submission script can gate on it. Findings
//! refer to identifiers by index. The JSON input and output fields contain the caller's paths.

use std::cell::RefCell;
use std::path::Path;

use anyhow::Context as _;
use hwp_cli::paper_map::{PaperMap, PaperRole};
use hwp_convert::segment_id::SegmentPath;
use hwp_model::{Control, Document, HwpChar, Paragraph};
use serde_json::{Value, json};

use crate::commands::{cat, paper_front_matter, redact};
use crate::format::{FileFormat, detect};

/// The map roles whose paragraphs identify the authors (#603 decisions).
pub(crate) const IDENTIFYING_ROLES: [PaperRole; 7] = [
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

/// Where a paragraph sits: an `ahwp edit` address, or a location without one.
#[derive(Clone)]
enum Place {
    /// `section.paragraph[.control.cell.paragraph | .control.seq ...]`.
    Address(SegmentPath),
    /// A caption or raw-backed list, with the host paragraph's path.
    Unsupported {
        location: &'static str,
        host: SegmentPath,
    },
}

fn path_text(path: &SegmentPath) -> String {
    std::iter::once(path.section)
        .chain(path.indices.iter().copied())
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(".")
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

    let destination_findings = request
        .output
        .map_or_else(Vec::new, |output| file_name_findings(output, &names));
    let mut published = request.output.is_some();
    let (scrubbed, scan_result) = if !destination_findings.is_empty() {
        published = false;
        eprintln!(
            "출력 파일 이름에 식별자가 있어 출력을 쓰지 않았습니다. 다른 -o 이름을 지정하세요"
        );
        let (mut findings, unresolved) = scan_file(
            request.input,
            request.input,
            format,
            map.as_ref(),
            &names,
            false,
        )?;
        findings.extend(destination_findings);
        (Value::Null, (findings, unresolved))
    } else if let Some(output) = request.output {
        let inputs: Vec<_> = [Some(request.input), request.from, request.map]
            .into_iter()
            .flatten()
            .collect();
        crate::commands::output::reject_output_aliases(output, &inputs)?;
        let scanned = RefCell::new(None);
        let written = crate::commands::output::write_validated(
            crate::commands::output::Emitted::hwpx_if(format == crate::format::FileFormat::Hwpx),
            output,
            None,
            |staged| {
                // The staged path lives in the shared output helper's private workspace
                // (owner-only, removed afterwards); every intermediate stays beside it.
                let work = staged.parent().context(
                    "출력 작업 폴더를 확인할 수 없습니다. 쓰기 가능한 다른 폴더를 -o로 지정해 다시 실행하세요",
                )?;
                // On Windows, canonicalization supplies the verbatim path for native ACL APIs
                // used by the nested metadata writer.
                let work = work.canonicalize().context(
                    "출력 작업 폴더를 열 수 없습니다. 쓰기 가능한 다른 폴더를 -o로 지정해 다시 실행하세요",
                )?;
                let candidate = work.join(format!("review.{}", ext(format)));
                let report = scrub(
                    request.input,
                    &candidate,
                    &work,
                    format,
                    map.as_ref(),
                    &names,
                )?;
                std::fs::rename(candidate, staged).context(
                    "익명화 사본을 검증 경로로 옮길 수 없습니다. 쓰기 가능한 다른 폴더를 -o로 지정해 다시 실행하세요",
                )?;
                Ok(report)
            },
            |staged, _| {
                let validation = crate::commands::validate::validate_json(staged);
                if validation["valid"] != Value::Bool(true) {
                    anyhow::bail!(
                        "익명화 사본이 구조 검증(ahwp validate)을 통과하지 못해 게시하지 않았습니다 ({}). \
                         입력을 한컴에서 다시 저장한 뒤 다시 실행하고, 계속 실패하면 -o 없이 실행해 검출 목록을 보고 한컴에서 직접 지우세요",
                        validation["errors"]
                    );
                }
                // The rescan reads the staged bytes, but the file name is the destination's. A
                // candidate that still holds a finding is never published.
                let (findings, unresolved) =
                    scan_file(staged, output, format, map.as_ref(), &names, true)?;
                let clean = findings.is_empty() && unresolved.is_empty();
                *scanned.borrow_mut() = Some((findings, unresolved));
                if !clean {
                    return Err(NotClean.into());
                }
                Ok(())
            },
        );
        let scrubbed = match written {
            Ok(value) => value,
            Err(error) if error.chain().any(|cause| cause.is::<NotClean>()) => {
                published = false;
                eprintln!(
                    "익명화 사본에 검출이 남아 출력을 쓰지 않았습니다. 파일 이름 검출은 다른 -o 이름을 지정하고, 문서 안의 검출은 한컴에서 지운 뒤 다시 실행하세요"
                );
                Value::Null
            }
            Err(error) if error.chain().any(|cause| cause.is::<StoredHistory>()) => {
                published = false;
                *scanned.borrow_mut() = Some(scan_file(
                    request.input,
                    request.input,
                    format,
                    map.as_ref(),
                    &names,
                    false,
                )?);
                eprintln!("{StoredHistory}");
                Value::Null
            }
            Err(error) => return Err(error),
        };
        let scanned = scanned
            .into_inner()
            .context("익명화 사본을 다시 검사하지 못했습니다")?;
        (scrubbed, scanned)
    } else {
        let scanned = scan_file(
            request.input,
            request.input,
            format,
            map.as_ref(),
            &names,
            false,
        )?;
        (Value::Null, scanned)
    };
    let (findings, unresolved) = scan_result;
    let clean = findings.is_empty() && unresolved.is_empty();
    let report = json!({
        "contract": "anonymize-report-v1",
        "input": request.input.display().to_string(),
        "output": request
            .output
            .filter(|_| published)
            .map(|path| path.display().to_string()),
        "needles": names.len(),
        "unresolved_roles": unresolved,
        "scrubbed": scrubbed,
        "findings": findings,
        "clean": clean,
    });
    if request.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_human(&report);
    }
    // An unresolved role could hide identifying paragraphs, so it fails the gate too.
    if !clean {
        std::process::exit(1);
    }
    Ok(())
}

/// The rescan of a staged candidate still found something; the candidate is discarded.
#[derive(Debug)]
struct NotClean;

impl std::fmt::Display for NotClean {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("anonymized candidate still has findings")
    }
}

impl std::error::Error for NotClean {}

fn ext(format: FileFormat) -> &'static str {
    match format {
        FileFormat::Hwp5 => "hwp",
        FileFormat::Hwpx => "hwpx",
    }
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

/// Every paragraph in document order: body, table cells, generic-control lists and the captions
/// of tables, pictures and generic controls. Captions and lists of a raw-backed control have no
/// `ahwp edit` address and are marked unsupported.
fn paragraphs(doc: &Document) -> Vec<(Place, &Paragraph)> {
    fn walk<'d>(
        para: &'d Paragraph,
        path: &mut SegmentPath,
        unsupported: Option<(&'static str, &SegmentPath)>,
        out: &mut Vec<(Place, &'d Paragraph)>,
    ) {
        let place = match unsupported {
            Some((location, host)) => Place::Unsupported {
                location,
                host: host.clone(),
            },
            None => Place::Address(path.clone()),
        };
        out.push((place, para));
        let host = path.clone();
        for (control_index, control) in para.controls.iter().enumerate() {
            let caption = match control {
                Control::Table(table) => {
                    for (cell_index, cell) in table.cells.iter().enumerate() {
                        for (p, child) in cell.paragraphs.iter().enumerate() {
                            path.indices.extend([control_index, cell_index, p]);
                            walk(child, path, unsupported, out);
                            path.indices.truncate(path.indices.len() - 3);
                        }
                    }
                    table.caption.as_ref()
                }
                Control::Picture(picture) => picture.caption.as_ref(),
                Control::Generic(generic) => {
                    let raw = generic.raw_children.is_empty().not_then("raw_list");
                    let lists = generic.paragraph_lists.iter();
                    for (seq, child) in lists.flat_map(|l| l.paragraphs.iter()).enumerate() {
                        path.indices.extend([control_index, seq]);
                        let inner = unsupported.or(raw.map(|location| (location, &host)));
                        walk(child, path, inner, out);
                        path.indices.truncate(path.indices.len() - 2);
                    }
                    generic.caption.as_ref()
                }
                _ => None,
            };
            for child in caption.into_iter().flat_map(|c| c.paragraphs.iter()) {
                let inner = unsupported.unwrap_or(("caption", &host));
                walk(child, &mut host.clone(), Some(inner), out);
            }
        }
    }
    let mut out = Vec::new();
    for (s, section) in doc.sections.iter().enumerate() {
        for (p, para) in section.paragraphs.iter().enumerate() {
            let mut path = SegmentPath {
                section: s,
                indices: vec![p],
            };
            walk(para, &mut path, None, &mut out);
        }
    }
    out
}

trait NotThen {
    fn not_then<T>(self, value: T) -> Option<T>;
}

impl NotThen for bool {
    fn not_then<T>(self, value: T) -> Option<T> {
        (!self).then_some(value)
    }
}

fn para_text(para: &Paragraph) -> String {
    para.chars
        .iter()
        .filter_map(|ch| match ch {
            HwpChar::Text(c) => Some(*c),
            HwpChar::CharCtrl(10) => Some(' '),
            _ => None,
        })
        .collect()
}

type Scan = (Vec<Value>, Vec<Value>);

/// Scans the file at `path`. `shown` is the name the user sees (the destination for a staged
/// candidate), used for the file-name finding.
fn scan_file(
    path: &Path,
    shown: &Path,
    format: FileFormat,
    map: Option<&PaperMap>,
    names: &[String],
    preview_regenerated: bool,
) -> anyhow::Result<Scan> {
    let doc = cat::load_document(path)?;
    let mut scanned = scan(path, shown, &doc, format, map, names)?;
    // A stored preview image may show a name the byte sweep cannot read. Only an image this
    // command just regenerated from the scrubbed model is trusted.
    if has_unverified_preview(path, format, preview_regenerated)? {
        scanned.0.push(json!({"kind": "preview_image"}));
    }
    Ok(scanned)
}

/// Blind-review verdict for `ahwp lint --venue` on a built document: the metadata,
/// history and identifying-role scan of `paper anonymize` with no supplied names.
/// A stored preview image is deliberately not consulted: an unchanged Hangul
/// preview is not an identity finding by itself (#819).
pub(crate) fn lint_blind_review_built(path: &Path, map: &PaperMap) -> anyhow::Result<bool> {
    let format = detect(path)?;
    let doc = cat::load_document(path)?;
    let (findings, unresolved) = scan(path, path, &doc, format, Some(map), &[])?;
    Ok(!findings.is_empty() || !unresolved.is_empty())
}

/// Markdown counterpart for pre-build linting. The caller supplies author
/// identifiers parsed by `paper_front_matter` and text emitted for the selected
/// variant; it uses the same literal-match primitive as the metadata scan.
pub(crate) fn lint_blind_review_markdown(emitted_text: &str, names: &[String]) -> bool {
    names
        .iter()
        .any(|name| literal_match_count(emitted_text, name) > 0)
}

/// Checks the text emitted into the Markdown-imported document, including nested paragraphs,
/// while excluding source syntax such as comments, link definitions and replaced image alt text.
pub(crate) fn lint_blind_review_document(document: &Document, names: &[String]) -> bool {
    paragraphs(document).into_iter().any(|(_, paragraph)| {
        let text = para_text(paragraph);
        names
            .iter()
            .any(|name| literal_match_count(&text, name) > 0)
    })
}

fn has_unverified_preview(
    path: &Path,
    format: FileFormat,
    canonical_image_regenerated: bool,
) -> anyhow::Result<bool> {
    let unreadable = || {
        anyhow::anyhow!(
            "미리보기 이미지가 있는지 확인하지 못했습니다. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        )
    };
    Ok(match format {
        FileFormat::Hwp5 => hwp5::container::Hwp5Container::open(path)
            .map_err(|_| unreadable())?
            .list_streams()
            .iter()
            .any(|stream| stream.path == "/PrvImage" && !canonical_image_regenerated),
        FileFormat::Hwpx => {
            let mut package = hwpx::HwpxPackage::open(path).map_err(|_| unreadable())?;
            package
                .entries()
                .map_err(|_| unreadable())?
                .iter()
                .any(|entry| {
                    entry.name.starts_with("Preview/PrvImage")
                        && !(canonical_image_regenerated && entry.name == "Preview/PrvImage.png")
                })
        }
    })
}

/// The findings and the map roles that could not be resolved. Values never appear in a finding:
/// a supplied string is named by its index.
fn scan(
    path: &Path,
    shown: &Path,
    doc: &Document,
    format: FileFormat,
    map: Option<&PaperMap>,
    names: &[String],
) -> anyhow::Result<Scan> {
    let mut findings = Vec::new();
    let meta = &doc.metadata;
    let named = |text: &Option<String>| {
        text.as_deref()
            .is_some_and(|text| names.iter().any(|name| text.contains(name.as_str())))
    };
    let set = |text: &Option<String>| text.as_deref().is_some_and(|t| !t.trim().is_empty());
    let person = |text: &Option<String>| set(text) && text.as_deref() != Some("hwp-cli");
    for (field, present) in [
        ("author", person(&meta.author)),
        ("last_saved_by", person(&meta.last_saved_by)),
        ("title", named(&meta.title)),
        ("subject", named(&meta.subject)),
        ("keywords", named(&meta.keywords)),
        ("description", set(&meta.description)),
    ] {
        if present {
            findings.push(json!({"kind": "summary", "field": field}));
        }
    }
    let locations = redact::name_locations(path, doc, format).map_err(|_| {
        anyhow::anyhow!(
            "문서 이력·메모·변경 추적 작성자가 있는지 끝까지 확인하지 못했습니다. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        )
    })?;
    for (kind, count) in locations {
        findings.push(json!({"kind": kind, "count": count}));
    }
    let (styles, unresolved) = role_styles(doc, map);
    let mut seen = vec![false; names.len()];
    for (place, para) in paragraphs(doc) {
        let text = para_text(para);
        let role = styles
            .iter()
            .find(|(_, id)| para.style.0 == *id)
            .filter(|_| !text.trim().is_empty())
            .map(|(role, _)| role_name(*role));
        let hits: Vec<(usize, usize)> = names
            .iter()
            .enumerate()
            .map(|(i, name)| (i, literal_match_count(&text, name)))
            .filter(|(_, n)| *n > 0)
            .collect();
        for (i, _) in &hits {
            seen[*i] = true;
        }
        match &place {
            Place::Address(path) => {
                let address = path_text(path);
                if let Some(role) = role {
                    findings.push(json!({
                        "kind": "role_paragraph", "role": role, "address": address,
                    }));
                }
                for (needle, occurrences) in hits {
                    findings.push(json!({
                        "kind": "literal", "needle": needle, "address": address,
                        "occurrences": occurrences,
                    }));
                }
            }
            Place::Unsupported { location, host } => {
                let address = path_text(host);
                if let Some(role) = role {
                    findings.push(json!({
                        "kind": "unsupported_location", "location": location,
                        "address": address, "role": role,
                    }));
                }
                for (needle, _) in hits {
                    findings.push(json!({
                        "kind": "unsupported_location", "location": location,
                        "address": address, "needle": needle,
                    }));
                }
            }
        }
    }
    let preview = redact::read_preview(path, format).map_err(|_| {
        anyhow::anyhow!(
            "미리보기 텍스트를 읽지 못했습니다. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        )
    })?;
    for (needle, name) in names.iter().enumerate() {
        if preview.contains(name.as_str()) {
            seen[needle] = true;
            findings.push(json!({"kind": "preview_text", "needle": needle}));
        }
    }
    // Last line of defense: any supplied string still stored anywhere in the file (a raw-backed
    // record, an unread stream, a preview) that no finding above explains.
    let blobs = stored_blobs(path, format)?;
    for (needle, name) in names.iter().enumerate() {
        if seen[needle] || summary_holds(meta, name) {
            continue;
        }
        let utf8 = name.as_bytes();
        let utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if blobs
            .iter()
            .any(|blob| contains(blob, utf8) || contains(blob, &utf16))
        {
            findings.push(json!({"kind": "stored_bytes", "needle": needle}));
        }
    }
    findings.extend(file_name_findings(shown, names));
    Ok((findings, unresolved))
}

fn literal_match_count(text: &str, value: &str) -> usize {
    if value.is_empty() {
        0
    } else {
        text.matches(value).count()
    }
}

fn file_name_findings(path: &Path, names: &[String]) -> Vec<Value> {
    let Some(file_name) = path.file_name().map(|name| name.to_string_lossy()) else {
        return Vec::new();
    };
    names
        .iter()
        .enumerate()
        .filter(|(_, name)| file_name.contains(name.as_str()))
        .map(|(needle, _)| json!({"kind": "file_name", "needle": needle}))
        .collect()
}

fn summary_holds(meta: &hwp_model::Metadata, name: &str) -> bool {
    [
        &meta.author,
        &meta.last_saved_by,
        &meta.title,
        &meta.subject,
        &meta.keywords,
        &meta.description,
    ]
    .iter()
    .any(|field| field.as_deref().is_some_and(|t| t.contains(name)))
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|window| window == needle)
}

/// The raw file and every stream or package entry, inflated.
fn stored_blobs(path: &Path, format: FileFormat) -> anyhow::Result<Vec<Vec<u8>>> {
    let unreadable = || {
        anyhow::anyhow!(
            "저장된 스트림을 끝까지 읽지 못해 이름이 남았는지 확인할 수 없습니다. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        )
    };
    let mut blobs = vec![std::fs::read(path).map_err(|_| unreadable())?];
    match format {
        FileFormat::Hwp5 => {
            for (_, bytes) in hwp5::container::all_stream_bytes(path, redact::MAX_SWEEP_BYTES)
                .map_err(|_| unreadable())?
            {
                blobs.push(bytes);
            }
        }
        FileFormat::Hwpx => {
            // The raw package is compressed, so only the inflated entries are searched. XML is
            // searched by decoded text and attribute values, excluding tag and attribute names.
            blobs.clear();
            let mut package = hwpx::HwpxPackage::open(path).map_err(|_| unreadable())?;
            for entry in package.entries().map_err(|_| unreadable())? {
                blobs.push(entry.name.as_bytes().to_vec());
                let bytes = package
                    .read_entry_bounded(&entry.name, redact::MAX_SWEEP_BYTES)
                    .map_err(|_| unreadable())?;
                let xml = entry.name.rsplit_once('.').is_some_and(|(_, extension)| {
                    ["xml", "hpf", "rdf"]
                        .iter()
                        .any(|candidate| extension.eq_ignore_ascii_case(candidate))
                });
                blobs.push(if xml {
                    xml_text(&bytes).map_err(|_| unreadable())?
                } else {
                    bytes
                });
            }
        }
    }
    Ok(blobs)
}

/// Decoded XML character data and attribute values, with each value kept separate.
fn xml_text(xml: &[u8]) -> anyhow::Result<Vec<u8>> {
    let document = redact::parse_bounded_hwpx_xml(xml)?;
    let mut out = Vec::new();
    for node in document.descendants() {
        if node.is_text()
            && let Some(text) = node.text()
        {
            out.extend_from_slice(text.as_bytes());
            out.push(b'\n');
        }
        // Namespace bindings are reported separately by roxmltree and are not attributes.
        for attribute in node.attributes() {
            out.extend_from_slice(attribute.value().as_bytes());
            out.push(b'\n');
        }
    }
    Ok(out)
}

#[derive(Debug)]
struct StoredHistory;

impl std::fmt::Display for StoredHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("메모(memos)·변경 추적(track_change_authors)·문서 이력(document_history)에 이름이 남을 수 있어 출력을 쓰지 않았습니다. 한컴에서 사본의 해당 항목을 지운 뒤 다시 실행하세요")
    }
}

impl std::error::Error for StoredHistory {}

/// Writes the scrubbed candidate and returns what was removed.
fn scrub(
    input: &Path,
    candidate: &Path,
    work: &Path,
    format: FileFormat,
    map: Option<&PaperMap>,
    names: &[String],
) -> anyhow::Result<Value> {
    let original = cat::load_document(input)?;
    // #904: on the loaded document that is scrubbed, before mapped paragraphs are deleted (which
    // could drop the table's host). The writer keeps the input format (from the bytes), whatever
    // the output name.
    crate::commands::output::refuse_covered_row_document(
        &original,
        format == FileFormat::Hwpx,
        input,
        crate::commands::covered_row_repair::RepairOperation::Rerun,
        None,
    )?;
    let blocked = redact::name_locations(input, &original, format).map_err(|_| {
        anyhow::anyhow!(
            "문서 이력·메모·변경 추적 작성자가 있는지 끝까지 확인하지 못해 출력을 쓰지 않습니다. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        )
    })?;
    if !blocked.is_empty() {
        return Err(StoredHistory.into());
    }

    let mut doc = original.clone();
    // Longest first. A string an earlier, longer one already removed is simply absent now: zero
    // replacements is satisfied, and the rescan of the output is the final check.
    let mut ordered: Vec<&String> = names.iter().collect();
    ordered.sort_by_key(|name| std::cmp::Reverse(name.chars().count()));
    let mut removed = 0;
    for name in ordered {
        let count = hwp_convert::edit::replace_text(&mut doc, name, "", true).map_err(|_| {
            anyhow::anyhow!(
                "지정한 문자열을 지우면 해석하지 않은 범위 태그가 어긋나 출력을 쓰지 않습니다. -o 없이 실행해 위치를 확인하고 한컴에서 직접 지우세요"
            )
        })?;
        removed += usize::from(count > 0);
    }
    let (styles, _) = role_styles(&original, map);
    let mut deletes: Vec<SegmentPath> = paragraphs(&doc)
        .into_iter()
        .filter(|(_, para)| styles.iter().any(|(_, id)| para.style.0 == *id))
        .filter_map(|(place, _)| match place {
            Place::Address(path) => Some(path),
            Place::Unsupported { .. } => None,
        })
        .collect();
    // From the end, so earlier addresses stay valid. A paragraph the model cannot delete (the
    // section definition, the last one in its list) stays and the rescan reports it.
    deletes.sort_by(|a, b| (b.section, &b.indices).cmp(&(a.section, &a.indices)));
    let mut deleted = 0;
    for path in &deletes {
        if hwp_convert::structure::delete_paragraph_at(&mut doc, path).is_ok() {
            deleted += 1;
        }
    }

    let content = work.join(format!(".anonymize-content-stage.{}", ext(format)));
    let metadata_source = if format == FileFormat::Hwp5 && removed == 0 && deleted == 0 {
        if has_unverified_preview(input, format, false)? {
            let image = redact::preview_image(&doc).context(
                "미리보기 이미지를 다시 만들 수 없습니다. HWP_FONT_DIR을 확인하거나 한컴에서 미리보기 이미지 저장을 끄고 다시 저장하세요",
            )?;
            let remediation = "미리보기 이미지를 교체할 수 없습니다. 쓰기 가능한 다른 -o 폴더를 지정하거나 한컴에서 미리보기 이미지 저장을 끄고 다시 저장하세요";
            std::fs::copy(input, &content).map_err(|_| anyhow::anyhow!(remediation))?;
            hwp5::container::replace_stream(&content, "/PrvImage", &image)
                .and_then(|()| hwp5::container::compact_in_place(&content))
                .map_err(|_| anyhow::anyhow!(remediation))?;
            content.as_path()
        } else {
            input
        }
    } else {
        redact::write_masked(input, &original, &doc, &content, format)?;
        content.as_path()
    };
    let report = redact::execute(&redact::RedactRequest {
        input: metadata_source,
        output: candidate,
        options: hwp_convert::redact::RedactOptions {
            anonymize: true,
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
        "deleted_paragraphs": deleted,
        "removed_strings": removed,
        "metadata": report.get("metadata").cloned().unwrap_or(Value::Null),
    }))
}

fn print_human(report: &Value) {
    let findings = report["findings"].as_array().cloned().unwrap_or_default();
    if let Some(output) = report["output"].as_str() {
        eprintln!("익명화 사본 저장: {output}");
    }
    let unresolved = report["unresolved_roles"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for role in &unresolved {
        println!(
            "맵 역할 {}의 스타일이 이 문서에 없어 해당 문단을 찾지 못했습니다",
            role.as_str().unwrap_or_default()
        );
    }
    for finding in &findings {
        let needle = format!("식별자 #{}", finding["needle"]);
        let address = finding["address"].as_str().unwrap_or_default();
        let line = match finding["kind"].as_str().unwrap_or_default() {
            "summary" => format!(
                "문서 정보 {} 항목에 값이 있습니다",
                finding["field"].as_str().unwrap_or_default()
            ),
            "role_paragraph" => format!(
                "{} 역할 문단: at {address}",
                finding["role"].as_str().unwrap_or_default()
            ),
            "literal" => format!("{needle} {}회: at {address}", finding["occurrences"]),
            "unsupported_location" => format!(
                "{} 안의 {}: at {address} (자동으로 지울 수 없어 한컴에서 직접 지우세요)",
                finding["location"].as_str().unwrap_or_default(),
                finding["role"]
                    .as_str()
                    .map(|r| format!("{r} 역할 문단"))
                    .unwrap_or(needle.clone())
            ),
            "preview_text" => format!("미리보기 텍스트에 {needle}이(가) 있습니다"),
            "preview_image" => "미리보기 이미지는 내용을 확인할 수 없습니다. -o로 다시 만들거나 한컴에서 미리보기 이미지 저장을 끄고 다시 저장하세요".to_owned(),
            "stored_bytes" => format!("파일에 저장된 데이터에 {needle}이(가) 남아 있습니다"),
            "file_name" => format!("파일 이름에 {needle}이(가) 있습니다"),
            kind => format!("{kind} {}건", finding["count"]),
        };
        println!("{line}");
    }
    if !unresolved.is_empty() {
        println!(
            "맵의 스타일을 이 문서에서 찾지 못한 역할이 있어 통과로 보지 않습니다. 이 원고로 ahwp paper inspect -o를 다시 실행해 맵을 새로 만드세요"
        );
    }
    if findings.is_empty() && unresolved.is_empty() {
        println!("익명화 검출 없음");
    } else {
        println!(
            "익명화 검출 {}건 (식별자 번호는 --names, --from 순서입니다. 지정한 역할 밖의 신원 정보는 보고만 하고 지우지 않습니다)",
            findings.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #904: the document that is scrubbed is the one that is checked. The only covered-row table
    /// sits in a mapped author paragraph, so scrub would delete it and publish a clean copy.
    #[test]
    fn scrub_refuses_a_covered_row_table_in_a_paragraph_it_would_delete() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("ahwp-scrub-guard-{}-{unique}", std::process::id()));
        // Fails on an existing path, so nothing left there or linked there is reused.
        std::fs::create_dir(&dir).unwrap();
        let mut doc = hwp_convert::from_markdown("Body.\n\n| A | B |\n|---|---|\n| c | d |\n");
        let table = doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|para| para.controls.iter_mut())
            .find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("a table");
        table.rows = 3;
        for cell in &mut table.cells {
            if cell.row == 0 {
                cell.row_span = 2;
            } else {
                cell.row = 2;
            }
        }
        let input = dir.join("input.hwpx");
        hwpx::write_document(&doc, &input).unwrap();

        let mut map = hwp_cli::paper_map::inspect(&doc, String::new());
        let host = doc.sections[0]
            .paragraphs
            .iter()
            .find(|para| para.controls.iter().any(|c| matches!(c, Control::Table(_))))
            .expect("the table's paragraph");
        let id = usize::from(host.style.0);
        map.roles = std::collections::BTreeMap::from([(
            PaperRole::Author,
            hwp_cli::paper_map::RoleProposal {
                style: hwp_cli::paper_map::PaperStyle {
                    id,
                    name: doc.header.styles[id].name.clone(),
                    english_name: doc.header.styles[id].english_name.clone(),
                    kind: hwp_cli::paper_map::StyleKind::Paragraph,
                    body_paragraphs: 1,
                },
                confidence: hwp_cli::paper_map::Confidence::High,
                evidence: hwp_cli::paper_map::NameEvidence::Reviewed,
            },
        )]);
        let result = scrub(
            &input,
            &dir.join("candidate.hwpx"),
            &dir,
            FileFormat::Hwpx,
            Some(&map),
            &["Hong Gildong".to_owned()],
        );
        std::fs::remove_dir_all(&dir).unwrap();
        let error = result.expect_err("the loaded document holds a covered row");
        assert!(format!("{error:#}").contains("입력의 표에"), "{error:#}");
    }
}
