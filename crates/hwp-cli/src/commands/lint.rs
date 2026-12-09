//! `hwp lint` — official-document notation/structure lint (공문서 표기법·구조 검사).
//!
//! Advisory by default: findings never affect the exit code unless `--strict` is
//! given AND at least one error-severity finding exists (D-05). The JSON report
//! follows the hwp-lint-report-v1 contract (D-06, published at
//! `schemas/lint-report-v1.schema.json` — additive-only thereafter). Lint is
//! read-only — the input file is never modified, created or deleted.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel};
use hwp_cli::paper_map::{PaperCaptionPlacementRole, PaperCaptionSide, PaperMap, PaperRole};
use hwp_cli::terminal_output::{Marker, OutputPolicy};
use hwp_convert::lint::{
    Finding, LintProfile, PageCountBasis, PaperCaption, PaperLintMaterial, PaperReference,
    Severity, VenueProfile, VenueVariant, lint_markdown, lint_paper_material,
};
use hwp_model::{Caption, Control, Document, Paragraph};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

/// stdin read cap, mirroring the MCP `MAX_READ_BYTES` convention.
const MAX_STDIN_BYTES: u64 = 16 * 1024 * 1024;

/// D-02 note carried in conventional Markdown-lint findings when a binary
/// .hwp/.hwpx input reached the engine through conversion. Paper findings are
/// computed from the original IR and paper map, so they do not carry this note.
/// This fixed string never includes document content (T-02.3-04).
const VIA_CONVERSION_NOTE: &str =
    "markdown 변환 경유 입력입니다 — 병합 셀 표(HTML 블록) 안의 내용은 검사하지 않습니다";

/// The lint input: markdown text plus whether it arrived via binary→markdown
/// conversion (drives the D-02 `context` note in the JSON report).
struct LintInput {
    markdown: String,
    via_conversion: bool,
    document: Option<Document>,
}

pub(crate) struct LintRunOptions<'a> {
    pub profile: LintProfile,
    pub json: bool,
    pub strict: bool,
    pub venue_path: Option<&'a Path>,
    pub map_path: Option<&'a Path>,
    pub variant: VenueVariant,
    pub output: &'a OutputPolicy,
}

/// Bounded UTF-8 read (D-08 / T-02.3-02): input beyond `cap` bytes is a Korean
/// error naming the limit — never a silent truncation.
fn read_bounded(reader: impl std::io::Read, cap: u64) -> anyhow::Result<String> {
    let mut buf = String::new();
    reader.take(cap + 1).read_to_string(&mut buf)?;
    if buf.len() as u64 > cap {
        anyhow::bail!("입력이 크기 제한({cap}바이트)을 초과했습니다");
    }
    Ok(buf)
}

