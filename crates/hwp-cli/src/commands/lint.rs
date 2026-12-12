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
use hwp_cli::terminal_output::{Marker, OutputPolicy};
use hwp_convert::lint::{
    Finding, LintProfile, PaperCaption, PaperLintMaterial, PaperReference, Severity, VenueProfile,
    VenueVariant, lint_markdown, lint_paper_material,
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use serde_json::{Value, json};

/// stdin read cap, mirroring the MCP `MAX_READ_BYTES` convention.
const MAX_STDIN_BYTES: u64 = 16 * 1024 * 1024;

/// D-02 note carried in conventional Markdown-lint findings when the input
/// reached the engine through conversion from a binary .hwp/.hwpx. A fixed
/// string, never content (T-02.3-04); it names the conversion path and the
/// merged-cell HTML-block blind spot so a conversion artifact is never
/// mistaken for a source-document defect.
const VIA_CONVERSION_NOTE: &str =
    "markdown 변환 경유 입력입니다 — 병합 셀 표(HTML 블록) 안의 내용은 검사하지 않습니다";

/// The lint input: markdown text plus whether it arrived via binary→markdown
/// conversion (drives the D-02 `context` note in the JSON report).
struct LintInput {
    markdown: String,
    via_conversion: bool,
}

pub(crate) struct LintRunOptions<'a> {
    pub profile: LintProfile,
    pub json: bool,
    pub strict: bool,
    pub venue_path: &'a Path,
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
/// same engine — one engine, two feeders (D-01). Read-only throughout: no
/// writer is ever invoked on the input.
fn read_lint_input(path: &Path) -> anyhow::Result<LintInput> {
    if path.as_os_str() == "-" {
        return Ok(LintInput {
            markdown: read_bounded(std::io::stdin(), MAX_STDIN_BYTES)?,
            via_conversion: false,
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
        });
    }
    Ok(LintInput {
        markdown: std::fs::read_to_string(path)?,
        via_conversion: false,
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

pub fn run(
    file: &Path,
    profile: LintProfile,
    json: bool,
    strict: bool,
    output: &OutputPolicy,
) -> anyhow::Result<()> {
    run_internal(
        file,
        profile,
        json,
        strict,
        None,
        VenueVariant::Review,
        output,
    )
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
    let extension = file
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let source = if file.as_os_str() == "-" || extension.as_deref() == Some("md") {
        if map_path.is_some() {
            anyhow::bail!(
                "--map은 paper build로 만든 .hwp/.hwpx 입력에만 씁니다. Markdown 원고를 검사할 때는 --map을 빼세요"
            );
        }
        VenueSource::Markdown
    } else if matches!(extension.as_deref(), Some("hwp" | "hwpx")) {
        let Some(map_path) = map_path else {
            anyhow::bail!(
                "빌드한 .hwp/.hwpx 문서에 --venue를 쓰려면 paper build에 쓴 논문 맵을 --map으로 지정하세요"
            );
        };
        VenueSource::Built(map_path)
    } else {
        anyhow::bail!(
            "--venue는 Markdown 원고나 paper build로 만든 .hwp/.hwpx 문서만 지원합니다. .md, `-`, .hwp 또는 .hwpx 파일을 지정하세요"
        );
    };
    run_internal(
        file,
        profile,
        json,
        strict,
        Some((venue_path, source)),
        variant,
        output,
    )
}

/// Where venue facts come from: the Markdown manuscript, or a built document read
/// with the paper map it was built from.
#[derive(Clone, Copy)]
enum VenueSource<'a> {
    Markdown,
    Built(&'a Path),
}

fn run_internal(
    file: &Path,
    profile: LintProfile,
    json: bool,
    strict: bool,
    venue: Option<(&Path, VenueSource<'_>)>,
    variant: VenueVariant,
    output: &OutputPolicy,
) -> anyhow::Result<()> {
    let venue_path = venue.map(|(path, _)| path);
    let input = read_lint_input(file)?;
    let mut findings = lint_markdown(&input.markdown, profile);
    if let Some((venue_path, source)) = venue {
        let venue = read_venue_profile(venue_path)?;
        let material = match source {
            VenueSource::Markdown => {
                material_from_markdown(&input.markdown, &venue, variant, file)?
            }
            VenueSource::Built(map_path) => {
                crate::commands::lint_built::material_from_built(file, map_path, &venue, variant)?
            }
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
                    Lang::En if venue_path.is_some() => finding.english_message_with_context(),
                    Lang::En => finding.english_message().to_owned(),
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

fn material_from_markdown(
    markdown: &str,
    venue: &VenueProfile,
    variant: VenueVariant,
    source_path: &Path,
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
            material.keywords_en = keywords_en.clone();
            material
                .fields
                .insert("keywords_en".to_owned(), keywords_en.join(", "));
        }
    }

    material.references = markdown_reference_entries(body);
    if !material.references.is_empty() {
        material
            .fields
            .insert("references".to_owned(), "present".to_owned());
    }
    material.captions = markdown_captions(body, venue.caption_language.as_deref());
    let review_text = markdown_blind_review_text(front.as_ref(), variant);
    if venue.blind_review.as_ref().is_some_and(|rule| {
        variant == VenueVariant::Review && rule.required_on.contains(&VenueVariant::Review)
    }) {
        let names = crate::commands::paper_front_matter::author_identifiers_if_present(markdown)?;
        material.blind_review_issue =
            crate::commands::paper_anonymize::lint_blind_review_markdown(&review_text, &names);
        if !material.blind_review_issue {
            let base_dir = if source_path.as_os_str() == "-" {
                None
            } else {
                source_path.parent()
            };
            let body_document = markdown_body_document(body, base_dir)?;
            material.blind_review_issue =
                crate::commands::paper_anonymize::lint_blind_review_document(
                    &body_document,
                    &names,
                );
        }
    }
    Ok(material)
}

fn markdown_body_document(
    body: &str,
    base_dir: Option<&Path>,
) -> anyhow::Result<hwp_model::Document> {
    let caption_labels = std::collections::HashMap::new();
    let caption_placements = std::collections::HashMap::new();
    let markup = hwp_convert::from_markdown::PaperMarkupOptions {
        caption_labels: &caption_labels,
        caption_placements: &caption_placements,
        caption_en_layout: hwp_convert::from_markdown::CaptionEnglishLayout::NextLine,
        number_by_section: false,
        section_numbering: None,
        source_line_offset: 0,
    };
    let options = hwp_convert::MarkdownImportOptions {
        base_dir,
        ..Default::default()
    };
    let (document, _, _) =
        hwp_convert::from_markdown::from_paper_manuscript_blocks_report_without_math(
            body, &options, &markup,
        )
        .map_err(anyhow::Error::msg)?;
    Ok(document)
}

fn markdown_blind_review_text(front: Option<&serde_yaml::Value>, variant: VenueVariant) -> String {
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

/// Reference entries under a `References`/`참고문헌` heading, one per paragraph,
/// including each paragraph of a top-level list item (as `paper build` emits them). Soft-wrapped lines join into one entry; setext and ATX
/// headings parse alike. Ordered-list items count as numbered entries.
fn markdown_reference_entries(body: &str) -> Vec<PaperReference> {
    let body = strip_non_emitted_paper_content(body);
    let options = reference_markdown_options();

    let mut entries = Vec::new();
    let mut reference_level = None;
    let mut current_heading: Option<(u8, String)> = None;
    let mut current_entry: Option<(String, bool)> = None;
    let mut ordered_lists: Vec<bool> = Vec::new();
    let mut paragraph_depth = 0usize;
    let mut list_item_depth = 0usize;
    let mut code_block_depth = 0usize;
    let mut footnote_depth = 0usize;
    let mut image_depth = 0usize;
    let mut finish = |entry: Option<(String, bool)>| {
        if let Some((text, numbered)) = entry {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                entries.push(PaperReference::new(text, numbered));
            }
        }
    };

    for (event, _) in Parser::new_ext(&body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                finish(current_entry.take());
                let level = heading_level_number(level);
                if reference_level.is_some_and(|reference| level <= reference) {
                    reference_level = None;
                }
                current_heading = Some((level, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((level, title)) = current_heading.take() {
                    let title = strip_trailing_section_label(&title);
                    if title.eq_ignore_ascii_case("references") || title == "참고문헌" {
                        reference_level = Some(level);
                    }
                }
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, title)) = current_heading.as_mut() {
                    title.push_str(&text);
                } else if reference_level.is_some()
                    && code_block_depth == 0
                    && footnote_depth == 0
                    && image_depth == 0
                    && let Some((entry, _)) = current_entry.as_mut()
                {
                    entry.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, title)) = current_heading.as_mut() {
                    title.push(' ');
                } else if let Some((entry, _)) = current_entry.as_mut() {
                    entry.push(' ');
                }
            }
            Event::Start(Tag::Paragraph) => {
                paragraph_depth += 1;
                if reference_level.is_some() && list_item_depth == 0 && paragraph_depth == 1 {
                    current_entry = Some((String::new(), false));
                } else if list_item_depth == 1
                    && paragraph_depth == 1
                    && let Some((entry, numbered)) = current_entry.as_ref()
                    && !entry.trim().is_empty()
                {
                    // `paper build` emits each paragraph of a list item as its own
                    // paragraph, so each one is an entry here too.
                    let numbered = *numbered;
                    finish(current_entry.take());
                    current_entry = Some((String::new(), numbered));
                } else if let Some((entry, _)) = current_entry.as_mut() {
                    entry.push(' ');
                }
            }
            Event::End(TagEnd::Paragraph) => {
                paragraph_depth = paragraph_depth.saturating_sub(1);
                if list_item_depth == 0 && paragraph_depth == 0 {
                    finish(current_entry.take());
                }
            }
            Event::Start(Tag::List(start)) => ordered_lists.push(start.is_some()),
            Event::End(TagEnd::List(_)) => {
                ordered_lists.pop();
            }
            Event::Start(Tag::Item) => {
                list_item_depth += 1;
                if reference_level.is_some() && list_item_depth == 1 {
                    let ordered = ordered_lists.last().copied().unwrap_or(false);
                    current_entry = Some((String::new(), ordered));
                } else if let Some((entry, _)) = current_entry.as_mut() {
                    entry.push(' ');
                }
            }
            Event::End(TagEnd::Item) => {
                list_item_depth = list_item_depth.saturating_sub(1);
                if list_item_depth == 0 {
                    finish(current_entry.take());
                }
            }
            Event::Start(Tag::CodeBlock(_)) => code_block_depth += 1,
            Event::End(TagEnd::CodeBlock) => {
                code_block_depth = code_block_depth.saturating_sub(1);
            }
            Event::Start(Tag::FootnoteDefinition(_)) => footnote_depth += 1,
            Event::End(TagEnd::FootnoteDefinition) => {
                footnote_depth = footnote_depth.saturating_sub(1);
            }
            Event::Start(Tag::Image { .. }) => image_depth += 1,
            Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
            _ => {}
        }
    }
    finish(current_entry.take());
    entries
}

fn strip_non_emitted_paper_content(markdown: &str) -> String {
    let mut removals = Parser::new_ext(markdown, reference_markdown_options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::Image { .. }) => {
                markdown_figure_label_attribute_range(markdown, &range)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    removals.extend(markdown_native_table_caption_ranges(markdown));
    if removals.is_empty() {
        return markdown.to_owned();
    }

    removals.sort_by_key(|range| range.start);
    let mut output = String::with_capacity(markdown.len());
    let mut cursor = 0usize;
    for range in removals {
        if range.start < cursor {
            cursor = cursor.max(range.end);
            continue;
        }
        output.push_str(&markdown[cursor..range.start]);
        cursor = range.end;
    }
    output.push_str(&markdown[cursor..]);
    output
}

fn reference_markdown_options() -> Options {
    // Keep aligned with from_markdown::markdown_options(false).
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    options
}

fn markdown_figure_label_attribute_range(
    markdown: &str,
    image_range: &std::ops::Range<usize>,
) -> Option<std::ops::Range<usize>> {
    let rest = markdown.get(image_range.end..)?;
    let line_end = rest
        .find('\n')
        .map_or(markdown.len(), |offset| image_range.end + offset);
    let suffix = markdown.get(image_range.end..line_end)?;
    let leading_whitespace = suffix.len() - suffix.trim_start().len();
    let attribute_source = &suffix[leading_whitespace..];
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
    let attribute = &attribute_source[..attribute_end];
    let content = attribute.strip_prefix("{#fig:")?.strip_suffix('}')?;
    let id = content.split_whitespace().next()?;
    if id.is_empty()
        || !id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':')
        })
    {
        return None;
    }

    let start = image_range.end + leading_whitespace;
    Some(start..start + attribute_end)
}

fn strip_trailing_section_label(heading: &str) -> &str {
    let heading = heading.trim_end();
    if !heading.ends_with('}') {
        return heading;
    }
    let Some(start) = heading.rfind("{#") else {
        return heading;
    };
    let label = &heading[start + 2..heading.len() - 1];
    let Some(identifier) = label
        .strip_prefix("sec:")
        .and_then(|label| label.split_whitespace().next())
    else {
        return heading;
    };
    if identifier.is_empty()
        || !identifier.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '-' | '.' | ':')
        })
    {
        return heading;
    }
    heading[..start].trim_end()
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

