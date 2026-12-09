//! `hwp lint` — official-document notation/structure lint (공문서 표기법·구조 검사).
//!
//! Advisory by default: findings never affect the exit code unless `--strict` is
//! given AND at least one error-severity finding exists (D-05). The JSON report
//! follows the hwp-lint-report-v1 contract (D-06, published at
//! `schemas/lint-report-v1.schema.json` — additive-only thereafter). Lint is
//! read-only — the input file is never modified, created or deleted.

use std::io::Read as _;
use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel};
use hwp_cli::paper_map::{PaperMap, PaperRole};
use hwp_cli::terminal_output::{Marker, OutputPolicy};
use hwp_convert::lint::{
    Finding, LintProfile, PaperCaption, PaperLintMaterial, PaperReference, Severity, VenueProfile,
    VenueVariant, lint_markdown, lint_paper_material,
};
use hwp_model::{Caption, Control, Document, Paragraph};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

/// stdin read cap, mirroring the MCP `MAX_READ_BYTES` convention.
const MAX_STDIN_BYTES: u64 = 16 * 1024 * 1024;

/// D-02 note carried in every finding's `context` when the input reached the
/// engine via markdown conversion from a binary .hwp/.hwpx. A fixed string,
/// never content (T-02.3-04); it names the conversion path and the merged-cell
/// HTML-block blind spot (RESEARCH Pitfall 3) so a conversion artifact is never
/// mistaken for a source-document defect.
const VIA_CONVERSION_NOTE: &str =
    "markdown 변환 경유 입력입니다 — 병합 셀 표(HTML 블록) 안의 내용은 검사하지 않습니다";

/// The lint input: markdown text plus whether it arrived via binary→markdown
/// conversion (drives the D-02 `context` note in the JSON report).
struct LintInput {
    markdown: String,
    via_conversion: bool,
    document: Option<Document>,
    format: Option<crate::format::FileFormat>,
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
            format: None,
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
            format: Some(crate::format::detect(path)?),
        });
    }
    Ok(LintInput {
        markdown: std::fs::read_to_string(path)?,
        via_conversion: false,
        document: None,
        format: None,
    })
}