/// Reads the lint input as markdown. `"-"` reads stdin (bounded, D-08 — never
/// staged to a temp file, RESEARCH Pitfall 6); binary `.hwp`/`.hwpx` flows
/// through the shared read path (`load_document` → `to_markdown_with`) into the
/// SAME engine — one engine, two feeders (D-01). Read-only throughout: no
/// writer is ever invoked on the input.
fn read_lint_input(path: &Path) -> anyhow::Result<LintInput> {
    if path.as_os_str() == "-" {
        return Ok(LintInput {
            markdown: read_bounded(std::io::stdin(), MAX_STDIN_BYTES)?,
            via_conversion: false,
            document: None,
        });
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    if matches!(ext.as_deref(), Some("hwp" | "hwpx")) {
        let doc = crate::commands::cat::load_document(path)?;
        let markdown =
            hwp_convert::to_markdown_with(&doc, &hwp_convert::MarkdownOptions::default())?;
        return Ok(LintInput {
            markdown,
            via_conversion: true,
            document: Some(doc),
        });
    }
    Ok(LintInput {
        markdown: std::fs::read_to_string(path)?,
        via_conversion: false,
        document: None,
    })
}

/// Builds the hwp-lint-report-v1 JSON object for already-computed findings (D-06
/// field set; the profile is echoed per D-04). When the input arrived via
/// binary→markdown conversion, conventional Markdown findings carry the D-02
/// `context` note; paper-rule findings come from IR and the role map.
fn report_json(
    file: &str,
    profile: LintProfile,
    findings: &[Finding],
    via_conversion: bool,
) -> Value {
    let error_count = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warning_count = findings.len() - error_count;
    json!({
        "schema_version": "1.0",
        "contract": "hwp-lint-report-v1",
        "file": file,
        "profile": profile.name(),
        "findings": findings
            .iter()
            .map(|f| {
                let mut finding = json!({
                    "rule_id": f.rule_id,
                    "severity": f.severity.name(),
                    "line": f.line,
                    "col": f.col,
                    "message": f.message,
                });
                if via_conversion && !f.rule_id.starts_with("paper/") {
                    finding["context"] = json!(VIA_CONVERSION_NOTE);
                }
                finding
            })
            .collect::<Vec<_>>(),
        "summary": {
            "error_count": error_count,
            "warning_count": warning_count,
        },
    })
}

/// Lint result as a JSON object (shared CLI/MCP entry — no `process::exit`, no
/// stdout). An unreadable or unsupported input is reported in the `error` field
/// instead of panicking or exiting.
pub fn lint_path_json(path: &Path, profile: LintProfile) -> Value {
    match read_lint_input(path) {
        Ok(input) => {
            let findings = lint_markdown(&input.markdown, profile);
            report_json(
                &path.display().to_string(),
                profile,
                &findings,
                input.via_conversion,
            )
        }
        Err(error) => json!({
            "schema_version": "1.0",
            "contract": "hwp-lint-report-v1",
            "file": path.display().to_string(),
            "profile": profile.name(),
            "error": error.to_string(),
            "findings": [],
            "summary": { "error_count": 0, "warning_count": 0 },
        }),
    }
}

pub fn run_with_venue(file: &Path, options: LintRunOptions<'_>) -> anyhow::Result<()> {
    let LintRunOptions {
        profile,
        json,
        strict,
        venue_path,
        map_path,
        variant,
        output,
    } = options;
    let input = read_lint_input(file)?;
    let mut findings = lint_markdown(&input.markdown, profile);
    if let Some(venue_path) = venue_path {
        let venue = read_venue_profile(venue_path)?;
        let binary_input = input.document.is_some();
        let map = map_path.map(read_paper_map).transpose()?;
        if binary_input && map.is_none() {
            anyhow::bail!(
                ".hwp/.hwpx venue lint에는 --map paper-map-v1.json이 필요합니다. 원본 양식에서 `ahwp paper inspect <template> --json -o <map.json>`를 실행한 뒤, 그 맵을 --map으로 지정하세요"
            );
        }
        let material = if let Some(document) = &input.document {
            let map = map.as_ref().expect("binary lint requires a map");
            validate_map_for_document(map, document)?;
            material_from_document(file, document, map, &venue, variant)?
        } else {
            material_from_markdown(file, &input.markdown, &venue, variant, map.as_ref())?
        };
        findings.extend(lint_paper_material(&venue, &material, variant));
    }

    if json {
        let report = report_json(
            &file.display().to_string(),
            profile,
            &findings,
            input.via_conversion,
        );
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        // D-07 (#626): structured human report with markers, ordered findings and a summary.
        let rows = findings
            .iter()
            .map(|finding| {
                let marker = match finding.severity {
                    Severity::Error => Marker::Fail,
                    Severity::Warning => Marker::Warn,
                };
                let message = match output.language() {
                    Lang::En => finding.english_message_with_context(),
                    Lang::Ko => finding.message.clone(),
                };
                (
                    marker,
                    format!("{}: {}: {message}", finding.line, finding.rule_id),
                )
            })
            .collect::<Vec<_>>();
        output.check_report(ReportLabel::DocumentLint, &[], &rows)?;
    }

    // D-05 exit policy: findings are advisory — the exit code stays 0 unless
    // --strict is given AND an error-severity finding exists.
    if strict && findings.iter().any(|f| f.severity == Severity::Error) {
        std::process::exit(1);
    }
    Ok(())
}

fn read_venue_profile(path: &Path) -> anyhow::Result<VenueProfile> {
    let bytes = std::fs::read(path).map_err(|error| {
        anyhow::anyhow!(
            "--venue 프로필 파일 {}을 읽을 수 없습니다: {error}. 읽을 수 있는 venue-profile-v1 JSON 파일을 --venue로 지정했는지 확인하세요",
            path.display()
        )
    })?;
    let profile: VenueProfile = serde_json::from_slice(&bytes)
        .map_err(|error| {
            anyhow::anyhow!(
                "--venue 파일 {}이 유효한 venue-profile-v1 JSON이 아닙니다: {error}. schemas/venue-profile-v1.schema.json과 대조하세요",
                path.display()
            )
        })?;
    profile.validate().map_err(|error| {
        anyhow::anyhow!(
            "--venue 파일 {}의 내용이 유효하지 않습니다: {error}. schemas/venue-profile-v1.schema.json에서 해당 항목을 확인하고 값을 수정하세요",
            path.display()
        )
    })?;
    Ok(profile)
}

fn read_paper_map(path: &Path) -> anyhow::Result<PaperMap> {
    let bytes = std::fs::read(path).map_err(|error| {
        anyhow::anyhow!(
            "--map 파일 {}을 읽을 수 없습니다: {error}. 읽을 수 있는 paper-map-v1 JSON 파일을 --map으로 지정했는지 확인하세요",
            path.display()
        )
    })?;
    serde_json::from_slice(&bytes)
        .map_err(|error| {
            anyhow::anyhow!(
                "--map 파일 {}이 유효한 paper-map-v1 JSON이 아닙니다: {error}. schemas/paper-map-v1.schema.json과 대조하세요",
                path.display()
            )
        })
}

fn validate_map_for_document(map: &PaperMap, document: &Document) -> anyhow::Result<()> {
    let remedy = "문서를 만든 양식에서 `ahwp paper inspect <template> --json -o <map.json>`를 실행하고, 일치하는 맵을 --map으로 다시 지정하세요";
    for (role, proposal) in &map.roles {
        let style = document
            .header
            .styles
            .get(proposal.style.id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "paper map의 {role:?} 역할이 문서 스타일 범위를 벗어납니다. {remedy}"
                )
            })?;
        if style.name != proposal.style.name {
            anyhow::bail!(
                "paper map의 {role:?} 역할이 문서의 스타일 {}과 일치하지 않습니다. {remedy}",
                proposal.style.id
            );
        }
    }
    Ok(())
}

