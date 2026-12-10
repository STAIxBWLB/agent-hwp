//! Build a manuscript inside an exact journal template.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use anyhow::Context as _;
use hwp_cli::i18n::{Lang, ReportLabel};
use hwp_cli::paper_map::{
    CaptionEnglishLayout as MapCaptionEnglishLayout, PaperCaptionPlacementRole, PaperMap, PaperRole,
};
use hwp_cli::terminal_output::OutputPolicy;
use hwp_convert::bib::{
    BibliographyFormat, BibliographyOptions, FormattedReference, parse_bibliography,
    references_markdown, render_references, resolve_citations_with_math,
};
use hwp_convert::paper::{
    PaperFrontMatter, append_correspondence_note, parse_manuscript, replace_imported_body,
};
use hwp_model::{
    CharShapeId, Control, DocHeader, HwpChar, HwpUnit, ParaShapeId, Paragraph, RawEntry, StyleId,
    TabDef, TabItem,
};
use serde::Serialize;

use crate::commands::{cat, convert, output, validate};
use hwp_cli::cli::PaperVariant;

pub(crate) struct Request<'a> {
    pub template: &'a Path,
    pub map: &'a Path,
    pub manuscript: &'a Path,
    pub output: &'a Path,
    pub variant: PaperVariant,
    pub math_mode: Option<hwp_convert::MathMode>,
    pub bibliography: Option<&'a Path>,
    pub bibliography_options: BibliographyOptions,
    pub report: bool,
}

#[derive(Debug)]
struct FullWidthImage;

impl std::fmt::Display for FullWidthImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("그림의 {width=full} 속성은 아직 지원하지 않습니다 (see STAIxBWLB/agent-hwp#789). 속성을 빼고 다시 실행하세요")
    }
}

impl std::error::Error for FullWidthImage {}

#[derive(Serialize)]
struct Report {
    contract: &'static str,
    variant: PaperVariant,
    roles_used: BTreeMap<PaperRole, usize>,
    roles_missing: Vec<PaperRole>,
    omitted_blocks: Vec<&'static str>,
    math_conversions: Vec<MathConversionReport>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    unused_bibliography_keys: Vec<String>,
    page_count: usize,
}

#[derive(Serialize)]
struct MathConversionReport {
    source_latex: String,
    hwp_script: String,
    source_line: usize,
    inline: bool,
}