/// Builds the hwp-lint-report-v1 JSON object for already-computed findings (D-06
/// field set; the profile is echoed per D-04). When the input arrived via
/// binary→markdown conversion, every finding carries the D-02 `context` note.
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
                if via_conversion {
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
        let map = map_path.map(read_paper_map).transpose()?;
        let binary_input = input.format.is_some();
        anyhow::ensure!(
            binary_input == input.document.is_some(),
            "lint input format could not be classified"
        );
        if binary_input && map.is_none() {
            anyhow::bail!(".hwp/.hwpx 입력에는 --map paper-map-v1.json이 필요합니다");
        }
        let material = if let Some(document) = &input.document {
            let map = map.as_ref().expect("binary lint requires a map");
            validate_map_for_document(map, document)?;
            material_from_document(file, document, map, &venue, variant)?
        } else {
            material_from_markdown(file, &input.markdown, &venue, variant)?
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
                    Lang::En => finding.english_message(),
                    Lang::Ko => &finding.message,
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
    let bytes = std::fs::read(path)?;
    let profile: VenueProfile = serde_json::from_slice(&bytes)
        .map_err(|error| anyhow::anyhow!("venue-profile-v1 JSON을 읽을 수 없습니다: {error}"))?;
    profile.validate().map_err(anyhow::Error::msg)?;
    Ok(profile)
}

fn read_paper_map(path: &Path) -> anyhow::Result<PaperMap> {
    let bytes = std::fs::read(path)?;
    serde_json::from_slice(&bytes)
        .map_err(|error| anyhow::anyhow!("paper-map-v1 JSON을 읽을 수 없습니다: {error}"))
}

fn validate_map_for_document(map: &PaperMap, document: &Document) -> anyhow::Result<()> {
    for (role, proposal) in &map.roles {
        let style = document
            .header
            .styles
            .get(proposal.style.id)
            .ok_or_else(|| {
                anyhow::anyhow!("paper map role {role:?} points outside the document styles")
            })?;
        anyhow::ensure!(
            style.name == proposal.style.name,
            "paper map role {role:?} does not match document style {}",
            proposal.style.id
        );
    }
    Ok(())
}

fn material_from_markdown(
    path: &Path,
    markdown: &str,
    venue: &VenueProfile,
    variant: VenueVariant,
) -> anyhow::Result<PaperLintMaterial> {
    let front = crate::commands::paper_front_matter::front_matter_value(markdown)?;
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
            ("acknowledgement", "acknowledgement"),
        ] {
            if let Some(text) = front.get(yaml_key).and_then(serde_yaml::Value::as_str) {
                material.fields.insert(key.to_owned(), text.to_owned());
            }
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
            let all_orcids_present = !authors.is_empty()
                && authors.iter().all(|author| {
                    author
                        .get("orcid")
                        .and_then(serde_yaml::Value::as_str)
                        .is_some_and(|orcid| !orcid.trim().is_empty())
                });
            if all_orcids_present {
                let orcids = authors
                    .iter()
                    .filter_map(|author| author.get("orcid").and_then(serde_yaml::Value::as_str))
                    .collect::<Vec<_>>()
                    .join(", ");
                material.fields.insert("orcid".to_owned(), orcids);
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
        material.references = yaml_references(front.get("references"));
    }

    if material.references.is_empty() {
        material.references.extend(
            markdown_reference_lines(body)
                .into_iter()
                .map(|line| reference_from_text(line, false, false)),
        );
    }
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
    material.captions = markdown_captions(body);
    if let Some(page_limit) = venue.page_limit {
        let _ = page_limit;
        let options = hwp_convert::MarkdownImportOptions {
            base_dir: path.parent(),
            ..Default::default()
        };
        let estimate_markdown = markdown_layout_input(front.as_ref(), body);
        let document = hwp_convert::from_markdown_with(&estimate_markdown, &options);
        material.page_count = Some(hwp_render::count_pages(&document, &Default::default()));
    }
    if venue
        .blind_review
        .as_ref()
        .is_some_and(|rule| rule.required_on.contains(&variant))
    {
        let names = crate::commands::paper_front_matter::author_identifiers_if_present(markdown)?;
        material.blind_review_issue =
            crate::commands::paper_anonymize::lint_blind_review_markdown(body, &names);
    }
    Ok(material)
}

fn markdown_layout_input(front: Option<&serde_yaml::Value>, body: &str) -> String {
    let mut blocks = Vec::new();
    if let Some(front) = front {
        for key in [
            "title",
            "title_en",
            "abstract",
            "abstract_en",
            "acknowledgement",
        ] {
            if let Some(text) = front
                .get(key)
                .and_then(serde_yaml::Value::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
            {
                blocks.push(text.to_owned());
            }
        }
        if let Some(authors) = front
            .get("authors")
            .and_then(serde_yaml::Value::as_sequence)
        {
            for author in authors {
                for key in [
                    "name",
                    "name_en",
                    "affiliation",
                    "affiliation_en",
                    "email",
                    "orcid",
                ] {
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
        }
        blocks.extend(yaml_strings(front.get("keywords")));
        blocks.extend(yaml_strings(front.get("keywords_en")));
        if let Some(bio) = front.get("bio").and_then(serde_yaml::Value::as_mapping) {
            blocks.extend(
                bio.values()
                    .filter_map(serde_yaml::Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned),
            );
        }
        blocks.extend(
            yaml_references(front.get("references"))
                .into_iter()
                .map(|reference| reference.text),
        );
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

fn yaml_references(value: Option<&serde_yaml::Value>) -> Vec<PaperReference> {
    let Some(serde_yaml::Value::Sequence(references)) = value else {
        return Vec::new();
    };
    references
        .iter()
        .filter_map(|reference| match reference {
            serde_yaml::Value::String(text) => {
                Some(reference_from_text(text.clone(), false, false))
            }
            serde_yaml::Value::Mapping(fields) => {
                let field = |name: &str| {
                    fields
                        .get(serde_yaml::Value::String(name.to_owned()))
                        .and_then(serde_yaml::Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                };
                let text = [
                    "author",
                    "author_en",
                    "author_roman",
                    "year",
                    "title",
                    "title_en",
                    "container",
                    "container_en",
                    "doi",
                ]
                .into_iter()
                .filter_map(&field)
                .collect::<Vec<_>>()
                .join(" ");
                let language = field("language").map(str::to_ascii_lowercase);
                let english_fields = ["title_en", "container_en", "author_en", "author_roman"]
                    .iter()
                    .any(|key| field(key).is_some());
                let doi = field("doi").is_some();
                Some(
                    reference_from_text(text, language.as_deref() == Some("ko"), english_fields)
                        .with_language(language, doi),
                )
            }
            _ => None,
        })
        .collect()
}

trait ReferenceLanguage {
    fn with_language(self, language: Option<String>, doi: bool) -> Self;
}

impl ReferenceLanguage for PaperReference {
    fn with_language(mut self, language: Option<String>, doi: bool) -> Self {
        if language.is_some() {
            self.language = language;
        }
        self.doi |= doi;
        self
    }
}

fn markdown_reference_lines(body: &str) -> Vec<String> {
    let mut in_references = false;
    let mut found = Vec::new();
    let mut current = String::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            let heading = heading.trim().to_ascii_lowercase();
            if heading.contains("references") || heading.contains("참고문헌") {
                in_references = true;
                continue;
            }
            if in_references {
                push_markdown_reference(&mut found, &mut current);
                break;
            }
        }
        if !in_references {
            continue;
        }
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
    text.split_whitespace().any(|token| {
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
            return false;
        }
        token
            .chars()
            .any(|character| character.is_ascii_alphabetic())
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

fn markdown_captions(body: &str) -> Vec<PaperCaption> {
    const UNKNOWN_PLACEMENT: &str = "unknown";
    let lines: Vec<_> = body.lines().collect();
    let mut images = Vec::new();
    let mut current_image: Option<(usize, String)> = None;
    for (event, span) in Parser::new_ext(body, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Image { .. }) => {
                let line = body[..span.start]
                    .bytes()
                    .filter(|byte| *byte == b'\n')
                    .count();
                current_image = Some((line, String::new()));
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, alt)) = current_image.as_mut() {
                    alt.push_str(&text);
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((line, alt)) = current_image.take() {
                    if !alt.trim().is_empty() {
                        images.push((line, alt.trim().to_owned()));
                    }
                }
            }
            _ => {}
        }
    }

    let mut directives = Vec::new();
    for (line, source) in lines.iter().enumerate() {
        let trimmed = source.trim();
        let directive = [
            ("table:", "table"),
            ("figure:", "figure"),
            ("fig.:", "figure"),
        ]
        .into_iter()
        .find_map(|(prefix, role)| {
            trimmed
                .to_ascii_lowercase()
                .starts_with(prefix)
                .then(|| (prefix.len(), role))
        });
        let Some((prefix_len, role)) = directive else {
            continue;
        };
        let text = trimmed[prefix_len..]
            .split("{#")
            .next()
            .unwrap_or_default()
            .trim();
        if !text.is_empty() {
            directives.push((line, role, text.to_owned(), false));
        }
    }

    let mut captions = Vec::new();
    for (image_line, alt) in &images {
        captions.push(PaperCaption {
            role: "figure".to_owned(),
            text: alt.clone(),
            placement: UNKNOWN_PLACEMENT.to_owned(),
        });
        let adjacent = directives
            .iter()
            .enumerate()
            .filter(|(_, (line, role, _, _))| {
                *role == "figure" && blank_lines_only(&lines, *line, *image_line)
            })
            .min_by_key(|(_, (line, _, _, _))| line.abs_diff(*image_line));
        if let Some((index, (caption_line, _, text, _))) = adjacent {
            let placement = if caption_line < image_line {
                "top"
            } else if caption_line > image_line {
                "bottom"
            } else {
                UNKNOWN_PLACEMENT
            };
            captions.push(PaperCaption {
                role: "figure".to_owned(),
                text: text.clone(),
                placement: placement.to_owned(),
            });
            directives[index].3 = true;
        }
    }

    for (caption_line, role, text, consumed) in &directives {
        if *consumed {
            continue;
        }
        let object_line = match *role {
            "figure" => images
                .iter()
                .map(|(line, _)| *line)
                .filter(|line| blank_lines_only(&lines, *caption_line, *line))
                .min_by_key(|line| line.abs_diff(*caption_line)),
            "table" => lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.contains('|'))
                .map(|(line, _)| line)
                .filter(|line| blank_lines_only(&lines, *caption_line, *line))
                .min_by_key(|line| line.abs_diff(*caption_line)),
            _ => None,
        };
        let placement = object_line.map_or(UNKNOWN_PLACEMENT, |object_line| {
            if *caption_line < object_line {
                "top"
            } else if *caption_line > object_line {
                "bottom"
            } else {
                UNKNOWN_PLACEMENT
            }
        });
        captions.push(PaperCaption {
            role: (*role).to_owned(),
            text: text.clone(),
            placement: placement.to_owned(),
        });
    }
    captions
}

fn blank_lines_only(lines: &[&str], left: usize, right: usize) -> bool {
    let (start, end) = if left <= right {
        (left, right)
    } else {
        (right, left)
    };
    end <= start + 1
        || lines[start + 1..end]
            .iter()
            .all(|line| line.trim().is_empty())
}

fn material_from_document(
    path: &Path,
    document: &Document,
    map: &PaperMap,
    venue: &VenueProfile,
    variant: VenueVariant,
) -> anyhow::Result<PaperLintMaterial> {
    let mut material = PaperLintMaterial::default();
    if let Some(title) = &document.metadata.title {
        material.fields.insert("title".to_owned(), title.clone());
    }
    if let Some(authors) = &document.metadata.author {
        material
            .fields
            .insert("authors".to_owned(), authors.clone());
    }
    let mut paragraphs = Vec::new();
    for section in &document.sections {
        collect_paragraphs(&section.paragraphs, &mut paragraphs, &mut material.captions);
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
    }
    if venue
        .blind_review
        .as_ref()
        .is_some_and(|rule| rule.required_on.contains(&variant))
    {
        material.blind_review_issue =
            crate::commands::paper_anonymize::lint_blind_review_file(path, map)?;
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
    text.split([',', ';', '·', '|'])
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect()
}

fn collect_paragraphs<'a>(
    paragraphs: &'a [Paragraph],
    output: &mut Vec<&'a Paragraph>,
    captions: &mut Vec<PaperCaption>,
) {
    for paragraph in paragraphs {
        output.push(paragraph);
        for control in &paragraph.controls {
            match control {
                Control::Table(table) => {
                    if let Some(caption) = &table.caption {
                        push_caption(captions, "table", caption);
                        collect_paragraphs(&caption.paragraphs, output, captions);
                    }
                    for cell in &table.cells {
                        collect_paragraphs(&cell.paragraphs, output, captions);
                    }
                }
                Control::Picture(picture) => {
                    if let Some(caption) = &picture.caption {
                        push_caption(captions, "figure", caption);
                        collect_paragraphs(&caption.paragraphs, output, captions);
                    }
                }
                Control::Generic(generic) => {
                    if let Some(caption) = &generic.caption {
                        push_caption(captions, "figure", caption);
                        collect_paragraphs(&caption.paragraphs, output, captions);
                    }
                    for list in &generic.paragraph_lists {
                        collect_paragraphs(&list.paragraphs, output, captions);
                    }
                }
                _ => {}
            }
        }
    }
}

fn push_caption(captions: &mut Vec<PaperCaption>, role: &str, caption: &Caption) {
    let text = caption
        .paragraphs
        .iter()
        .map(Paragraph::own_text)
        .collect::<Vec<_>>()
        .join(" ");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_classification_ignores_doi_urls_and_keeps_styles_exclusive() {
        let korean_doi = reference_from_text(
            "한국어 논문 https://doi.org/10.1234/ABC".to_owned(),
            false,
            false,
        );
        assert_eq!(korean_doi.language.as_deref(), Some("ko"));
        assert!(!korean_doi.english_fields);

        let numeric_year = reference_from_text("[1] Lee (2020), Journal".to_owned(), false, false);
        assert!(numeric_year.numeric);
        assert!(!numeric_year.author_year);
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
    fn markdown_captions_read_alt_text_and_source_order() {
        let captions = markdown_captions(
            "Table: Top caption {#tbl:top}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n| A | B |\n| --- | --- |\n| 3 | 4 |\nTable: Bottom caption\n\nFigure: Before image\n\n![alt text](figure.png){#fig:before}\n\n![Korean 그림 설명](other.png)\n",
        );
        assert!(captions.iter().any(|caption| {
            caption.role == "table" && caption.text == "Top caption" && caption.placement == "top"
        }));
        assert!(captions.iter().any(|caption| {
            caption.role == "table"
                && caption.text == "Bottom caption"
                && caption.placement == "bottom"
        }));
        assert!(captions.iter().any(|caption| {
            caption.role == "figure" && caption.text == "Before image" && caption.placement == "top"
        }));
        assert!(captions.iter().any(|caption| {
            caption.role == "figure"
                && caption.text == "Korean 그림 설명"
                && caption.placement == "unknown"
        }));
    }

    #[test]
    fn page_estimate_includes_manuscript_front_matter_fields() {
        let front: serde_yaml::Value = serde_yaml::from_str(
            "title: Paper\nabstract: Korean abstract\nabstract_en: English abstract\nkeywords: [one, two]\nbio: {author: Biography}\n",
        )
        .unwrap();
        let layout = markdown_layout_input(Some(&front), "Body text");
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