fn material_from_markdown(
    path: &Path,
    markdown: &str,
    venue: &VenueProfile,
    variant: VenueVariant,
    map: Option<&PaperMap>,
) -> anyhow::Result<PaperLintMaterial> {
    let front = crate::commands::paper_front_matter::front_matter_value(markdown)?;
    if front
        .as_ref()
        .is_some_and(|front| front.get("references").is_some())
    {
        anyhow::bail!(
            "Markdown front matter의 references 필드는 지원되지 않습니다. 참고문헌을 본문의 References/참고문헌 절로 옮기세요"
        );
    }
    let body = hwp_convert::paper::split_front_matter(markdown)
        .map(|(_, body)| body)
        .unwrap_or(markdown);
    let mut material = PaperLintMaterial::default();
    if let Some(front) = front.as_ref() {
        for (key, yaml_key) in [
            ("title", "title"),
            ("title_en", "title_en"),
            ("abstract", "abstract"),
            ("abstract_en", "abstract_en"),
        ] {
            if let Some(text) = front.get(yaml_key).and_then(serde_yaml::Value::as_str) {
                material.fields.insert(key.to_owned(), text.to_owned());
            }
        }
        if variant == VenueVariant::Final {
            if let Some(acknowledgement) = front
                .get("acknowledgement")
                .and_then(serde_yaml::Value::as_str)
            {
                material
                    .fields
                    .insert("acknowledgement".to_owned(), acknowledgement.to_owned());
            }
            if let Some(authors) = front
                .get("authors")
                .and_then(serde_yaml::Value::as_sequence)
            {
                let names: Vec<_> = authors
                    .iter()
                    .filter_map(|author| author.get("name").and_then(serde_yaml::Value::as_str))
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .collect();
                if !names.is_empty() {
                    material
                        .fields
                        .insert("authors".to_owned(), names.join(", "));
                }
                let orcids = authors
                    .iter()
                    .filter_map(|author| author.get("orcid").and_then(serde_yaml::Value::as_str))
                    .map(str::trim)
                    .filter(|orcid| !orcid.is_empty())
                    .collect::<Vec<_>>();
                if !orcids.is_empty() {
                    material
                        .fields
                        .insert("orcid".to_owned(), orcids.join(", "));
                }
            }
            if let Some(bio) = front.get("bio").and_then(serde_yaml::Value::as_mapping) {
                let text = bio
                    .values()
                    .filter_map(serde_yaml::Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                if !text.is_empty() {
                    material.fields.insert("bio".to_owned(), text);
                }
            }
        }
        material.keywords = yaml_strings(front.get("keywords"));
        if !material.keywords.is_empty() {
            material
                .fields
                .insert("keywords".to_owned(), material.keywords.join(", "));
        }
        let keywords_en = yaml_strings(front.get("keywords_en"));
        if !keywords_en.is_empty() {
            material
                .fields
                .insert("keywords_en".to_owned(), keywords_en.join(", "));
        }
    }

    material.references = markdown_reference_lines(body)
        .into_iter()
        .map(|line| reference_from_text(line, false, false))
        .collect();
    if !material.references.is_empty() {
        material.fields.insert(
            "references".to_owned(),
            material
                .references
                .iter()
                .map(|reference| reference.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    material.captions = markdown_captions(body, venue.caption_language.as_deref(), map);
    let estimate_markdown = markdown_layout_input(front.as_ref(), body, variant);
    if let Some(page_limit) = venue.page_limit {
        let _ = page_limit;
        let options = hwp_convert::MarkdownImportOptions {
            base_dir: path.parent(),
            ..Default::default()
        };
        let document = hwp_convert::from_markdown_with(&estimate_markdown, &options);
        material.page_count = Some(hwp_render::count_pages(&document, &Default::default()));
        material.page_count_basis = Some(PageCountBasis::MarkdownDefaultLayout);
    }
    if venue
        .blind_review
        .as_ref()
        .is_some_and(|rule| rule.required_on.contains(&variant))
    {
        let names = crate::commands::paper_front_matter::author_identifiers_if_present(markdown)?;
        material.blind_review_issue = crate::commands::paper_anonymize::lint_blind_review_markdown(
            &estimate_markdown,
            &names,
        );
    }
    Ok(material)
}

fn markdown_layout_input(
    front: Option<&serde_yaml::Value>,
    body: &str,
    variant: VenueVariant,
) -> String {
    let mut blocks = Vec::new();
    if let Some(front) = front {
        for key in ["title", "title_en", "abstract", "abstract_en"] {
            if let Some(text) = front
                .get(key)
                .and_then(serde_yaml::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                blocks.push(text.to_owned());
            }
        }
        if variant == VenueVariant::Final {
            if let Some(text) = front
                .get("acknowledgement")
                .and_then(serde_yaml::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                blocks.push(text.to_owned());
            }
            if let Some(authors) = front
                .get("authors")
                .and_then(serde_yaml::Value::as_sequence)
            {
                for author in authors {
                    for key in ["name", "name_en", "affiliation", "affiliation_en"] {
                        if let Some(text) = author
                            .get(key)
                            .and_then(serde_yaml::Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                        {
                            blocks.push(text.to_owned());
                        }
                    }
                }
                let orcids = authors
                    .iter()
                    .filter_map(|author| author.get("orcid").and_then(serde_yaml::Value::as_str))
                    .map(str::trim)
                    .filter(|orcid| !orcid.is_empty())
                    .collect::<Vec<_>>();
                if !orcids.is_empty() {
                    blocks.push(format!("ORCID: {}", orcids.join(", ")));
                }
                let contacts =
                    authors
                        .iter()
                        .filter(|author| {
                            author
                                .get("corresponding")
                                .and_then(serde_yaml::Value::as_bool)
                                .unwrap_or(false)
                        })
                        .filter_map(|author| {
                            let name = author.get("name").and_then(serde_yaml::Value::as_str)?;
                            let email = author.get("email").and_then(serde_yaml::Value::as_str);
                            Some(email.map_or_else(
                                || name.to_owned(),
                                |email| format!("{name}: {email}"),
                            ))
                        })
                        .collect::<Vec<_>>();
                blocks.extend(contacts);
            }
            if let Some(bio) = front.get("bio").and_then(serde_yaml::Value::as_mapping) {
                blocks.extend(bio.iter().filter_map(|(name, value)| {
                    let name = name.as_str()?.trim();
                    let value = value.as_str()?.trim();
                    (!name.is_empty() && !value.is_empty()).then(|| format!("{name}: {value}"))
                }));
            }
        }
        blocks.extend(yaml_strings(front.get("keywords")));
        blocks.extend(yaml_strings(front.get("keywords_en")));
    }
    if !body.trim().is_empty() {
        blocks.push(body.to_owned());
    }
    blocks.join("\n\n")
}

fn yaml_strings(value: Option<&serde_yaml::Value>) -> Vec<String> {
    match value {
        Some(serde_yaml::Value::Sequence(values)) => values
            .iter()
            .filter_map(serde_yaml::Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(serde_yaml::Value::String(text)) => text
            .split([',', ';', '·', '|'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn markdown_reference_lines(body: &str) -> Vec<String> {
    let lines: Vec<_> = body.lines().collect();
    let mut headings = Vec::new();
    let mut current_heading: Option<(usize, u8, String)> = None;
    let mut code_ranges = Vec::new();
    for (event, range) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                current_heading = Some((
                    markdown_line_index(body, range.start),
                    heading_level_number(level),
                    String::new(),
                ));
            }
            Event::Text(text) => {
                if let Some((_, _, heading)) = current_heading.as_mut() {
                    heading.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak if current_heading.is_some() => {
                if let Some((_, _, heading)) = current_heading.as_mut() {
                    heading.push(' ');
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((line, level, heading)) = current_heading.take() {
                    headings.push((line, level, heading.trim().to_owned()));
                }
            }
            Event::Start(Tag::CodeBlock(_)) => code_ranges.push(range),
            _ => {}
        }
    }
    let reference_heading = headings.iter().find(|(_, _, heading)| {
        heading.eq_ignore_ascii_case("references") || heading == "참고문헌"
    });
    let Some((reference_line, reference_level, _)) = reference_heading else {
        return Vec::new();
    };
    let reference_line = *reference_line;
    let reference_level = *reference_level;
    let start_line = reference_line + 1;
    let end_line = headings
        .iter()
        .find(|(line, level, _)| *line > reference_line && *level <= reference_level)
        .map(|(line, _, _)| *line)
        .unwrap_or(lines.len());
    let subheading_lines: BTreeSet<_> = headings
        .iter()
        .filter(|(line, level, _)| {
            *line >= start_line && *line < end_line && *level > reference_level
        })
        .map(|(line, _, _)| *line)
        .collect();
    let mut code_lines = BTreeSet::new();
    for range in code_ranges {
        let first = markdown_line_index(body, range.start);
        let last = markdown_line_index(body, range.end.saturating_sub(1).max(range.start));
        code_lines.extend(first..=last);
    }

    let mut found = Vec::new();
    let mut current = String::new();
    for (line_number, line) in lines.iter().enumerate().take(end_line).skip(start_line) {
        if subheading_lines.contains(&line_number) {
            push_markdown_reference(&mut found, &mut current);
            continue;
        }
        if code_lines.contains(&line_number) {
            push_markdown_reference(&mut found, &mut current);
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            push_markdown_reference(&mut found, &mut current);
            continue;
        }
        let (is_list_item, text) = strip_unordered_reference_marker(trimmed);
        if (is_list_item || numeric_reference(text)) && !current.is_empty() {
            push_markdown_reference(&mut found, &mut current);
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(text);
    }
    push_markdown_reference(&mut found, &mut current);
    found
}

fn heading_level_number(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn push_markdown_reference(found: &mut Vec<String>, current: &mut String) {
    let text = current.trim();
    if !text.is_empty() {
        found.push(text.to_owned());
    }
    current.clear();
}

fn strip_unordered_reference_marker(line: &str) -> (bool, &str) {
    for marker in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(marker) {
            return (true, rest.trim_start());
        }
    }
    (false, line)
}

fn reference_from_text(text: String, korean: bool, english_fields: bool) -> PaperReference {
    let trimmed = text.trim();
    let numeric = numeric_reference(trimmed);
    let author_year = !numeric && has_year(trimmed);
    let language = if korean || trimmed.chars().any(is_hangul) {
        Some("ko".to_owned())
    } else if trimmed.is_empty() {
        None
    } else {
        Some("en".to_owned())
    };
    let english_fields = english_fields
        || (language.as_deref() == Some("ko") && has_english_reference_text(trimmed));
    PaperReference {
        doi: trimmed.to_ascii_lowercase().contains("doi.org/")
            || trimmed.to_ascii_lowercase().contains("doi:"),
        text,
        language,
        english_fields,
        numeric,
        author_year,
    }
}

fn has_english_reference_text(text: &str) -> bool {
    let content = reference_text_after_year(text).unwrap_or(text);
    const NON_FIELD_WORDS: &[&str] = &[
        "a", "an", "the", "of", "for", "in", "on", "and", "with", "from", "to", "by", "at", "vol",
        "vols", "no", "nos", "p", "pp", "ed", "eds", "et", "al", "doi", "url", "ibid", "op", "cit",
        "cf", "j", "int", "acad", "sci", "res", "educ", "soc", "rev", "proc", "ann", "br", "med",
        "chem", "phys", "biol", "comp", "stud", "comm", "univ", "dept", "iss", "issue", "suppl",
        "ser", "fig", "tab", "chap", "ch",
    ];
    content
        .split_whitespace()
        .filter_map(|token| {
            let token = token.trim_matches(|character: char| {
                matches!(
                    character,
                    '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '.' | '"' | '\''
                )
            });
            let lowercase = token.to_ascii_lowercase();
            if lowercase.starts_with("http://")
                || lowercase.starts_with("https://")
                || lowercase.starts_with("www.")
                || lowercase.starts_with("doi:")
                || lowercase == "doi"
                || lowercase == "url"
                || lowercase.contains("doi.org/")
            {
                return None;
            }
            (token
                .chars()
                .all(|character| character.is_ascii_alphabetic())
                && token.len() >= 3
                && !NON_FIELD_WORDS.contains(&lowercase.as_str()))
            .then_some(lowercase)
        })
        .take(2)
        .count()
        >= 2
}

fn reference_text_after_year(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    bytes.windows(4).enumerate().find_map(|(start, window)| {
        (window.iter().all(u8::is_ascii_digit)
            && matches!(window[0], b'1' | b'2')
            && matches!(window[1], b'0' | b'9'))
        .then(|| &text[start + 4..])
    })
}

fn numeric_reference(text: &str) -> bool {
    let Some(numbered) = text.strip_prefix('[') else {
        let digits = text.chars().take_while(char::is_ascii_digit).count();
        return digits > 0 && text[digits..].starts_with('.');
    };
    let Some((digits, _)) = numbered.split_once(']') else {
        return false;
    };
    !digits.is_empty() && digits.chars().all(|character| character.is_ascii_digit())
}

fn has_year(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(4).any(|window| {
        window.iter().all(u8::is_ascii_digit)
            && matches!(window[0], b'1' | b'2')
            && matches!(window[1], b'0' | b'9')
    })
}

fn is_hangul(character: char) -> bool {
    matches!(character as u32, 0xAC00..=0xD7A3 | 0x1100..=0x11FF)
}

fn markdown_captions(
    body: &str,
    caption_language: Option<&str>,
    map: Option<&PaperMap>,
) -> Vec<PaperCaption> {
    let lines: Vec<_> = body.lines().collect();
    let mut table_ranges = Vec::new();
    let mut images = Vec::new();
    let mut current_image: Option<(std::ops::Range<usize>, String)> = None;
    for (event, range) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(_)) => table_ranges.push(range),
            Event::Start(Tag::Image { .. }) => current_image = Some((range, String::new())),
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, alt)) = current_image.as_mut() {
                    alt.push_str(&text);
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((image_range, alt)) = current_image.take()
                    && !alt.trim().is_empty()
                    && let Some(english) = image_caption_english(body, &image_range)
                {
                    images.push((alt.trim().to_owned(), english));
                }
            }
            _ => {}
        }
    }

    let mut captions = Vec::new();
    for range in table_ranges {
        if lines.is_empty() {
            continue;
        }
        let last_table_line =
            markdown_line_index(body, range.end.saturating_sub(1).max(range.start));
        let caption_line = if lines
            .get(last_table_line)
            .is_some_and(|line| line.trim_start().starts_with("Table:"))
        {
            Some(last_table_line)
        } else {
            let mut candidate = last_table_line + 1;
            while lines
                .get(candidate)
                .is_some_and(|line| line.trim().is_empty())
            {
                candidate += 1;
            }
            (candidate < lines.len()).then_some(candidate)
        };
        let Some(line) = caption_line.and_then(|line| lines.get(line)) else {
            continue;
        };
        let Some(rest) = line.trim().strip_prefix("Table:") else {
            continue;
        };
        let Some((attribute_start, english)) = trailing_caption_label(rest, "tbl") else {
            continue;
        };
        let text = rest[..attribute_start].trim();
        captions.push(PaperCaption {
            role: "table".to_owned(),
            text: caption_language_text(text, english, caption_language),
            placement: markdown_caption_placement(map, PaperCaptionPlacementRole::Table).to_owned(),
        });
    }

    for (alt, english) in images {
        captions.push(PaperCaption {
            role: "figure".to_owned(),
            text: caption_language_text(&alt, english.as_deref(), caption_language),
            placement: markdown_caption_placement(map, PaperCaptionPlacementRole::Figure)
                .to_owned(),
        });
    }
    captions
}

fn markdown_line_index(markdown: &str, offset: usize) -> usize {
    markdown[..offset.min(markdown.len())]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
}

fn image_caption_english(
    markdown: &str,
    image_range: &std::ops::Range<usize>,
) -> Option<Option<String>> {
    let line_end = markdown[image_range.end..]
        .find('\n')
        .map_or(markdown.len(), |offset| image_range.end + offset);
    let suffix = &markdown[image_range.end..line_end];
    let attribute_source = suffix.trim_start();
    if !attribute_source.starts_with("{#fig:") {
        return None;
    }
    let mut quoted = false;
    let mut escaped = false;
    let attribute_end = attribute_source
        .char_indices()
        .find_map(|(index, character)| {
            if character == '"' && !escaped {
                quoted = !quoted;
            }
            let end = (character == '}' && !quoted).then_some(index + character.len_utf8());
            escaped = character == '\\' && !escaped;
            if character != '\\' {
                escaped = false;
            }
            end
        })?;
    let (_, english) = trailing_caption_label(&attribute_source[..attribute_end], "fig")?;
    Some(english.map(str::to_owned))
}

fn trailing_caption_label<'a>(line: &'a str, kind: &str) -> Option<(usize, Option<&'a str>)> {
    let trimmed_end = line.trim_end();
    if !trimmed_end.ends_with('}') {
        return None;
    }
    let start = trimmed_end.rfind("{#")?;
    let content = &trimmed_end[start + 2..trimmed_end.len() - 1];
    let prefix = format!("{kind}:");
    let id = content.strip_prefix(&prefix)?.split_whitespace().next()?;
    if id.is_empty()
        || !id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':')
        })
    {
        return None;
    }
    let english = content.find("caption_en=\"").and_then(|start| {
        content[start + "caption_en=\"".len()..]
            .find('"')
            .map(|end| &content[start + "caption_en=\"".len()..][..end])
    });
    Some((start, english))
}

fn caption_language_text<'a>(
    text: &'a str,
    english: Option<&'a str>,
    language: Option<&str>,
) -> String {
    if language == Some("english")
        && let Some(english) = english.map(str::trim).filter(|english| !english.is_empty())
    {
        return english.to_owned();
    }
    text.to_owned()
}

fn markdown_caption_placement(
    map: Option<&PaperMap>,
    role: PaperCaptionPlacementRole,
) -> &'static str {
    let default = match role {
        PaperCaptionPlacementRole::Figure => PaperCaptionSide::Bottom,
        PaperCaptionPlacementRole::Table => PaperCaptionSide::Top,
    };
    match map
        .and_then(|map| map.caption_placement.get(&role))
        .copied()
        .unwrap_or(default)
    {
        PaperCaptionSide::Left => "left",
        PaperCaptionSide::Right => "right",
        PaperCaptionSide::Top => "top",
        PaperCaptionSide::Bottom => "bottom",
    }
}