pub(crate) fn run(request: Request<'_>, policy: &OutputPolicy) -> anyhow::Result<()> {
    let mut input_paths = vec![request.template, request.map, request.manuscript];
    if let Some(bibliography) = request.bibliography {
        input_paths.push(bibliography);
    }
    output::reject_output_aliases(request.output, &input_paths)?;
    let map_bytes = fs::read(request.map).with_context(|| {
        format!(
            "맵을 읽을 수 없습니다: {}. 경로와 읽기 권한을 확인하세요",
            request.map.display()
        )
    })?;
    let map: PaperMap = serde_json::from_slice(&map_bytes).with_context(|| {
        format!(
            "paper-map-v1 맵을 읽을 수 없습니다: {}. ahwp paper inspect로 다시 만드세요",
            request.map.display()
        )
    })?;
    let text = fs::read_to_string(request.manuscript).with_context(|| {
        format!(
            "원고를 읽을 수 없습니다: {}. 경로와 UTF-8 인코딩을 확인하세요",
            request.manuscript.display()
        )
    })?;
    let (front, markdown) = parse_manuscript(&text).map_err(|error| {
        anyhow::anyhow!(
            "원고의 YAML 머리말이 올바르지 않습니다: {error}. title과 허용된 키를 확인하세요"
        )
    })?;
    let source_line_offset = text[..text.len() - markdown.len()]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    let bibliography_entries = request
        .bibliography
        .map(|path| {
            let input = fs::read_to_string(path).with_context(|| {
                format!(
                    "참고문헌을 읽을 수 없습니다: {}. BibTeX 또는 UTF-8 CSL-JSON 파일 경로를 확인하세요",
                    path.display()
                )
            })?;
            let format = bibliography_format(path)?;
            parse_bibliography(&input, format).map_err(anyhow::Error::from)
        })
        .transpose()?;
    let (markdown_with_citations, generated_references, unused_bibliography_keys) = if let Some(
        entries,
    ) =
        &bibliography_entries
    {
        let resolved = resolve_citations_with_math(
            markdown,
            entries,
            &request.bibliography_options,
            source_line_offset,
            request.math_mode.is_some(),
        )?;
        let references =
            render_references(entries, &resolved.used_keys, &request.bibliography_options)?;
        if !references.is_empty() {
            anyhow::ensure!(
                map.roles.contains_key(&PaperRole::ReferenceHeading)
                    && map.roles.contains_key(&PaperRole::Reference),
                "--bib로 인용을 넣으려면 paper map에 reference_heading과 reference 역할이 필요합니다. 양식에서 참고문헌 제목과 항목 스타일을 확인한 뒤 ahwp paper inspect를 다시 실행하세요"
            );
        }
        (resolved.markdown, references, resolved.unused_keys)
    } else {
        (markdown.to_owned(), Vec::new(), Vec::new())
    };
    let generated_reference_paragraphs = if generated_references.is_empty() {
        0
    } else {
        generated_references.len() + 1
    };
    let mut omitted_blocks = Vec::new();
    let front_blocks = front_values(&front, request.variant, &mut omitted_blocks);
    validate_role_styles(
        &map,
        request.map,
        &front_blocks,
        generated_reference_paragraphs > 0,
    )?;
    if hwp_convert::paper::requests_full_width_image(markdown) {
        return Err(FullWidthImage.into());
    }
    let body_range = map.sample_body.as_ref().context(
        "맵에 교체할 예시 본문 범위가 없습니다. 양식의 본문 역할과 연속 범위를 확인하고 ahwp paper inspect를 다시 실행하세요",
    )?;

    let report = output::read_private_input_snapshot(request.template, |snapshot, digest| {
        map.verify_template(&fs::read(snapshot)?)?;
        let template = cat::load_document(snapshot)?;
        let literal_dollar_marker = if generated_references.is_empty() {
            None
        } else {
            Some(select_reference_dollar_marker(
                &markdown_with_citations,
                &generated_references,
            )?)
        };
        let markdown_for_import = if let Some(marker) = literal_dollar_marker {
            append_generated_references(
                &markdown_with_citations,
                &generated_references,
                reference_heading_text(&template, &map),
                marker,
            )
        } else {
            markdown_with_citations.clone()
        };
        let mut numbering = HeadingNumbers::from_template(&template, &map);
        let mut caption_labels = HashMap::from([
            ("figure".to_owned(), "<Fig. {n}>".to_owned()),
            ("table".to_owned(), "<Table {n}>".to_owned()),
            ("equation".to_owned(), "({n})".to_owned()),
            ("section".to_owned(), "{n}".to_owned()),
        ]);
        for (role, label) in &map.caption_label {
            caption_labels.insert(role.as_str().to_owned(), label.clone());
        }
        let caption_placements = map
            .caption_placement
            .iter()
            .map(|(role, side)| {
                let name = match role {
                    PaperCaptionPlacementRole::Figure => "figure",
                    PaperCaptionPlacementRole::Table => "table",
                };
                (name.to_owned(), side.model())
            })
            .collect::<HashMap<_, _>>();
        let mut import_options = hwp_convert::MarkdownImportOptions {
            base_dir: request.manuscript.parent(),
            ..Default::default()
        };
        let markup = hwp_convert::from_markdown::PaperMarkupOptions {
            caption_labels: &caption_labels,
            caption_placements: &caption_placements,
            caption_en_layout: match map.caption_en_layout {
                MapCaptionEnglishLayout::SameLineBrackets => {
                    hwp_convert::from_markdown::CaptionEnglishLayout::SameLineBrackets
                }
                MapCaptionEnglishLayout::NextLine => {
                    hwp_convert::from_markdown::CaptionEnglishLayout::NextLine
                }
            },
            number_by_section: map.number_by_section,
            section_numbering: Some(numbering.paper_patterns()),
            source_line_offset,
        };
        let imported = if let Some(math_mode) = request.math_mode {
            import_options.math_mode = math_mode;
            hwp_convert::from_markdown::from_paper_manuscript_blocks_report_with_math(
                &markdown_for_import,
                &import_options,
                &markup,
            )
        } else {
            hwp_convert::from_markdown::from_paper_manuscript_blocks_report_without_math(
                &markdown_for_import,
                &import_options,
                &markup,
            )
            .map(|(document, warnings, equation_numbers)| {
                (document, warnings, equation_numbers, Vec::new())
            })
        };
        let (mut fragment, warnings, equation_number_paragraphs, math_conversions) = imported
        .map_err(|error| {
            if hwp_convert::from_markdown::is_latex_math_conversion_error(&error) {
                anyhow::anyhow!(
                    "원고 수식 변환 실패: {error}. 지원하는 LaTeX 수식 부분 문법으로 고치거나 `--math hwp`를 지정하세요. 자세한 문법: docs/manual/authoring.md"
                )
            } else {
                anyhow::anyhow!(
                    "원고 본문을 읽을 수 없습니다: {error}. 원고의 마크다운과 그림 경로를 확인하세요"
                )
            }
        })?;
        for warning in warnings {
            policy.warning(ReportLabel::DocumentWrite, &warning);
        }

        let roles = body_roles(
            &fragment,
            &map,
            &equation_number_paragraphs,
            generated_reference_paragraphs,
        )?;
        if let Some(marker) = literal_dollar_marker {
            restore_reference_dollar_markers(&mut fragment, &roles, marker);
        }
        let actual = hwp_cli::paper_map::inspect(&template, digest.to_owned());
        let column_width = column_width_at(&actual, body_range.section, body_range.start);
        let imported_body = replace_imported_body(
            &template,
            body_range.section,
            body_range.start..body_range.end_exclusive,
            fragment,
        )
        .map_err(anyhow::Error::msg)?;
        let mut built = imported_body.document;
        let imported = imported_body.paragraph_count;
        let mut report = Report {
            contract: "paper-build-report-v1",
            variant: request.variant,
            roles_used: BTreeMap::new(),
            roles_missing: PaperRole::ALL
                .iter()
                .copied()
                .filter(|role| !map.roles.contains_key(role))
                .collect(),
            omitted_blocks,
            math_conversions: math_conversions
                .into_iter()
                .map(|conversion| MathConversionReport {
                    source_latex: conversion.source_latex,
                    hwp_script: conversion.hwp_script,
                    source_line: conversion.source_line,
                    inline: conversion.inline,
                })
                .collect(),
            unused_bibliography_keys: unused_bibliography_keys.clone(),
            page_count: 0,
        };
        let mut style = StyleApplier {
            map: &map,
            map_path: request.map,
            template_header: &template.header,
            header: &mut built.header,
            hyperlink: imported_body.hyperlink,
            equation_tab_position: column_width,
            used: &mut report.roles_used,
        };
        let section = &mut built.sections[body_range.section];
        for (paragraph, role) in section.paragraphs[body_range.start..body_range.start + imported]
            .iter_mut()
            .zip(roles)
        {
            style.apply(paragraph, role, true)?;
            if let Some(width) = column_width {
                size_pictures(paragraph, width);
            }
            numbering.apply(paragraph, role);
            style.nested(paragraph)?;
        }
        let mut seen = BTreeMap::new();
        let body = body_range.start..body_range.start + imported;
        let reference_styles = map
            .roles
            .iter()
            .filter(|(role, _)| {
                generated_reference_paragraphs > 0
                    && matches!(role, PaperRole::ReferenceHeading | PaperRole::Reference)
            })
            .map(|(_, proposal)| proposal.style.id)
            .collect::<BTreeSet<_>>();
        for (section_index, section) in built.sections.iter_mut().enumerate() {
            let paragraphs = std::mem::take(&mut section.paragraphs);
            for (index, mut paragraph) in paragraphs.into_iter().enumerate() {
                let is_generated_body =
                    section_index == body_range.section && body.contains(&index);
                if !is_generated_body && reference_styles.contains(&(paragraph.style.0 as usize)) {
                    continue;
                }
                if section_index != body_range.section || !body.contains(&index) {
                    let matched = map.roles.iter().find(|(role, proposal)| {
                        front_blocks.contains_key(role)
                            && proposal.style.id == paragraph.style.0 as usize
                    });
                    if let Some((&role, _)) = matched {
                        let value = &front_blocks[&role];
                        let occurrence = seen.entry(role).or_insert(0);
                        *occurrence += 1;
                        anyhow::ensure!(
                            paragraph.controls.is_empty() && paragraph.extras.is_empty(),
                            "양식의 역할 문단에 보존할 개체가 있습니다: {}. 개체가 없는 역할 문단을 사용해 맵을 다시 만드세요",
                            request.map.display()
                        );
                        if *occurrence > 1 || value.is_empty() {
                            continue;
                        }
                        set_text(&mut paragraph, value);
                        style.apply(&mut paragraph, role, false)?;
                        if role == PaperRole::Author && request.variant == PaperVariant::Final {
                            for author in front.authors.iter().filter(|author| author.corresponding)
                            {
                                let contact = match &author.email {
                                    Some(email) => format!("{}: {email}", author.name),
                                    None => author.name.clone(),
                                };
                                append_correspondence_note(&mut paragraph, &contact);
                            }
                            style.nested(&mut paragraph)?;
                        }
                    }
                }
                section.paragraphs.push(paragraph);
            }
            anyhow::ensure!(
                !section.paragraphs.is_empty(),
                "역할 문단을 바꾸면 빈 구역이 됩니다. 구역에 일반 문단을 남기고 양식 맵을 다시 만드세요"
            );
            for paragraph in &mut section.paragraphs {
                paragraph.header.chars_flags &= !0x80;
            }
            if let Some(last) = section.paragraphs.last_mut() {
                last.header.chars_flags |= 0x80;
            }
        }
        for (role, value) in &front_blocks {
            if !value.is_empty() && !seen.contains_key(role) {
                return Err(style.missing(*role));
            }
        }
        if request.variant == PaperVariant::Final
            && let Some(header) = &front.header
        {
            let values = [
                ("volume", &header.volume),
                ("number", &header.number),
                ("pages", &header.pages),
                ("doi", &header.doi),
            ];
            let slots = map
                .header_footer_slots
                .iter()
                .filter_map(|slot| {
                    values
                        .iter()
                        .find(|(key, _)| slot.name.eq_ignore_ascii_case(key))
                        .and_then(|(_, value)| value.as_ref())
                        .map(|value| (slot.name.clone(), value.clone()))
                })
                .collect();
            hwp_convert::field::replace_furniture_slots(&mut built, &slots).map_err(|error| {
                anyhow::anyhow!(
                    "머리말 값을 채울 수 없습니다: {error}. 양식의 자리표시자를 확인하세요"
                )
            })?;
        }
        built.metadata.title = Some(front.title);
        built.metadata.author = (request.variant == PaperVariant::Final)
            .then(|| {
                front
                    .authors
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|names| !names.is_empty());

        output::write_validated(
            request.output,
            None,
            |staged| {
                let write = if template.meta.source_format == "hwp5" {
                    convert::write_hwp_preserving_source(
                        snapshot, &template, &built, staged, true, true,
                    )?
                } else {
                    convert::write_hwp(&built, staged, true)?
                };
                for warning in &write.warnings {
                    policy.warning(ReportLabel::DocumentWrite, warning);
                }
                crate::commands::reject_preservation_loss("paper build", &write.preservation)?;
                Ok(())
            },
            |staged, ()| {
                let check = validate::validate_json(staged);
                anyhow::ensure!(
                    check["valid"] == true,
                    "작성한 원고가 구조 검증을 통과하지 못했습니다. 양식 및 맵을 다시 확인하세요"
                );
                report.page_count =
                    hwp_render::count_pages(&cat::load_document(staged)?, &Default::default());
                Ok(())
            },
        )?;
        Ok(report)
    })?;
    if !report.unused_bibliography_keys.is_empty() {
        let message = match policy.language() {
            Lang::En => format!(
                "Unused bibliography entries were not written: {}",
                report.unused_bibliography_keys.join(", ")
            ),
            Lang::Ko => format!(
                "인용하지 않은 참고문헌 항목은 쓰지 않았습니다: {}",
                report.unused_bibliography_keys.join(", ")
            ),
        };
        policy.warning(ReportLabel::DocumentWrite, &message);
    }
    if request.report {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let message = match policy.language() {
            Lang::En => "Built journal manuscript",
            Lang::Ko => "학술지 원고 작성 완료",
        };
        policy.confirmation(&format!("{message}: {}", request.output.display()))?;
    }
    Ok(())
}

fn validate_role_styles(
    map: &PaperMap,
    path: &Path,
    front_blocks: &BTreeMap<PaperRole, String>,
    validate_reference_roles: bool,
) -> anyhow::Result<()> {
    let matches_exemplar = |role: PaperRole| {
        front_blocks.contains_key(&role)
            || HEADINGS.contains(&role)
            || (validate_reference_roles
                && matches!(role, PaperRole::ReferenceHeading | PaperRole::Reference))
    };
    let mut seen = BTreeMap::new();
    for (&role, proposal) in &map.roles {
        if !validate_reference_roles
            && matches!(role, PaperRole::ReferenceHeading | PaperRole::Reference)
        {
            continue;
        }
        if let Some(previous) = seen.insert(proposal.style.id, role)
            && (matches_exemplar(previous) || matches_exemplar(role))
        {
            let previous = serde_json::to_value(previous)?;
            let role = serde_json::to_value(role)?;
            anyhow::bail!(
                "{} 역할과 {} 역할이 같은 스타일을 사용합니다: {}. 맵을 열어 각 역할에 다른 문단 스타일을 지정한 뒤 다시 실행하세요",
                previous.as_str().unwrap_or_default(),
                role.as_str().unwrap_or_default(),
                path.display()
            );
        }
    }
    Ok(())
}

fn body_roles(
    fragment: &hwp_model::Document,
    map: &PaperMap,
    equation_number_paragraphs: &[usize],
    generated_reference_paragraphs: usize,
) -> anyhow::Result<Vec<PaperRole>> {
    let mut after_heading = false;
    let mut roles = fragment
        .sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .enumerate()
        .map(|(paragraph_index, paragraph)| {
            let heading = match paragraph.style.0 {
                1 => Some(PaperRole::Heading1),
                2 => Some(PaperRole::Heading2),
                3 => Some(PaperRole::Heading3),
                4 => Some(PaperRole::Heading4),
                _ => None,
            };
            if let Some(heading) = heading {
                after_heading = true;
                return heading;
            }
            if equation_number_paragraphs.contains(&paragraph_index) {
                after_heading = false;
                return PaperRole::Equation;
            }
            let standalone_block_equation = paragraph.controls.len() == 1
                && paragraph.own_text().trim().is_empty()
                && matches!(
                    paragraph.controls.first(),
                    Some(Control::Generic(generic))
                        if generic.equation.as_ref().is_some_and(|equation| !equation.inline)
                )
                && fragment
                    .header
                    .para_shapes
                    .get(usize::from(paragraph.para_shape.0))
                    .is_some_and(|shape| shape.head_type() == 0);
            if standalone_block_equation {
                after_heading = false;
                // The equation style is optional in the paper map; use body style when absent.
                return if map.roles.contains_key(&PaperRole::Equation) {
                    PaperRole::Equation
                } else {
                    PaperRole::Body
                };
            }
            let role = if after_heading && map.roles.contains_key(&PaperRole::BodyFirst) {
                PaperRole::BodyFirst
            } else {
                PaperRole::Body
            };
            after_heading = false;
            role
        })
        .collect::<Vec<_>>();
    if generated_reference_paragraphs > 0 {
        anyhow::ensure!(
            roles.len() >= generated_reference_paragraphs,
            "참고문헌 문단이 마크다운 변환에서 누락되었습니다. 원고의 참고문헌 항목을 확인하고 다시 실행하세요"
        );
        let heading = roles.len() - generated_reference_paragraphs;
        roles[heading] = PaperRole::ReferenceHeading;
        roles[heading + 1..].fill(PaperRole::Reference);
    }
    Ok(roles)
}

fn bibliography_format(path: &Path) -> anyhow::Result<BibliographyFormat> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("bib") => Ok(BibliographyFormat::BibTeX),
        Some("json" | "csljson" | "csl-json") => Ok(BibliographyFormat::CslJson),
        _ => anyhow::bail!(
            "지원하지 않는 참고문헌 파일 형식입니다: {}. `.bib` BibTeX 또는 `.json` CSL-JSON 파일을 지정하세요",
            path.display()
        ),
    }
}