fn markdown_captions(body: &str, caption_language: Option<&str>) -> Vec<PaperCaption> {
    let mut images = Vec::new();
    let mut current_image: Option<(std::ops::Range<usize>, String)> = None;
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_FOOTNOTES);
    let mut footnote_depth = 0usize;
    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) => {
                footnote_depth += 1;
                current_image = None;
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                footnote_depth = footnote_depth.saturating_sub(1);
                current_image = None;
            }
            Event::Start(Tag::Image { .. }) if footnote_depth == 0 => {
                current_image = Some((range, String::new()));
            }
            Event::Start(Tag::Image { .. }) => current_image = None,
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, alt)) = current_image.as_mut() {
                    alt.push_str(&text);
                }
            }
            Event::End(TagEnd::Image) => {
                if let Some((image_range, alt)) = current_image.take()
                    && let Some(english) = image_caption_english(body, &image_range)
                {
                    images.push((alt.trim().to_owned(), english));
                }
            }
            _ => {}
        }
    }

    let mut captions = Vec::new();
    for range in markdown_native_table_caption_ranges(body) {
        let Some(line) = body.get(range) else {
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
            text: caption_language_text(text, english, caption_language),
            kind: Some("table"),
            placement: None,
        });
    }

    for (alt, english) in images {
        captions.push(PaperCaption {
            text: caption_language_text(&alt, english.as_deref(), caption_language),
            kind: Some("figure"),
            placement: None,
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

fn markdown_native_table_caption_ranges(markdown: &str) -> Vec<std::ops::Range<usize>> {
    let lines: Vec<_> = markdown.lines().collect();
    let mut table_ranges = Vec::new();
    let mut footnote_depth = 0usize;
    for (event, range) in Parser::new_ext(markdown, reference_markdown_options()).into_offset_iter()
    {
        match event {
            Event::Start(Tag::FootnoteDefinition(_)) => footnote_depth += 1,
            Event::End(TagEnd::FootnoteDefinition) => {
                footnote_depth = footnote_depth.saturating_sub(1);
            }
            Event::Start(Tag::Table(_)) if footnote_depth == 0 => table_ranges.push(range),
            _ => {}
        }
    }

    let mut caption_ranges = Vec::new();
    for table_range in table_ranges {
        if lines.is_empty() {
            continue;
        }
        let last_table_line = markdown_line_index(
            markdown,
            table_range.end.saturating_sub(1).max(table_range.start),
        );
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
        let Some(line_number) = caption_line else {
            continue;
        };
        let Some(line) = lines.get(line_number) else {
            continue;
        };
        let Some(rest) = line.trim().strip_prefix("Table:") else {
            continue;
        };
        if trailing_caption_label(rest, "tbl").is_none() {
            continue;
        }
        if let Some(range) = markdown_source_line_range(markdown, line_number) {
            caption_ranges.push(range);
        }
    }
    caption_ranges
}

fn markdown_source_line_range(
    markdown: &str,
    line_number: usize,
) -> Option<std::ops::Range<usize>> {
    let start = if line_number == 0 {
        0
    } else {
        markdown
            .match_indices('\n')
            .nth(line_number - 1)
            .map(|(offset, _)| offset + 1)?
    };
    let end = markdown[start..]
        .find('\n')
        .map_or(markdown.len(), |offset| start + offset);
    Some(start..end)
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

#[cfg(test)]
mod tests {
    use super::*;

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

    fn venue_profile(extra: &str) -> VenueProfile {
        serde_json::from_str(&format!(
            r#"{{"contract":"venue-profile-v1","id":"fixture","source":{{"url":"https://example.org/rules","read_date":"2026-12-11"}}{extra}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn markdown_front_matter_references_are_ignored() {
        let venue = venue_profile("");
        let markdown =
            "---\nreferences: [{title: Unsupported front matter entry}]\n---\n\nBody text.\n";
        let result = material_from_markdown(markdown, &venue, VenueVariant::Review, Path::new("-"));
        assert!(
            result.is_ok(),
            "front matter references are not parsed: {result:?}"
        );
        let material = result.unwrap();
        assert!(!material.fields.contains_key("references"));
    }

    #[test]
    fn reference_entries_join_soft_wraps_under_setext_headings() {
        let entries = markdown_reference_entries(
            "References\n==========\n\n[1] A. Kim, Data study,\n2025. 10.1234/abc\n\n1. Lee, Second\n   wrapped. 10.1/x\n\n- Park, Third, 2020.\n",
        );
        assert_eq!(
            entries,
            [
                PaperReference::new("[1] A. Kim, Data study, 2025. 10.1234/abc", false),
                PaperReference::new("Lee, Second wrapped. 10.1/x", true),
                PaperReference::new("Park, Third, 2020.", false),
            ]
        );
    }

    #[test]
    fn required_references_need_non_code_body_content_under_the_heading() {
        assert!(
            !markdown_reference_entries(
                "# References\n\n- [1] Lee (2020), Journal title\n  continuation text\n"
            )
            .is_empty()
        );
        assert!(
            !markdown_reference_entries("# References\n\n## Domestic\n\n홍길동 (2020), 학술지\n")
                .is_empty()
        );
        for markdown in [
            "# Cross-references\n\n[1] Not a reference section.\n",
            "# References\n\n```text\n[1] Code only\n```\n",
        ] {
            assert!(
                markdown_reference_entries(markdown).is_empty(),
                "unexpected reference block in {markdown:?}"
            );
        }
    }

    #[test]
    fn markdown_caption_language_uses_labeled_english_text() {
        let source = "Table: ignored above-table caption {#tbl:ignored}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\nTable: 결과 {#tbl:results caption_en=\"Results\"}\n\n![그림 설명](figure.png) {#fig:diagram caption_en=\"Diagram\"}\n\nFigure: ignored directive\n\n![unlabeled](other.png)\n";
        let captions = markdown_captions(source, Some("english"));
        assert_eq!(captions.len(), 2, "only captions that paper build emits");
        assert!(captions.iter().any(|caption| caption.text == "Results"));
        assert!(captions.iter().any(|caption| caption.text == "Diagram"));

        let korean_captions = markdown_captions(source, Some("korean"));
        assert!(korean_captions.iter().any(|caption| caption.text == "결과"));
        assert!(
            korean_captions
                .iter()
                .any(|caption| caption.text == "그림 설명")
        );
    }

    #[test]
    fn markdown_blind_review_text_follows_variant_emitted_front_matter() {
        let front: serde_yaml::Value = serde_yaml::from_str(
            "title: Paper\ntitle_en: English title\nabstract: Korean abstract\nabstract_en: English abstract\nacknowledgement: Acknowledgements\nkeywords: [one]\nkeywords_en: [two]\nauthors:\n  - name: Ada Lee\n    name_en: Ada\n    affiliation: Lab\n    affiliation_en: English Lab\n    email: ada@example.org\n    orcid: 0000-0002-1825-0097\n    corresponding: true\nbio: {Ada Lee: Biography}\n",
        )
        .unwrap();

        let review = markdown_blind_review_text(Some(&front), VenueVariant::Review);
        assert!(review.contains("Paper"));
        assert!(review.contains("English abstract"));
        assert!(!review.contains("Ada Lee"), "{review}");
        assert!(!review.contains("Acknowledgements"), "{review}");
        assert!(!review.contains("Biography"), "{review}");

        let final_text = markdown_blind_review_text(Some(&front), VenueVariant::Final);
        for emitted in [
            "Ada Lee",
            "English Lab",
            "ada@example.org",
            "ORCID: 0000-0002-1825-0097",
            "Acknowledgements",
            "Biography",
        ] {
            assert!(final_text.contains(emitted), "{final_text}");
        }
    }

    #[test]
    fn markdown_orcid_requirement_matches_build_when_one_author_has_orcid() {
        let venue = venue_profile(r#", "required_blocks":{"all":["orcid"]}"#);
        let markdown = "---\nauthors:\n  - name: Ada Lee\n    orcid: 0000-0002-1825-0097\n  - name: Grace Hopper\n---\n\nBody text.\n";
        let material =
            material_from_markdown(markdown, &venue, VenueVariant::Final, Path::new("-")).unwrap();
        assert!(material.fields.contains_key("orcid"));
        assert!(lint_paper_material(&venue, &material, VenueVariant::Final).is_empty());
    }

    #[test]
    fn mcp_lint_path_json_reads_hml_content_in_a_hwp_path() {
        let hml = r#"<?xml version="1.0" encoding="UTF-8" standalone="no"?>
<HWPML Version="2.8" SubVersion="8.0.0.0" Style2="embed">
<HEAD SecCnt="1"><DOCSUMMARY><TITLE>Fixture</TITLE></DOCSUMMARY><MAPPINGTABLE><BINDATALIST Count="0"/></MAPPINGTABLE></HEAD>
<BODY><SECTION Id="0"><P ParaShape="0" Style="0"><TEXT CharShape="0"><SECDEF/><CHAR>시행: 2020.7.8</CHAR></TEXT></P></SECTION></BODY>
<TAIL/>
</HWPML>"#;
        let path =
            std::env::temp_dir().join(format!("ahwp-lint-mcp-hml-{}.hwp", std::process::id()));
        std::fs::write(&path, hml).unwrap();

        let report = lint_path_json(&path, LintProfile::Gongmun);
        assert!(report.get("error").is_none(), "{report}");
        let finding = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|finding| finding["rule_id"] == "notation-date")
            .expect("converted HML text reaches the Markdown lint engine");
        assert_eq!(finding["context"], VIA_CONVERSION_NOTE);
        let _ = std::fs::remove_file(path);
    }
}