fn material_from_document(
    path: &Path,
    document: &Document,
    map: &PaperMap,
    venue: &VenueProfile,
    variant: VenueVariant,
) -> anyhow::Result<PaperLintMaterial> {
    let mut material = PaperLintMaterial::default();
    // Required blocks reflect visible role-mapped paragraphs, not summary metadata.
    let mut paragraphs = Vec::new();
    for section in &document.sections {
        collect_paragraphs(
            &section.paragraphs,
            &mut paragraphs,
            &mut material.captions,
            venue.caption_language.as_deref(),
        );
    }
    let mut by_style = std::collections::HashMap::<u16, Vec<String>>::new();
    for paragraph in &paragraphs {
        by_style
            .entry(paragraph.style.0)
            .or_default()
            .push(paragraph.own_text());
    }
    let mut references = Vec::new();
    let mut orcid_source = String::new();
    for (role, proposal) in &map.roles {
        let values = by_style
            .get(&(proposal.style.id as u16))
            .into_iter()
            .flatten()
            .map(|text| text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>();
        if values.is_empty() {
            continue;
        }
        let joined = values.join("\n");
        match role {
            PaperRole::Title => put_field(&mut material, "title", &joined),
            PaperRole::TitleEn => put_field(&mut material, "title_en", &joined),
            PaperRole::Author | PaperRole::AuthorEn => put_field(&mut material, "authors", &joined),
            PaperRole::Abstract => put_field(&mut material, "abstract", &joined),
            PaperRole::AbstractEn => put_field(&mut material, "abstract_en", &joined),
            PaperRole::Keywords => {
                material.keywords = split_keyword_text(&joined);
                put_field(&mut material, "keywords", &joined);
            }
            PaperRole::KeywordsEn => put_field(&mut material, "keywords_en", &joined),
            PaperRole::Acknowledgement => put_field(&mut material, "acknowledgement", &joined),
            PaperRole::Bio => put_field(&mut material, "bio", &joined),
            PaperRole::Reference => references.extend(
                values
                    .iter()
                    .map(|text| reference_from_text((*text).to_owned(), false, false)),
            ),
            PaperRole::ReferenceHeading
            | PaperRole::AbstractHeading
            | PaperRole::Heading1
            | PaperRole::Heading2
            | PaperRole::Heading3
            | PaperRole::Heading4
            | PaperRole::Body
            | PaperRole::BodyFirst
            | PaperRole::CaptionFigure
            | PaperRole::CaptionTable
            | PaperRole::CaptionEquation
            | PaperRole::TableText
            | PaperRole::Equation
            | PaperRole::Footnote
            | PaperRole::AppendixHeading
            | PaperRole::BioHeading
            | PaperRole::Affiliation
            | PaperRole::AffiliationEn => {}
        }
        if matches!(role, PaperRole::Author | PaperRole::AuthorEn) {
            orcid_source.push_str(&joined);
            orcid_source.push('\n');
        }
    }
    if !references.is_empty() {
        material.fields.insert(
            "references".to_owned(),
            references
                .iter()
                .map(|reference| reference.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    material.references = references;
    if regex::Regex::new(r"(?i)\b[0-9]{4}-[0-9]{4}-[0-9]{4}-[0-9]{3}[0-9X]\b")
        .expect("static ORCID regex")
        .is_match(&orcid_source)
    {
        material
            .fields
            .insert("orcid".to_owned(), "present".to_owned());
    }
    if let Some(page_limit) = venue.page_limit {
        let _ = page_limit;
        material.page_count = Some(hwp_render::count_pages(document, &Default::default()));
        material.page_count_basis = Some(PageCountBasis::BuiltDocument);
    }
    if venue
        .blind_review
        .as_ref()
        .is_some_and(|rule| rule.required_on.contains(&variant))
    {
        let scan = crate::commands::paper_anonymize::lint_blind_review_file(path, map)?;
        material.blind_review_issue = scan.identity_issue;
        material.blind_review_unverified_preview = scan.unverified_preview;
    }
    Ok(material)
}

fn put_field(material: &mut PaperLintMaterial, key: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        material.fields.insert(key.to_owned(), value.to_owned());
    }
}

fn split_keyword_text(text: &str) -> Vec<String> {
    text.split([',', ';', '·', '|', '\n'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn collect_paragraphs<'a>(
    paragraphs: &'a [Paragraph],
    output: &mut Vec<&'a Paragraph>,
    captions: &mut Vec<PaperCaption>,
    caption_language: Option<&str>,
) {
    for paragraph in paragraphs {
        output.push(paragraph);
        for control in &paragraph.controls {
            match control {
                Control::Table(table) => {
                    if let Some(caption) = &table.caption {
                        push_caption(captions, "table", caption, caption_language);
                        collect_paragraphs(&caption.paragraphs, output, captions, caption_language);
                    }
                    for cell in &table.cells {
                        collect_paragraphs(&cell.paragraphs, output, captions, caption_language);
                    }
                }
                Control::Picture(picture) => {
                    if let Some(caption) = &picture.caption {
                        push_caption(captions, "figure", caption, caption_language);
                        collect_paragraphs(&caption.paragraphs, output, captions, caption_language);
                    }
                }
                Control::Generic(generic) => {
                    if let Some(caption) = &generic.caption {
                        if generic.equation.is_none() {
                            push_caption(captions, "figure", caption, caption_language);
                        }
                        collect_paragraphs(&caption.paragraphs, output, captions, caption_language);
                    }
                    for list in &generic.paragraph_lists {
                        collect_paragraphs(&list.paragraphs, output, captions, caption_language);
                    }
                }
                _ => {}
            }
        }
    }
}

fn push_caption(
    captions: &mut Vec<PaperCaption>,
    role: &str,
    caption: &Caption,
    caption_language: Option<&str>,
) {
    let paragraphs = caption
        .paragraphs
        .iter()
        .map(Paragraph::own_text)
        .collect::<Vec<_>>();
    let text = caption_text_for_language(&paragraphs, caption_language);
    let placement = match caption.side {
        hwp_model::CaptionSide::Left => "left",
        hwp_model::CaptionSide::Right => "right",
        hwp_model::CaptionSide::Top => "top",
        hwp_model::CaptionSide::Bottom => "bottom",
    };
    if !text.trim().is_empty() {
        captions.push(PaperCaption {
            role: role.to_owned(),
            text,
            placement: placement.to_owned(),
        });
    }
}

fn caption_text_for_language(paragraphs: &[String], language: Option<&str>) -> String {
    let joined = paragraphs.join(" ");
    if language != Some("english") {
        return joined;
    }

    for paragraph in paragraphs {
        if let Some(english) = bracketed_english_caption(paragraph) {
            return english;
        }
    }
    if let Some(english) = paragraphs
        .iter()
        .skip(1)
        .find(|paragraph| is_english_caption(paragraph))
    {
        return english.trim().to_owned();
    }
    if paragraphs
        .first()
        .is_some_and(|paragraph| is_english_caption(paragraph))
    {
        return paragraphs[0].trim().to_owned();
    }
    joined
}

fn bracketed_english_caption(text: &str) -> Option<String> {
    let start = text.rfind('[')?;
    let end = text[start + 1..].find(']')? + start + 1;
    let candidate = text[start + 1..end].trim();
    is_english_caption(candidate).then(|| candidate.to_owned())
}

fn is_english_caption(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && !text.chars().any(is_hangul)
        && text
            .chars()
            .any(|character| character.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equation_caption_is_not_treated_as_a_figure_caption() {
        use hwp_model::{CaptionDirection, CaptionSide, GenericControl};

        let equation = GenericControl {
            ctrl_id: *b"eqed",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: Some(Box::new(hwp_model::Equation::default())),
            column_def: None,
            caption: Some(Caption {
                side: CaptionSide::Right,
                direction: CaptionDirection::Horizontal,
                gap: 0,
                width: None,
                last_width: 0,
                paragraphs: vec![Paragraph::default()],
            }),
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        };
        let paragraph = Paragraph {
            controls: vec![Control::Generic(equation)],
            ..Paragraph::default()
        };
        let mut paragraphs = Vec::new();
        let mut captions = Vec::new();
        let source = [paragraph];

        collect_paragraphs(&source, &mut paragraphs, &mut captions, None);

        assert!(captions.is_empty());
        assert_eq!(paragraphs.len(), 2, "caption text remains lintable");
    }

    #[test]
    fn built_caption_language_uses_the_english_translation() {
        use hwp_model::{CaptionDirection, CaptionSide, Control};

        let mut document = hwp_convert::from_markdown("| A | B |\n| --- | --- |\n| 1 | 2 |\n");
        let caption_paragraphs: Vec<Paragraph> = ["Table 1 결과", "Results"]
            .into_iter()
            .map(|text| hwp_convert::from_markdown(text).sections[0].paragraphs[0].clone())
            .collect();
        let mut found_table = false;
        for paragraph in document
            .sections
            .iter_mut()
            .flat_map(|section| &mut section.paragraphs)
        {
            for control in &mut paragraph.controls {
                if let Control::Table(table) = control {
                    table.caption = Some(Caption {
                        side: CaptionSide::Top,
                        direction: CaptionDirection::Horizontal,
                        gap: 0,
                        width: None,
                        last_width: 0,
                        paragraphs: caption_paragraphs.clone(),
                    });
                    found_table = true;
                }
            }
        }
        assert!(found_table, "synthetic Markdown yields a table control");

        let map = hwp_cli::paper_map::inspect(&document, "fixture".to_owned());
        let profile: VenueProfile = serde_json::from_str(
            r#"{
                "contract": "venue-profile-v1",
                "id": "caption-english-fixture",
                "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
                "caption_language": "english"
            }"#,
        )
        .unwrap();
        let material = material_from_document(
            Path::new("built.hwpx"),
            &document,
            &map,
            &profile,
            VenueVariant::Review,
        )
        .unwrap();

        assert_eq!(material.captions[0].text, "Results");
        assert!(lint_paper_material(&profile, &material, VenueVariant::Review).is_empty());
        assert_eq!(
            caption_text_for_language(&["Figure 1 그림 [Diagram]".to_owned()], Some("english")),
            "Diagram"
        );
    }

    #[test]
    fn required_blocks_ignore_summary_metadata_without_visible_roles() {
        let mut document = Document::default();
        document.metadata.title = Some("Summary-only title".to_owned());
        document.metadata.author = Some("Summary-only author".to_owned());
        let map = hwp_cli::paper_map::inspect(&document, "fixture".to_owned());
        let profile: VenueProfile = serde_json::from_str(
            r#"{
                "contract": "venue-profile-v1",
                "id": "visible-block-fixture",
                "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
                "required_blocks": {"all": ["title", "authors"]}
            }"#,
        )
        .unwrap();

        let material = material_from_document(
            Path::new("built.hwpx"),
            &document,
            &map,
            &profile,
            VenueVariant::Final,
        )
        .unwrap();
        let findings = lint_paper_material(&profile, &material, VenueVariant::Final);

        assert!(!material.fields.contains_key("title"));
        assert!(!material.fields.contains_key("authors"));
        assert_eq!(
            findings
                .iter()
                .filter(|finding| finding.rule_id == "paper/required-block")
                .count(),
            2,
            "visible title and author blocks are both missing: {findings:?}"
        );
    }

    #[test]
    fn reference_classification_ignores_doi_urls_and_keeps_styles_exclusive() {
        let korean_doi = reference_from_text(
            "한국어 논문 https://doi.org/10.1234/ABC".to_owned(),
            false,
            false,
        );
        assert_eq!(korean_doi.language.as_deref(), Some("ko"));
        assert!(!korean_doi.english_fields);

        let abbreviations = reference_from_text(
            "한국어 논문 (2021). J. Educ. Res., Vol. 3, No. 2, pp. 1-10.".to_owned(),
            false,
            false,
        );
        assert!(!abbreviations.english_fields);

        let translated_title = reference_from_text(
            "한국어 논문 (2021). English translated title. Journal of Testing.".to_owned(),
            false,
            false,
        );
        assert!(translated_title.english_fields);

        let numeric_year = reference_from_text("[1] Lee (2020), Journal".to_owned(), false, false);
        assert!(numeric_year.numeric);
        assert!(!numeric_year.author_year);
    }

    #[test]
    fn keyword_text_splits_separate_paragraphs() {
        assert_eq!(
            split_keyword_text("language\nmodels"),
            ["language", "models"]
        );
    }

    #[test]
    fn markdown_orcid_requirement_matches_build_when_one_author_has_orcid() {
        let venue: VenueProfile = serde_json::from_str(
            r#"{
                "contract": "venue-profile-v1",
                "id": "orcid-fixture",
                "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
                "required_blocks": {"all": ["orcid"]}
            }"#,
        )
        .unwrap();
        let markdown = "---\nauthors:\n  - name: Ada Lee\n    orcid: 0000-0002-1825-0097\n  - name: Grace Hopper\n---\n\nBody text.\n";
        let material = material_from_markdown(
            Path::new("manuscript.md"),
            markdown,
            &venue,
            VenueVariant::Final,
            None,
        )
        .unwrap();
        assert!(material.fields.contains_key("orcid"));
        assert!(lint_paper_material(&venue, &material, VenueVariant::Final).is_empty());
    }

    #[test]
    fn markdown_references_join_soft_wrapped_lines_and_split_entries() {
        assert_eq!(
            markdown_reference_lines(
                "# References\n\n- [1] Lee (2020), Journal title\n  continuation text\n- [2] Kim (2021), Another journal\n"
            ),
            [
                "[1] Lee (2020), Journal title continuation text",
                "[2] Kim (2021), Another journal"
            ]
        );
    }

    #[test]
    fn markdown_references_require_an_exact_heading_and_skip_code_blocks() {
        assert_eq!(
            markdown_reference_lines(
                "#tag References\n\nNot a references section.\n\n# Cross-references\n\n[9] Not a reference section.\n\n# References\n\n[1] Lee (2020), Journal title\n\n```text\n[2] Fake (2021), Code reference\n# References\n```\n\n[3] Kim (2021), Another journal\n\n# Body\n\nNot a reference.\n"
            ),
            [
                "[1] Lee (2020), Journal title",
                "[3] Kim (2021), Another journal"
            ]
        );
    }

    #[test]
    fn markdown_references_include_subheadings_until_the_next_peer_heading() {
        assert_eq!(
            markdown_reference_lines(
                "# References\n\n## 국내 문헌\n\n[1] 홍길동 (2020), 학술지\n\n## 해외 문헌\n\n[2] Lee (2021), Journal\n\n# Body\n\nNot a reference.\n"
            ),
            ["[1] 홍길동 (2020), 학술지", "[2] Lee (2021), Journal"]
        );
    }

    #[test]
    fn markdown_captions_match_paper_build_labels_and_defaults() {
        let source = "Table: ignored above-table caption {#tbl:ignored}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\nTable: 결과 {#tbl:results caption_en=\"Results\"}\n\n![그림 설명](figure.png) {#fig:diagram caption_en=\"Diagram\"}\n\nFigure: ignored directive\n\n![unlabeled](other.png)\n";
        let captions = markdown_captions(source, Some("english"), None);
        assert_eq!(captions.len(), 2, "only captions that paper build emits");
        assert!(captions.iter().any(|caption| {
            caption.role == "table" && caption.text == "Results" && caption.placement == "top"
        }));
        assert!(captions.iter().any(|caption| {
            caption.role == "figure" && caption.text == "Diagram" && caption.placement == "bottom"
        }));

        let korean_captions = markdown_captions(source, Some("korean"), None);
        assert!(korean_captions.iter().any(|caption| {
            caption.role == "table" && caption.text == "결과" && caption.placement == "top"
        }));
        assert!(korean_captions.iter().any(|caption| {
            caption.role == "figure" && caption.text == "그림 설명" && caption.placement == "bottom"
        }));
    }

    #[test]
    fn page_estimate_includes_manuscript_front_matter_fields() {
        let front: serde_yaml::Value = serde_yaml::from_str(
            "title: Paper\nabstract: Korean abstract\nabstract_en: English abstract\nkeywords: [one, two]\nbio: {author: Biography}\nreferences: [{title: Ignored front-matter reference}]\n",
        )
        .unwrap();
        let layout = markdown_layout_input(Some(&front), "Body text", VenueVariant::Final);
        for text in [
            "Paper",
            "Korean abstract",
            "English abstract",
            "one",
            "two",
            "Biography",
            "Body text",
        ] {
            assert!(
                layout.contains(text),
                "layout input omitted {text:?}: {layout}"
            );
        }
        assert!(
            !layout.contains("Ignored front-matter reference"),
            "{layout}"
        );
    }

    #[test]
    fn markdown_page_estimate_uses_variant_emitted_front_matter() {
        let front: serde_yaml::Value = serde_yaml::from_str(
            "title: Paper\ntitle_en: English title\nabstract: Korean abstract\nabstract_en: English abstract\nacknowledgement: Acknowledgements\nkeywords: [one]\nkeywords_en: [two]\nauthors:\n  - name: Ada Lee\n    name_en: Ada\n    affiliation: Lab\n    affiliation_en: English Lab\n    email: ada@example.org\n    orcid: 0000-0002-1825-0097\n    corresponding: true\nbio: {Ada Lee: Biography}\n",
        )
        .unwrap();

        let review = markdown_layout_input(Some(&front), "Body text", VenueVariant::Review);
        assert!(review.contains("Paper"));
        assert!(review.contains("Korean abstract"));
        assert!(review.contains("English abstract"));
        assert!(review.contains("one"));
        assert!(review.contains("two"));
        assert!(!review.contains("Ada Lee"), "{review}");
        assert!(!review.contains("Acknowledgements"), "{review}");
        assert!(!review.contains("Biography"), "{review}");

        let final_layout = markdown_layout_input(Some(&front), "Body text", VenueVariant::Final);
        for emitted in [
            "Ada Lee",
            "English Lab",
            "ada@example.org",
            "ORCID: 0000-0002-1825-0097",
            "Acknowledgements",
            "Biography",
        ] {
            assert!(final_layout.contains(emitted), "{final_layout}");
        }
    }

    #[test]
    fn markdown_blind_review_checks_emitted_front_matter_but_not_author_list() {
        let venue: VenueProfile = serde_json::from_str(
            r#"{
                "contract": "venue-profile-v1",
                "id": "blind-review-fixture",
                "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
                "blind_review": {"required_on": ["review"]}
            }"#,
        )
        .unwrap();
        let exposed = "---\ntitle: 'A study by Ada Lee'\nauthors: [{name: Ada Lee}]\n---\n\nBody without an author name.\n";
        let exposed_material = material_from_markdown(
            Path::new("manuscript.md"),
            exposed,
            &venue,
            VenueVariant::Review,
            None,
        )
        .unwrap();
        assert!(exposed_material.blind_review_issue);

        let clean = "---\ntitle: A study\nauthors: [{name: Ada Lee}]\n---\n\nBody without an author name.\n";
        let clean_material = material_from_markdown(
            Path::new("manuscript.md"),
            clean,
            &venue,
            VenueVariant::Review,
            None,
        )
        .unwrap();
        assert!(!clean_material.blind_review_issue);
    }

    #[test]
    fn markdown_required_blocks_follow_review_and_final_emitted_fields() {
        let venue: VenueProfile = serde_json::from_str(
            r#"{
                "contract": "venue-profile-v1",
                "id": "variant-required-block-fixture",
                "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
                "required_blocks": {"all": ["authors", "acknowledgement", "bio"]}
            }"#,
        )
        .unwrap();
        let markdown = "---\ntitle: A study\nauthors: [{name: Ada Lee}]\nacknowledgement: Thanks\nbio: {Ada Lee: Biography}\n---\n\nBody.\n";

        let review = material_from_markdown(
            Path::new("manuscript.md"),
            markdown,
            &venue,
            VenueVariant::Review,
            None,
        )
        .unwrap();
        assert!(!review.fields.contains_key("authors"));
        assert!(!review.fields.contains_key("acknowledgement"));
        assert!(!review.fields.contains_key("bio"));
        assert_eq!(
            lint_paper_material(&venue, &review, VenueVariant::Review)
                .iter()
                .filter(|finding| finding.rule_id == "paper/required-block")
                .count(),
            3,
            "review lint must not count front-matter blocks removed by paper build"
        );

        let final_material = material_from_markdown(
            Path::new("manuscript.md"),
            markdown,
            &venue,
            VenueVariant::Final,
            None,
        )
        .unwrap();
        for field in ["authors", "acknowledgement", "bio"] {
            assert!(final_material.fields.contains_key(field), "{field}");
        }
        assert!(
            lint_paper_material(&venue, &final_material, VenueVariant::Final).is_empty(),
            "final lint should match the blocks paper build emits"
        );
    }

    #[test]
    fn bounded_read_accepts_input_within_the_cap() {
        let text = read_bounded(std::io::Cursor::new("시행: 2020.7.8\n"), MAX_STDIN_BYTES).unwrap();
        assert_eq!(text, "시행: 2020.7.8\n");
    }

    #[test]
    fn bounded_read_rejects_over_cap_naming_the_limit() {
        // A small stand-in cap keeps the test fast; the message must name it.
        let err = read_bounded(std::io::Cursor::new(vec![b'a'; 65]), 64).unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("64바이트"),
            "error must name the limit: {message}"
        );
    }

    #[test]
    fn error_variant_report_matches_schema_v1() {
        // WR-1: the MCP-facing failure report is a deliberate lint-report-v1
        // variant (same contract, empty findings, optional `error` string) and
        // must validate against the published schema.
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../schemas/lint-report-v1.schema.json"
        ))
        .unwrap();
        let validator = jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(&schema)
            .unwrap();
        let report = lint_path_json(
            Path::new("/nonexistent/hwp-lint-wr1-does-not-exist.md"),
            LintProfile::Gongmun,
        );
        assert!(
            report.get("error").is_some(),
            "unreadable input reports the error field: {report}"
        );
        assert!(
            validator.is_valid(&report),
            "schema rejected the error-variant report: {report}"
        );
    }
}