fn reference_heading_text(template: &hwp_model::Document, map: &PaperMap) -> String {
    map.roles
        .get(&PaperRole::ReferenceHeading)
        .and_then(|proposal| {
            template
                .sections
                .iter()
                .flat_map(|section| &section.paragraphs)
                .find(|paragraph| paragraph.style.0 as usize == proposal.style.id)
                .map(|paragraph| paragraph.own_text().trim().to_owned())
        })
        .filter(|heading| !heading.is_empty())
        .unwrap_or_else(|| "References".to_owned())
}

fn append_generated_references(
    markdown: &str,
    references: &[FormattedReference],
    heading: String,
    literal_dollar_marker: char,
) -> String {
    let mut result = markdown.trim_end().to_owned();
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    let heading = heading.trim().trim_start_matches('#').trim();
    result.push_str("# ");
    result.push_str(if heading.is_empty() {
        "References"
    } else {
        heading
    });
    result.push_str("\n\n");
    result.push_str(&references_markdown(references, literal_dollar_marker));
    result.push('\n');
    result
}

fn select_reference_dollar_marker(
    markdown: &str,
    references: &[FormattedReference],
) -> anyhow::Result<char> {
    (0xE000..=0xF8FF)
        .filter_map(char::from_u32)
        .find(|marker| {
            !markdown.contains(*marker)
                && references
                    .iter()
                    .all(|reference| !reference.text.contains(*marker))
        })
        .context(
            "참고문헌에 달러 기호를 보존할 표식 문자가 없습니다. 원고나 참고문헌에서 BMP 사용자 영역 문자를 줄인 뒤 다시 실행하세요",
        )
}

fn restore_reference_dollar_markers(
    document: &mut hwp_model::Document,
    roles: &[PaperRole],
    marker: char,
) {
    for (paragraph, role) in document
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
        .zip(roles)
    {
        if *role == PaperRole::Reference {
            for character in &mut paragraph.chars {
                if *character == HwpChar::Text(marker) {
                    *character = HwpChar::Text('$');
                }
            }
        }
    }
}

fn column_width_at(map: &PaperMap, section: usize, paragraph: usize) -> Option<i32> {
    let section = map.sections.iter().find(|entry| entry.section == section)?;
    let page = section.page?;
    let body_width = page
        .width
        .0
        .checked_sub(page.margin_left.0)?
        .checked_sub(page.margin_right.0)?
        .checked_sub(page.gutter.0)?;
    let Some(column) = section
        .columns
        .iter()
        .rfind(|column| column.paragraph <= paragraph)
    else {
        return (body_width > 0).then_some(body_width);
    };
    let definition = &column.definition;
    let count = i32::from(definition.count).max(1);
    let width = if definition.same_width {
        body_width.checked_sub(definition.gap.checked_mul(count - 1)?)? / count
    } else {
        *definition.widths.iter().min()?
    };
    (width > 0).then_some(width)
}

fn size_pictures(paragraph: &mut Paragraph, width: i32) {
    for control in &mut paragraph.controls {
        match control {
            Control::Picture(picture) if picture.width.0 > 0 => {
                let height =
                    i64::from(picture.height.0) * i64::from(width) / i64::from(picture.width.0);
                picture.width = HwpUnit(width);
                picture.height = HwpUnit(height.clamp(1, i64::from(i32::MAX)) as i32);
            }
            Control::Table(table) => {
                for cell in &mut table.cells {
                    let cell_width = cell.width.0.clamp(1, width);
                    for paragraph in &mut cell.paragraphs {
                        size_pictures(paragraph, cell_width);
                    }
                }
            }
            _ => {}
        }
    }
}

const HEADINGS: [PaperRole; 4] = [
    PaperRole::Heading1,
    PaperRole::Heading2,
    PaperRole::Heading3,
    PaperRole::Heading4,
];

struct HeadingNumbers {
    counters: [usize; 4],
    patterns: [Option<(char, usize, Option<char>)>; 4],
}

impl HeadingNumbers {
    fn from_template(template: &hwp_model::Document, map: &PaperMap) -> Self {
        let patterns = HEADINGS.map(|role| {
            let proposal = map.roles.get(&role)?;
            let shape = template.header.styles.get(proposal.style.id)?.para_shape.0;
            if (template.header.para_shapes.get(usize::from(shape))?.attr1 >> 23) & 3 != 0 {
                return None;
            }
            template
                .sections
                .iter()
                .flat_map(|section| &section.paragraphs)
                .filter(|paragraph| usize::from(paragraph.style.0) == proposal.style.id)
                .find_map(|paragraph| heading_prefix(&paragraph.own_text()))
        });
        Self {
            counters: [0; 4],
            patterns,
        }
    }

    fn apply(&mut self, paragraph: &mut Paragraph, role: PaperRole) {
        let Some(level) = HEADINGS.iter().position(|heading| *heading == role) else {
            return;
        };
        self.counters[level] += 1;
        self.counters[level + 1..].fill(0);
        let Some((separator, depth, suffix)) = self.patterns[level] else {
            return;
        };
        if heading_prefix(&paragraph.own_text()).is_some() {
            return;
        }
        let first = (level + 1).saturating_sub(depth);
        let mut prefix = self.counters[first..=level]
            .iter()
            .map(|n| (*n).max(1).to_string())
            .collect::<Vec<_>>()
            .join(&separator.to_string());
        prefix.extend(suffix);
        prefix.push(' ');
        let position = paragraph
            .chars
            .iter()
            .position(|character| matches!(character, HwpChar::Text(_)))
            .unwrap_or(0);
        let offset = paragraph.chars[..position]
            .iter()
            .map(HwpChar::wchar_width)
            .sum::<u32>();
        for (start, _) in &mut paragraph.char_shape_runs {
            if *start > offset {
                *start += prefix.len() as u32;
            }
        }
        paragraph
            .chars
            .splice(position..position, prefix.chars().map(HwpChar::Text));
    }

    fn paper_patterns(
        &self,
    ) -> [Option<hwp_convert::from_markdown::PaperHeadingNumberingPattern>; 4] {
        self.patterns.map(|pattern| {
            pattern.map(|(separator, depth, suffix)| {
                hwp_convert::from_markdown::PaperHeadingNumberingPattern {
                    separator,
                    depth,
                    suffix,
                }
            })
        })
    }
}

fn heading_prefix(text: &str) -> Option<(char, usize, Option<char>)> {
    let (token, _) = text.trim_start().split_once(char::is_whitespace)?;
    let suffix = token.chars().last().filter(|c| matches!(c, '.' | ')'));
    let core = suffix.map_or(token, |last| token.strip_suffix(last).unwrap_or(token));
    let separator = if core.contains('-') { '-' } else { '.' };
    let mut depth = 0;
    for component in core.split(separator) {
        if component.is_empty() || !component.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        depth += 1;
    }
    (depth > 1 || suffix.is_some()).then_some((separator, depth, suffix))
}

struct StyleApplier<'a> {
    map: &'a PaperMap,
    map_path: &'a Path,
    template_header: &'a DocHeader,
    header: &'a mut DocHeader,
    hyperlink: Option<hwp_convert::paper::ImportedHyperlink>,
    equation_tab_position: Option<i32>,
    used: &'a mut BTreeMap<PaperRole, usize>,
}

impl StyleApplier<'_> {
    fn missing(&self, role: PaperRole) -> anyhow::Error {
        let name = serde_json::to_value(role).expect("serializable role");
        anyhow::anyhow!(
            "{} 역할의 문단 스타일 또는 예시 문단을 확인할 수 없습니다: {}. 양식과 맵의 해당 역할을 확인하세요",
            name.as_str().unwrap_or_default(),
            self.map_path.display()
        )
    }

    fn apply(
        &mut self,
        paragraph: &mut Paragraph,
        role: PaperRole,
        preserve_imported: bool,
    ) -> anyhow::Result<()> {
        let proposal = self
            .map
            .roles
            .get(&role)
            .ok_or_else(|| self.missing(role))?;
        let id = u8::try_from(proposal.style.id).map_err(|_| self.missing(role))?;
        let style = self
            .template_header
            .styles
            .get(proposal.style.id)
            .filter(|style| {
                style.name == proposal.style.name
                    && style.attr & 7 == 0
                    && !style.kind_unknown
                    && self
                        .template_header
                        .para_shapes
                        .get(usize::from(style.para_shape.0))
                        .is_some()
                    && self
                        .template_header
                        .char_shapes
                        .get(usize::from(style.char_shape.0))
                        .is_some()
            })
            .ok_or_else(|| self.missing(role))?;
        let (style_para_shape, char_shape) = (style.para_shape, style.char_shape);
        let para_shape = self.paragraph_shape_for_role(role, style_para_shape)?;
        let source_shape = paragraph.para_shape;
        paragraph.style = StyleId(u16::from(id));
        paragraph.para_shape = para_shape;
        if preserve_imported {
            self.retain_list_shape(paragraph, source_shape)?;
            self.retain_emphasis(paragraph, char_shape)?;
        } else {
            paragraph.char_shape_runs = vec![(0, char_shape)];
        }
        paragraph.line_segs.clear();
        *self.used.entry(role).or_default() += 1;
        Ok(())
    }

    fn paragraph_shape_for_role(
        &mut self,
        role: PaperRole,
        style_para_shape: ParaShapeId,
    ) -> anyhow::Result<ParaShapeId> {
        if role != PaperRole::Equation {
            return Ok(style_para_shape);
        }
        let mut shape = self
            .template_header
            .para_shapes
            .get(usize::from(style_para_shape.0))
            .context("매핑된 수식 문단 모양을 찾을 수 없습니다")?
            .clone();
        let position = self
            .equation_tab_position
            .filter(|position| *position > 0)
            .context("수식 번호의 오른쪽 탭 위치를 계산할 본문 너비가 없습니다")?;
        shape.tab_def_id = ensure_right_tab_stop(self.header, position)?;
        Ok(ParaShapeId(shape_id(&mut self.header.para_shapes, shape)?))
    }

    fn retain_list_shape(
        &mut self,
        paragraph: &mut Paragraph,
        source_id: ParaShapeId,
    ) -> anyhow::Result<()> {
        const LIST_BITS: u32 = 0x1f << 23;
        let shapes = &mut self.header.para_shapes;
        let Some(source) = shapes.get(usize::from(source_id.0)) else {
            return Ok(());
        };
        if !matches!(source.head_type(), 2 | 3) {
            return Ok(());
        }
        let mut mapped = shapes[usize::from(paragraph.para_shape.0)].clone();
        mapped.attr1 = (mapped.attr1 & !LIST_BITS) | (source.attr1 & LIST_BITS);
        mapped.numbering_id = source.numbering_id;
        mapped.list_level = source.list_level;
        mapped.margin_left = source.margin_left;
        mapped.indent = source.indent;
        paragraph.para_shape = ParaShapeId(shape_id(shapes, mapped)?);
        Ok(())
    }

    fn retain_emphasis(
        &mut self,
        paragraph: &mut Paragraph,
        base: CharShapeId,
    ) -> anyhow::Result<()> {
        if paragraph.char_shape_runs.is_empty() {
            paragraph.char_shape_runs.push((0, base));
            return Ok(());
        }
        let shapes = &mut self.header.char_shapes;
        let base_shape = shapes
            .get(usize::from(base.0))
            .context(
                "매핑된 스타일의 글자 모양이 없습니다. 양식의 스타일을 확인하고 맵을 다시 만드세요",
            )?
            .clone();
        for (_, id) in &mut paragraph.char_shape_runs {
            let mut mapped = base_shape.clone();
            if let Some(imported) = shapes.get(usize::from(id.0)) {
                // HWP 5.0 §4.2.6.
                const UNDERLINE: u32 = 0xfc;
                const SCRIPT: u32 = (1 << 15) | (1 << 16);
                mapped.attr |= imported.attr & 3;
                if imported.underline_kind() != 0 {
                    mapped.attr = (mapped.attr & !UNDERLINE) | (imported.attr & UNDERLINE);
                    mapped.underline_color = imported.underline_color;
                    mapped.underline_shape = imported.underline_shape;
                }
                if imported.attr & SCRIPT != 0 {
                    mapped.attr = (mapped.attr & !SCRIPT) | (imported.attr & SCRIPT);
                }
                mapped.strike |= imported.strike;
            }
            if let Some(link) = &self.hyperlink
                && *id == link.shape
            {
                mapped.text_color = link.text_color;
            }
            *id = CharShapeId(shape_id(shapes, mapped)?);
        }
        Ok(())
    }

    fn nested(&mut self, paragraph: &mut Paragraph) -> anyhow::Result<()> {
        for control in &mut paragraph.controls {
            self.nested_control(control)?;
        }
        Ok(())
    }

    fn nested_control(&mut self, control: &mut Control) -> anyhow::Result<()> {
        match control {
            Control::Table(table) => {
                if let Some(caption) = table.caption.as_mut() {
                    self.caption_paragraphs(caption, PaperRole::CaptionTable)?;
                }
                for paragraph in table.cells.iter_mut().flat_map(|cell| &mut cell.paragraphs) {
                    self.apply(paragraph, PaperRole::TableText, true)?;
                    self.nested(paragraph)?;
                }
            }
            Control::Picture(picture) => {
                if let Some(caption) = picture.caption.as_mut() {
                    self.caption_paragraphs(caption, PaperRole::CaptionFigure)?;
                }
            }
            Control::Generic(control) if matches!(&control.ctrl_id, b"fn  " | b"en  ") => {
                for paragraph in control
                    .paragraph_lists
                    .iter_mut()
                    .flat_map(|list| &mut list.paragraphs)
                {
                    self.apply(paragraph, PaperRole::Footnote, true)?;
                    self.nested(paragraph)?;
                }
            }
            Control::Generic(control) => {
                if let Some(caption) = control.caption.as_mut() {
                    self.caption_paragraphs(caption, PaperRole::CaptionFigure)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn caption_paragraphs(
        &mut self,
        caption: &mut hwp_model::Caption,
        role: PaperRole,
    ) -> anyhow::Result<()> {
        if self.map.roles.contains_key(&role) {
            for paragraph in &mut caption.paragraphs {
                self.apply(paragraph, role, true)?;
                self.nested(paragraph)?;
            }
        }
        Ok(())
    }
}

/// Return an explicit right-aligned tab stop at the mapped body/column width. The renderer uses
/// explicit tab items for alignment; TAB_DEF's auto-right bit only controls the fallback grid.
fn ensure_right_tab_stop(header: &mut DocHeader, position: i32) -> anyhow::Result<u16> {
    synchronize_tab_tables(header)?;
    if let Some(index) = header.tab_stops.iter().position(|definition| {
        definition.items.len() == 1
            && definition.items[0].pos == position
            && definition.items[0].kind == 1
            && definition.items[0].fill == 0
    }) {
        return u16::try_from(index).context("수식 오른쪽 탭 정의가 너무 많습니다");
    }

    let index = u16::try_from(header.tab_stops.len()).context("문서 탭 정의가 너무 많습니다")?;
    let definition = TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: position,
            kind: 1,
            fill: 0,
        }],
    };
    header.tab_defs.push(encode_tab_definition(&definition)?);
    header.tab_stops.push(definition);
    Ok(index)
}

fn synchronize_tab_tables(header: &mut DocHeader) -> anyhow::Result<()> {
    if header.tab_defs.is_empty() && header.tab_stops.is_empty() {
        for attr in [0, 1, 2] {
            let definition = TabDef {
                attr,
                items: Vec::new(),
            };
            header.tab_defs.push(encode_tab_definition(&definition)?);
            header.tab_stops.push(definition);
        }
        return Ok(());
    }
    if header.tab_defs.is_empty() {
        header.tab_defs = header
            .tab_stops
            .iter()
            .map(encode_tab_definition)
            .collect::<anyhow::Result<Vec<_>>>()?;
    } else if header.tab_stops.is_empty() {
        header.tab_stops = header.tab_defs.iter().map(decode_tab_definition).collect();
    }
    while header.tab_defs.len() < header.tab_stops.len() {
        header.tab_defs.push(encode_tab_definition(
            &header.tab_stops[header.tab_defs.len()],
        )?);
    }
    while header.tab_stops.len() < header.tab_defs.len() {
        header.tab_stops.push(decode_tab_definition(
            &header.tab_defs[header.tab_stops.len()],
        ));
    }
    Ok(())
}

fn encode_tab_definition(definition: &TabDef) -> anyhow::Result<RawEntry> {
    let count = u16::try_from(definition.items.len()).context("탭 위치가 너무 많습니다")?;
    let mut data = Vec::with_capacity(8 + definition.items.len() * 8);
    data.extend_from_slice(&definition.attr.to_le_bytes());
    data.extend_from_slice(&count.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    for item in &definition.items {
        data.extend_from_slice(&item.pos.to_le_bytes());
        data.push(item.kind);
        data.push(item.fill);
        data.extend_from_slice(&0u16.to_le_bytes());
    }
    Ok(RawEntry {
        data,
        children: Vec::new(),
    })
}

fn decode_tab_definition(raw: &RawEntry) -> TabDef {
    let Some(bytes) = raw.data.get(..4) else {
        return TabDef::default();
    };
    let attr = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let count = raw
        .data
        .get(4..6)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .unwrap_or(0);
    let mut items = Vec::new();
    for index in 0..usize::from(count) {
        let start = 8 + index * 8;
        let Some(item) = raw.data.get(start..start + 8) else {
            break;
        };
        items.push(TabItem {
            pos: i32::from_le_bytes([item[0], item[1], item[2], item[3]]),
            kind: item[4],
            fill: item[5],
        });
    }
    TabDef { attr, items }
}

fn shape_id<T: PartialEq>(shapes: &mut Vec<T>, shape: T) -> anyhow::Result<u16> {
    if let Some(index) = shapes.iter().position(|existing| *existing == shape) {
        return Ok(u16::try_from(index)?);
    }
    let id = u16::try_from(shapes.len()).context(
        "양식의 모양 정의 수가 한도를 넘었습니다. 사용하지 않는 스타일이 적은 양식으로 다시 실행하세요",
    )?;
    shapes.push(shape);
    Ok(id)
}

fn set_text(paragraph: &mut Paragraph, text: &str) {
    paragraph.chars = text
        .chars()
        .map(|c| {
            if c == '\n' {
                HwpChar::CharCtrl(10)
            } else {
                HwpChar::Text(c)
            }
        })
        .chain(std::iter::once(HwpChar::CharCtrl(13)))
        .collect();
    paragraph.line_segs.clear();
}

fn front_values(
    front: &PaperFrontMatter,
    variant: PaperVariant,
    omitted: &mut Vec<&'static str>,
) -> BTreeMap<PaperRole, String> {
    use PaperRole::*;
    let mut values = BTreeMap::from([
        (Title, front.title.clone()),
        (TitleEn, front.title_en.clone().unwrap_or_default()),
        (Abstract, front.r#abstract.clone().unwrap_or_default()),
        (AbstractEn, front.abstract_en.clone().unwrap_or_default()),
        (Keywords, front.keywords.join(", ")),
        (KeywordsEn, front.keywords_en.join(", ")),
    ]);
    let mut identity = [
        (
            Author,
            front
                .authors
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            AuthorEn,
            front
                .authors
                .iter()
                .filter_map(|a| a.name_en.as_deref())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            Affiliation,
            front
                .authors
                .iter()
                .filter_map(|a| a.affiliation.as_deref())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            AffiliationEn,
            front
                .authors
                .iter()
                .filter_map(|a| a.affiliation_en.as_deref())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            Acknowledgement,
            front.acknowledgement.clone().unwrap_or_default(),
        ),
        (
            Bio,
            front
                .bio
                .iter()
                .map(|(name, value)| format!("{name}: {value}"))
                .collect::<Vec<_>>()
                .join("\n"),
        ),
    ];
    if variant == PaperVariant::Review {
        for (key, present) in [
            ("authors", !front.authors.is_empty()),
            (
                "affiliations",
                !identity[2].1.is_empty() || !identity[3].1.is_empty(),
            ),
            ("acknowledgement", front.acknowledgement.is_some()),
            ("orcid", front.authors.iter().any(|a| a.orcid.is_some())),
            ("bio", !front.bio.is_empty()),
            (
                "corresponding_author_footnotes",
                front.authors.iter().any(|a| a.corresponding),
            ),
            ("header", front.header.is_some()),
        ] {
            if present {
                omitted.push(key);
            }
        }
        for (_, text) in &mut identity {
            text.clear();
        }
    } else {
        let orcids = front
            .authors
            .iter()
            .filter_map(|a| a.orcid.as_deref())
            .collect::<Vec<_>>();
        if !orcids.is_empty() {
            identity[0]
                .1
                .push_str(&format!(" (ORCID: {})", orcids.join(", ")));
        }
    }
    if variant == PaperVariant::Review || front.bio.is_empty() {
        values.insert(BioHeading, String::new());
    }
    values.extend(identity);
    values
}

#[cfg(test)]
mod tests {
    use super::{body_roles, ensure_right_tab_stop, validate_role_styles};
    use std::collections::BTreeMap;
    use std::path::Path;

    use hwp_cli::paper_map::PaperRole;
    use hwp_model::{DocHeader, TabDef, TabItem};

    #[test]
    fn right_equation_tab_does_not_reuse_a_leader_or_multi_stop_definition() {
        let mut header = DocHeader {
            tab_stops: vec![TabDef {
                attr: 0,
                items: vec![
                    TabItem {
                        pos: 100,
                        kind: 0,
                        fill: 0,
                    },
                    TabItem {
                        pos: 200,
                        kind: 1,
                        fill: 1,
                    },
                ],
            }],
            ..DocHeader::default()
        };

        let id = ensure_right_tab_stop(&mut header, 200).unwrap();
        assert_eq!(id, 1);
        assert_eq!(header.tab_stops.len(), 2);
        assert_eq!(
            header.tab_stops[1].items,
            [TabItem {
                pos: 200,
                kind: 1,
                fill: 0,
            }]
        );
        assert_eq!(ensure_right_tab_stop(&mut header, 200).unwrap(), id);
        assert_eq!(header.tab_stops.len(), 2);
    }

    #[test]
    fn block_equations_receive_the_mapped_equation_role() {
        let (document, warnings, _conversions) =
            hwp_convert::from_markdown::from_markdown_report_with_math(
                "Inline $x^2$.\n\n$$y^2$$\n",
                &hwp_convert::MarkdownImportOptions {
                    math_mode: hwp_convert::MathMode::Latex,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut map = hwp_cli::paper_map::inspect(&document, String::new());
        map.roles.insert(
            PaperRole::Equation,
            hwp_cli::paper_map::RoleProposal {
                style: hwp_cli::paper_map::PaperStyle {
                    id: 0,
                    name: "equation".into(),
                    english_name: "Equation".into(),
                    kind: hwp_cli::paper_map::StyleKind::Paragraph,
                    body_paragraphs: 1,
                },
                confidence: hwp_cli::paper_map::Confidence::High,
                evidence: hwp_cli::paper_map::NameEvidence::Name,
            },
        );
        let roles = body_roles(&document, &map, &[], 0).unwrap();
        assert!(roles.contains(&PaperRole::Equation), "{roles:?}");
        assert_eq!(
            roles
                .iter()
                .filter(|role| **role == PaperRole::Equation)
                .count(),
            1,
            "inline equations keep their surrounding body role"
        );
    }

    #[test]
    fn reference_role_style_collisions_are_checked_only_when_references_are_generated() {
        let document = hwp_convert::from_markdown("Body");
        let mut map = hwp_cli::paper_map::inspect(&document, String::new());
        let proposal = hwp_cli::paper_map::RoleProposal {
            style: hwp_cli::paper_map::PaperStyle {
                id: 0,
                name: "Body".into(),
                english_name: "Body".into(),
                kind: hwp_cli::paper_map::StyleKind::Paragraph,
                body_paragraphs: 1,
            },
            confidence: hwp_cli::paper_map::Confidence::High,
            evidence: hwp_cli::paper_map::NameEvidence::Name,
        };
        map.roles.insert(PaperRole::Body, proposal.clone());
        map.roles.insert(PaperRole::Reference, proposal.clone());

        assert!(
            validate_role_styles(&map, Path::new("paper-map.json"), &BTreeMap::new(), false)
                .is_ok()
        );
        assert!(
            validate_role_styles(&map, Path::new("paper-map.json"), &BTreeMap::new(), true)
                .is_err()
        );

        let mut heading_map = map.clone();
        heading_map.roles.clear();
        heading_map
            .roles
            .insert(PaperRole::Heading1, proposal.clone());
        heading_map
            .roles
            .insert(PaperRole::ReferenceHeading, proposal);
        assert!(
            validate_role_styles(
                &heading_map,
                Path::new("paper-map.json"),
                &BTreeMap::new(),
                false,
            )
            .is_ok()
        );
        assert!(
            validate_role_styles(
                &heading_map,
                Path::new("paper-map.json"),
                &BTreeMap::new(),
                true,
            )
            .is_err()
        );
    }
}
