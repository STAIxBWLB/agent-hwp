//! Build a manuscript inside an exact journal template.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::commands::covered_row_repair::RepairInput;
use anyhow::Context as _;
use hwp_cli::i18n::{Lang, ReportLabel};
use hwp_cli::paper_map::{
    BodyRange, CaptionEnglishLayout as MapCaptionEnglishLayout, PaperCaptionPlacementRole,
    PaperMap, PaperRole,
};
use hwp_cli::terminal_output::OutputPolicy;
use hwp_convert::bib::{
    BibliographyFormat, BibliographyOptions, parse_bibliography, resolve_citations_with_math,
};
use hwp_convert::paper::{
    PaperFrontMatter, append_correspondence_note, parse_manuscript, replace_imported_body,
};
use hwp_model::{
    CharShapeId, Control, DocHeader, Document, GenericControl, HwpChar, HwpUnit, ParaShapeId,
    Paragraph, StyleId, TabDef, TabItem,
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
    pub image_roots: Vec<PathBuf>,
    pub bibliography: Option<&'a Path>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    image_roots: Option<Vec<String>>,
    math_conversions: Vec<MathConversionReport>,
    page_count: usize,
}

#[derive(Serialize)]
struct MathConversionReport {
    source_latex: String,
    hwp_script: String,
    source_line: usize,
    inline: bool,
}

/// The container `paper build` writes, chosen by the `-o` extension (#815).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaperOutputFormat {
    /// `.hwp`: HWP 5.0, as before.
    Hwp,
    /// `.hwpx`: HWPX, through the writer `ahwp convert` uses.
    Hwpx,
}

/// The output format for `-o`, by its extension in any letter case. Any other extension, or
/// none, is refused before anything is read or written.
fn paper_output_format(output: &Path, language: Lang) -> anyhow::Result<PaperOutputFormat> {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("hwp") => Ok(PaperOutputFormat::Hwp),
        Some("hwpx") => Ok(PaperOutputFormat::Hwpx),
        _ => anyhow::bail!(match language {
            Lang::En => format!(
                "paper build writes HWP 5.0 or HWPX, chosen by the output extension: {}. Use -o <name>.hwp or -o <name>.hwpx",
                output.display()
            ),
            Lang::Ko => format!(
                "paper build는 출력 확장자에 따라 HWP 5.0 또는 HWPX를 씁니다: {}. -o <이름>.hwp 또는 -o <이름>.hwpx로 지정하세요",
                output.display()
            ),
        }),
    }
}

pub(crate) fn run(request: Request<'_>, policy: &OutputPolicy) -> anyhow::Result<()> {
    let output_format = paper_output_format(request.output, policy.language())?;
    let image_roots = canonicalize_image_roots(&request.image_roots)?;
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
    let record_path = matches!(
        map.caption_en_layout,
        MapCaptionEnglishLayout::SameLineBrackets
    )
    .then(|| super::paper_captions::beside(request.output));
    if let Some(path) = &record_path {
        input_paths.push(request.output);
        output::reject_output_aliases(path, &input_paths)?;
    }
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
    let source_line_offset =
        hwp_convert::bib::count_line_breaks(&text.as_bytes()[..text.len() - markdown.len()]);
    let resolved_bibliography = request
        .bibliography
        .map(|path| {
            let input = fs::read_to_string(path).with_context(|| {
                format!(
                    "참고문헌 파일을 읽을 수 없습니다: {}. BibTeX 또는 CSL-JSON UTF-8 파일을 확인하세요",
                    path.display()
                )
            })?;
            let format = bibliography_format(path)?;
            let entries = parse_bibliography(&input, format)?;
            resolve_citations_with_math(
                markdown,
                &entries,
                &BibliographyOptions::default(),
                source_line_offset,
                request.math_mode.is_some(),
            )
            .map_err(anyhow::Error::from)
        })
        .transpose()?;
    if let Some(resolved) = &resolved_bibliography
        && !resolved.unused_keys.is_empty()
    {
        let message = match policy.language() {
            Lang::En => format!(
                "Uncited bibliography entries were omitted: {}",
                resolved.unused_keys.join(", ")
            ),
            Lang::Ko => format!(
                "인용되지 않은 참고문헌 항목은 제외했습니다: {}",
                resolved.unused_keys.join(", ")
            ),
        };
        policy.warning(ReportLabel::DocumentWrite, &message);
    }
    let import_markdown = resolved_bibliography
        .as_ref()
        .map_or(markdown, |resolved| resolved.markdown.as_str());
    let mut omitted_blocks = Vec::new();
    let front_blocks = front_values(&front, request.variant, &mut omitted_blocks);
    validate_role_styles(&map, request.map, &front_blocks)?;
    if hwp_convert::paper::requests_full_width_image(import_markdown) {
        return Err(FullWidthImage.into());
    }
    let body_range = map.sample_body.as_ref().context(
        "맵에 교체할 예시 본문 범위가 없습니다. 양식의 본문 역할과 연속 범위를 확인하고 ahwp paper inspect를 다시 실행하세요",
    )?;

    let report = output::read_private_input_snapshot(request.template, |snapshot, digest| {
        map.verify_template(&fs::read(snapshot)?)?;
        let template = cat::load_document(snapshot)?;
        let has_native_caption_number = map.native_caption_numbers
            && retained_template_has_native_caption_numbering(&template, body_range);
        let native_caption_numbers = map.native_caption_numbers && !has_native_caption_number;
        if has_native_caption_number {
            let message = match policy.language() {
                Lang::En => {
                    "Native figure/table captions stayed as typed text because the template has a native figure/table number or counter start or reset that could diverge from generated references. Remove or replace the template's native number or counter start, or set native_caption_numbers to false."
                }
                Lang::Ko => {
                    "양식의 네이티브 그림/표 번호 또는 번호 시작값·재시작 설정이 생성한 참조 번호와 달라질 수 있어 캡션 번호는 텍스트로 유지했습니다. 양식의 네이티브 번호나 번호 시작 설정을 제거하거나 교체하세요. 또는 native_caption_numbers를 false로 설정하세요."
                }
            };
            policy.warning(ReportLabel::DocumentWrite, message);
        }
        let reference_range = resolved_bibliography
            .as_ref()
            .map(|_| mapped_reference_range(&template, &map, body_range, request.map))
            .transpose()?;
        // Without --bib, the template's sample reference list (its heading and
        // entries) is removed when the mapped range resolves safely (#826). An
        // unsafe range is kept with a warning, so a build that works today still does.
        let sample_reference_range = if resolved_bibliography.is_none()
            && (map.roles.contains_key(&PaperRole::ReferenceHeading)
                || map.roles.contains_key(&PaperRole::Reference))
        {
            match sample_reference_range(&template, &map, body_range, request.map) {
                Ok(range) => Some(range),
                Err(error) => {
                    warn_sample_references_kept(policy, &error);
                    None
                }
            }
        } else {
            None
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
            roots: &image_roots,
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
            native_caption_numbers,
            section_numbering: Some(numbering.paper_patterns()),
            source_line_offset,
        };
        if let Some(math_mode) = request.math_mode {
            import_options.math_mode = math_mode;
        }
        let imported = hwp_convert::from_markdown::import_paper_with_captions(
            import_markdown,
            &import_options,
            &markup,
            request.math_mode.is_some(),
        );
        let ((fragment, warnings, equation_number_paragraphs, math_conversions), captions) = imported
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
            if let Some(message) = localize_native_caption_warning(&warning, policy.language()) {
                policy.warning(ReportLabel::DocumentWrite, &message);
            } else {
                policy.warning(ReportLabel::DocumentWrite, &warning);
            }
        }

        for (level, text) in hwp_convert::from_markdown::deep_headings(markdown) {
            policy.warning(
                ReportLabel::DocumentWrite,
                &unsupported_heading_warning(level, &text, policy.language()),
            );
        }
        let roles = body_roles(&fragment, &map, &equation_number_paragraphs);
        let actual = hwp_cli::paper_map::inspect(&template, digest.to_owned());
        let column_width = column_width_at(&actual, body_range.section, body_range.start)?;
        let imported_body = replace_imported_body(
            &template,
            body_range.section,
            body_range.start..body_range.end_exclusive,
            fragment,
        )
        .map_err(anyhow::Error::msg)?;
        let mut built = imported_body.document;
        // The template's HWPX thumbnail (`Preview/PrvImage.png`) shows the template, not the
        // manuscript; publishing it would show the wrong document. Drop it here, not in the
        // shared writer, so `convert` and `edit` keep a source's thumbnail.
        built.hwpx_preview_image = None;
        // Other preview slots a Hangul-saved HWPX may carry (`Preview/PrvImage.bmp`, ...) and
        // their manifest items are the template's too; keeping only the item would leave it
        // pointing at a missing entry.
        built
            .hwpx_extra_entries
            .retain(|(name, _)| !name.starts_with("Preview/PrvImage"));
        built
            .hwpx_opf_extra_items
            .retain(|(_, href, _)| !href.starts_with("Preview/PrvImage"));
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
            image_roots: (!image_roots.is_empty()).then(|| {
                // The report schema is string-only, so non-UTF-8 native paths are represented
                // lossily in this informational field.
                image_roots
                    .iter()
                    .map(|root| root.to_string_lossy().into_owned())
                    .collect()
            }),
            math_conversions: math_conversions
                .into_iter()
                .map(|conversion| MathConversionReport {
                    source_latex: conversion.source_latex,
                    hwp_script: conversion.hwp_script,
                    source_line: conversion.source_line,
                    inline: conversion.inline,
                })
                .collect(),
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
        let mut unfitted_nested = 0;
        for (paragraph, role) in section.paragraphs[body_range.start..body_range.start + imported]
            .iter_mut()
            .zip(roles)
        {
            style.apply(paragraph, role, true)?;
            numbering.apply(paragraph, role);
            style.nested(paragraph)?;
            // After the styles: fitting may give a table paragraph (in the body or a cell) a
            // copy of its mapped paragraph shape without margins and indent.
            if let Some(width) = column_width {
                let mut fitter = TableFitter {
                    format: output_format,
                    para_shapes: &mut style.header.para_shapes,
                    unfitted_nested: 0,
                };
                fitter.paragraph(paragraph, width, true)?;
                unfitted_nested += fitter.unfitted_nested;
            }
        }
        if unfitted_nested > 0 {
            let message = match policy.language() {
                Lang::En => format!(
                    "{unfitted_nested} nested table(s) could not be fitted into their cell and keep their original width. Use fewer columns in the outer or the nested table"
                ),
                Lang::Ko => format!(
                    "중첩 표 {unfitted_nested}개를 셀 안에 맞출 수 없어 원래 너비로 두었습니다. 바깥 표나 중첩 표의 열 수를 줄이세요"
                ),
            };
            policy.warning(ReportLabel::DocumentWrite, &message);
        }
        let mut body_start = body_range.start;
        let mut body_end = body_range.start + imported;
        if let (Some(range), Some(resolved)) = (&reference_range, &resolved_bibliography) {
            let range = range.after_body(body_range, imported)?;
            let mut references = Vec::with_capacity(resolved.references.len());
            for reference in &resolved.references {
                let mut paragraph = range.prototype.clone().unwrap_or_default();
                set_text(&mut paragraph, &reference.text);
                style.apply(&mut paragraph, PaperRole::Reference, false)?;
                references.push(paragraph);
            }
            let removed = range.entries.len();
            let delta = references.len() as isize - removed as isize;
            built.sections[range.section]
                .paragraphs
                .splice(range.entries.clone(), references);
            if range.section == body_range.section && range.entries.start <= body_start {
                body_start = body_start.saturating_add_signed(delta);
                body_end = body_end.saturating_add_signed(delta);
            }
        }
        // Without --bib, the sample list (heading and entries) is dropped by the
        // front-matter pass below, in the pre-removal numbering, so the body bounds
        // need no shift. That pass decides whether the section would be left empty.
        let sample_removal = sample_reference_range.as_ref().and_then(|range| {
            match range.after_body(body_range, imported) {
                Ok(range) => Some((range.section, range.entries.start - 1..range.entries.end)),
                Err(error) => {
                    warn_sample_references_kept(policy, &error);
                    None
                }
            }
        });
        let mut seen = BTreeMap::new();
        let body = body_start..body_end;
        for (section_index, section) in built.sections.iter_mut().enumerate() {
            let paragraphs = std::mem::take(&mut section.paragraphs);
            let mut held = Vec::new();
            for (index, mut paragraph) in paragraphs.into_iter().enumerate() {
                if sample_removal.as_ref().is_some_and(|(section, range)| {
                    *section == section_index && range.contains(&index)
                }) {
                    held.push(paragraph);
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
            if section.paragraphs.is_empty() && !held.is_empty() {
                // Removing the sample list would leave the section empty.
                section.paragraphs = held;
                warn_sample_references_kept(
                    policy,
                    &anyhow::anyhow!("참고문헌 예시를 지우면 구역이 비게 됩니다"),
                );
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
        // #877: `paper build` creates the document, so a manuscript table row in which no cell
        // starts is brought to the Hancom-native form once, before the `.hwpx` is written or
        // verified (as `new --from` and `convert` do; the `.hwp` output keeps the row).
        if output_format == PaperOutputFormat::Hwpx {
            output::project_covered_rows_from(&mut built, RepairInput::Source)?;
        }

        let reported_losses = output::write_paper(
            crate::commands::output::Emitted::hwpx_if(output_format == PaperOutputFormat::Hwpx),
            request.output,
            record_path
                .as_deref()
                .map(|path| (path, super::paper_captions::Record::new(captions))),
            |staged| {
                let (write, refusing) = match output_format {
                    PaperOutputFormat::Hwp => {
                        let write = if template.meta.source_format == "hwp5" {
                            convert::write_hwp_preserving_source(
                                snapshot, &template, &built, staged, true, true,
                            )?
                        } else {
                            convert::write_hwp(&built, staged, true)?
                        };
                        let refusing = write.preservation.clone();
                        (write, refusing)
                    }
                    PaperOutputFormat::Hwpx => {
                        // The #583 rule: refuse on what the HWPX writer itself reported (and
                        // the two accounting codes that predate it); report the rest, such as
                        // the HWP 5.0 to HWPX timestamp precision loss, as `edit` does.
                        let (write, writer_own) = convert::write_hwpx_converted(&built, staged)?;
                        let refusing = crate::commands::edit::refusing_cross_format_events(
                            &writer_own,
                            &write.preservation,
                        );
                        (write, refusing)
                    }
                };
                for warning in &write.warnings {
                    policy.warning(ReportLabel::DocumentWrite, warning);
                }
                let refused = crate::commands::reject_preservation_loss("paper build", &refusing);
                if output_format == PaperOutputFormat::Hwpx {
                    refused.map_err(|error| {
                        hwpx_refusal_next_step(
                            error,
                            &refusing,
                            template.meta.source_format == "hwp5",
                        )
                    })?;
                } else {
                    refused?;
                }
                Ok(write.preservation)
            },
            |staged, _| {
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
        crate::commands::preservation::print_report(&reported_losses, policy);
        Ok(report)
    })?;
    if request.report {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let message = match policy.language() {
            Lang::En => "Built journal manuscript",
            Lang::Ko => "학술지 원고 작성 완료",
        };
        let suffix = record_path
            .map(|p| format!(", {}", p.display()))
            .unwrap_or_default();
        policy.confirmation(&format!("{message}: {}{suffix}", request.output.display()))?;
    }
    Ok(())
}

fn bibliography_format(path: &Path) -> anyhow::Result<BibliographyFormat> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "bib" => Ok(BibliographyFormat::BibTeX),
        "json" | "csljson" => Ok(BibliographyFormat::CslJson),
        extension => anyhow::bail!(
            "참고문헌 파일 형식을 확인할 수 없습니다: {}. .bib 또는 .json 파일을 지정하세요",
            if extension.is_empty() {
                "(확장자 없음)"
            } else {
                extension
            }
        ),
    }
}

#[derive(Clone)]
struct MappedReferenceRange {
    section: usize,
    entries: Range<usize>,
    prototype: Option<Paragraph>,
}

impl MappedReferenceRange {
    fn after_body(
        &self,
        body: &hwp_cli::paper_map::BodyRange,
        imported: usize,
    ) -> anyhow::Result<Self> {
        let translate_boundary = |index: usize| -> anyhow::Result<usize> {
            if self.section != body.section || index <= body.start {
                Ok(index)
            } else if index >= body.end_exclusive {
                Ok(body.start + imported + index - body.end_exclusive)
            } else {
                anyhow::bail!(
                    "맵의 참고문헌 예시 범위가 교체할 본문 범위와 겹칩니다. ahwp paper inspect로 맵을 다시 만드세요"
                )
            }
        };
        Ok(Self {
            section: self.section,
            entries: translate_boundary(self.entries.start)?..translate_boundary(self.entries.end)?,
            prototype: self.prototype.clone(),
        })
    }
}

fn mapped_reference_range(
    template: &hwp_model::Document,
    map: &PaperMap,
    body: &hwp_cli::paper_map::BodyRange,
    map_path: &Path,
) -> anyhow::Result<MappedReferenceRange> {
    let heading_style = map
        .roles
        .get(&PaperRole::ReferenceHeading)
        .map(|proposal| proposal.style.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "--bib에는 reference_heading 역할이 필요합니다: {}. ahwp paper inspect로 맵을 만들고 참고문헌 제목 스타일을 확인하세요",
                map_path.display()
            )
        })?;
    let reference_style = map
        .roles
        .get(&PaperRole::Reference)
        .map(|proposal| proposal.style.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "--bib에는 reference 역할이 필요합니다: {}. ahwp paper inspect로 맵을 만들고 참고문헌 항목 스타일을 확인하세요",
                map_path.display()
            )
        })?;
    anyhow::ensure!(
        heading_style != reference_style,
        "reference_heading과 reference 역할이 같은 스타일을 사용합니다: {}. 맵을 열어 역할별 스타일을 구분하세요",
        map_path.display()
    );
    anyhow::ensure!(
        !map.roles.iter().any(|(role, proposal)| {
            !matches!(role, PaperRole::ReferenceHeading | PaperRole::Reference)
                && (proposal.style.id == heading_style || proposal.style.id == reference_style)
        }),
        "reference_heading 또는 reference 스타일이 다른 맵 역할과 겹칩니다: {}. 맵을 열어 각 역할의 스타일을 구분하세요",
        map_path.display()
    );

    let headings = template
        .sections
        .iter()
        .enumerate()
        .flat_map(|(section_index, section)| {
            section
                .paragraphs
                .iter()
                .enumerate()
                .filter(move |(_, paragraph)| paragraph.style.0 as usize == heading_style)
                .map(move |(paragraph_index, _)| (section_index, paragraph_index))
        })
        .collect::<Vec<_>>();
    anyhow::ensure!(
        headings.len() == 1,
        "맵에서 reference_heading 예시 문단을 하나로 정할 수 없습니다: {}. 참고문헌 제목 스타일이 한 문단에만 쓰이도록 맵을 확인하세요",
        map_path.display()
    );
    let (section_index, heading) = headings[0];
    anyhow::ensure!(
        section_index != body.section || !(body.start..body.end_exclusive).contains(&heading),
        "맵의 reference_heading이 교체할 본문 범위 안에 있습니다: {}. ahwp paper inspect로 맵을 다시 만드세요",
        map_path.display()
    );
    let paragraphs = &template.sections[section_index].paragraphs;
    let start = heading + 1;
    let mut end = start;
    while paragraphs
        .get(end)
        .is_some_and(|paragraph| paragraph.style.0 as usize == reference_style)
    {
        let paragraph = &paragraphs[end];
        anyhow::ensure!(
            paragraph.controls.is_empty() && paragraph.extras.is_empty(),
            "맵의 reference 예시 문단에 보존할 개체가 있습니다: {}. 개체가 없는 참고문헌 예시를 사용하세요",
            map_path.display()
        );
        end += 1;
    }
    anyhow::ensure!(
        section_index != body.section || start >= body.end_exclusive || end <= body.start,
        "맵의 reference 예시 범위가 교체할 본문 범위와 겹칩니다: {}. ahwp paper inspect로 맵을 다시 만드세요",
        map_path.display()
    );
    Ok(MappedReferenceRange {
        section: section_index,
        entries: start..end,
        prototype: paragraphs.get(start).filter(|_| start < end).cloned(),
    })
}

/// The mapped sample reference range for a build without --bib: both reference
/// roles, the strict `mapped_reference_range` checks, a heading paragraph that holds
/// no control or extra data (removing it must not drop section or page settings),
/// at least one entry, and no reference-style paragraph outside the range and the
/// sample body (a partial removal would leave sample entries behind).
fn sample_reference_range(
    template: &hwp_model::Document,
    map: &PaperMap,
    body: &hwp_cli::paper_map::BodyRange,
    map_path: &Path,
) -> anyhow::Result<MappedReferenceRange> {
    for role in [PaperRole::ReferenceHeading, PaperRole::Reference] {
        anyhow::ensure!(
            map.roles.contains_key(&role),
            "맵에 {} 역할이 없어 예시 참고문헌 범위를 정할 수 없습니다: {}",
            serde_json::to_value(role)?.as_str().unwrap_or_default(),
            map_path.display()
        );
    }
    let range = mapped_reference_range(template, map, body, map_path)?;
    let heading = &template.sections[range.section].paragraphs[range.entries.start - 1];
    anyhow::ensure!(
        heading.controls.is_empty() && heading.extras.is_empty(),
        "맵의 reference_heading 예시 문단에 보존할 개체가 있습니다: {}",
        map_path.display()
    );
    // Removing only part of the list would leave sample entries behind silently, so
    // the range must hold every reference-style paragraph outside the sample body.
    anyhow::ensure!(
        !range.entries.is_empty(),
        "맵의 reference_heading 바로 뒤에 reference 예시 문단이 없습니다: {}",
        map_path.display()
    );
    let reference_style = map.roles[&PaperRole::Reference].style.id;
    let stray = template
        .sections
        .iter()
        .enumerate()
        .any(|(section, paragraphs)| {
            paragraphs
                .paragraphs
                .iter()
                .enumerate()
                .any(|(index, paragraph)| {
                    paragraph.style.0 as usize == reference_style
                        && !(section == range.section && range.entries.contains(&index))
                        && !(section == body.section
                            && (body.start..body.end_exclusive).contains(&index))
                })
        });
    anyhow::ensure!(
        !stray,
        "reference 스타일 문단이 맵의 예시 범위 밖에도 있습니다: {}",
        map_path.display()
    );
    Ok(range)
}

/// Report that the template's sample references stay in the output.
fn warn_sample_references_kept(policy: &OutputPolicy, error: &anyhow::Error) {
    let message = match policy.language() {
        Lang::En => format!(
            "The template's sample references remain in the output: {error}. Check the reference_heading and reference roles in the map"
        ),
        Lang::Ko => format!(
            "양식의 예시 참고문헌이 출력에 남아 있습니다: {error}. 맵의 reference_heading·reference 역할을 확인하세요"
        ),
    };
    policy.warning(ReportLabel::DocumentWrite, &message);
}

fn localize_native_caption_warning(warning: &str, language: Lang) -> Option<String> {
    if language != Lang::Ko {
        return None;
    }
    let (english_role, korean_role) = if warning.starts_with("Native figure caption numbers") {
        ("figure", "그림")
    } else if warning.starts_with("Native table caption numbers") {
        ("table", "표")
    } else {
        return None;
    };
    let prefix = format!("Native {english_role} caption numbers stay as typed text because ");
    let detail = warning.strip_prefix(&prefix)?;
    let (cause, remedy) = match detail {
        "number_by_section restarts the counters. Turn off number_by_section or set native_caption_numbers to false." => {
            (
                "number_by_section 설정은 섹션마다 번호를 다시 매깁니다.",
                "number_by_section을 끄거나 native_caption_numbers를 false로 설정하세요.",
            )
        }
        "caption_label must contain exactly one {n}. Use exactly one {n} in caption_label or set native_caption_numbers to false." => {
            (
                "caption_label에는 {n}이 정확히 한 번 있어야 합니다.",
                "caption_label에 {n}을 정확히 한 번 사용하거나 native_caption_numbers를 false로 설정하세요.",
            )
        }
        "the number exceeds the HWP auto-number range. Set native_caption_numbers to false to keep the number as typed text." => {
            (
                "번호가 HWP 자동 번호 범위를 초과했습니다.",
                "native_caption_numbers를 false로 설정하세요.",
            )
        }
        _ => return None,
    };
    Some(format!(
        "네이티브 {korean_role} 캡션 번호는 텍스트로 유지했습니다. {cause} {remedy}"
    ))
}

fn retained_template_has_native_caption_numbering(document: &Document, body: &BodyRange) -> bool {
    // 0 and 1 both mean that document-level figure/table numbering starts at 1.
    let document_start_numbers = document.header.properties.start_numbers;
    if document_start_numbers[3] > 1 || document_start_numbers[4] > 1 {
        return true;
    }

    let carried_layout_has_native_caption_number = document
        .sections
        .get(body.section)
        .and_then(|section| section.paragraphs.get(body.start))
        .is_some_and(paragraph_has_carried_layout_native_caption_number);
    carried_layout_has_native_caption_number
        || document
            .sections
            .iter()
            .enumerate()
            .any(|(section_index, section)| {
                section
                    .paragraphs
                    .iter()
                    .enumerate()
                    .filter(|(paragraph_index, _)| {
                        section_index != body.section
                            || !(body.start..body.end_exclusive).contains(paragraph_index)
                    })
                    .any(|(_, paragraph)| paragraph_has_native_caption_number(paragraph))
            })
}

fn paragraph_has_carried_layout_native_caption_number(paragraph: &Paragraph) -> bool {
    paragraph
        .controls
        .iter()
        .filter(|control| hwp_convert::paper::is_layout_control(control))
        .any(control_has_native_caption_number)
}

fn paragraph_has_native_caption_number(paragraph: &Paragraph) -> bool {
    paragraph
        .controls
        .iter()
        .any(control_has_native_caption_number)
}

fn control_has_native_caption_number(control: &Control) -> bool {
    match control {
        Control::Picture(picture) => picture
            .caption
            .as_ref()
            .is_some_and(caption_has_native_caption_number),
        Control::Table(table) => {
            table
                .caption
                .as_ref()
                .is_some_and(caption_has_native_caption_number)
                || table.cells.iter().any(|cell| {
                    cell.paragraphs
                        .iter()
                        .any(paragraph_has_native_caption_number)
                })
        }
        Control::Generic(generic) => {
            generic_has_native_caption_number(generic)
                || generic
                    .caption
                    .as_ref()
                    .is_some_and(caption_has_native_caption_number)
                || generic.paragraph_lists.iter().any(|list| {
                    list.paragraphs
                        .iter()
                        .any(paragraph_has_native_caption_number)
                })
        }
        Control::SectionDef(section_def) => {
            section_def_has_native_caption_number_reset(section_def)
        }
    }
}

fn caption_has_native_caption_number(caption: &hwp_model::Caption) -> bool {
    caption
        .paragraphs
        .iter()
        .any(paragraph_has_native_caption_number)
}

fn generic_has_native_caption_number(generic: &GenericControl) -> bool {
    if generic.ctrl_id != *b"atno" && generic.ctrl_id != *b"nwno" {
        return false;
    }
    generic
        .data
        .get(..4)
        .and_then(|props| <[u8; 4]>::try_from(props).ok())
        .is_some_and(|props| matches!(u32::from_le_bytes(props) & 0x0f, 3 | 4))
}

fn section_def_has_native_caption_number_reset(section_def: &hwp_model::SectionDef) -> bool {
    // HWP 5.0 §4.3.10.1, Table 123: after 18 bytes, the section definition stores
    // picture, table and equation starts as u16 values; 0 continues, nonzero resets.
    const PICTURE_START: usize = 18;
    const TABLE_START: usize = 20;
    let hwp_start = if section_def.data.is_empty() {
        false
    } else if section_def.data.len() < TABLE_START + 2 {
        true
    } else {
        [PICTURE_START, TABLE_START].into_iter().any(|offset| {
            section_def
                .data
                .get(offset..offset + 2)
                .and_then(|bytes| <[u8; 2]>::try_from(bytes).ok())
                .is_some_and(|bytes| u16::from_le_bytes(bytes) != 0)
        })
    };
    hwp_start
        || section_def
            .secpr_raw_children
            .iter()
            .any(|child| hwpx_start_num_resets_caption_numbers(child))
}

fn hwpx_start_num_resets_caption_numbers(raw_child: &str) -> bool {
    use quick_xml::events::Event;

    let mut reader = quick_xml::Reader::from_str(raw_child);
    loop {
        match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element))
                if element.local_name().as_ref() == "startNum" =>
            {
                for attribute in element.attributes().with_checks(false) {
                    let Ok(attribute) = attribute else {
                        return true;
                    };
                    if !matches!(attribute.key.local_name().as_ref(), "pic" | "tbl") {
                        continue;
                    }
                    let value = attribute.value.parse::<u16>().ok();
                    if value.is_none_or(|start| start != 0) {
                        return true;
                    }
                }
                return false;
            }
            Ok(Event::Eof) => return false,
            Err(_) if raw_child.contains("startNum") => return true,
            Err(_) => return false,
            _ => {}
        }
    }
}

fn canonicalize_image_roots(roots: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    roots
        .iter()
        .map(|root| {
            let canonical = fs::canonicalize(root).map_err(|error| {
                anyhow::anyhow!(
                    "--root 경로를 확인할 수 없습니다: {} ({error}). 존재하는 디렉터리를 지정하세요",
                    root.display()
                )
            })?;
            anyhow::ensure!(
                canonical.is_dir(),
                "--root 경로가 디렉터리가 아닙니다: {}. 존재하는 디렉터리를 지정하세요",
                root.display()
            );
            Ok(canonical)
        })
        .collect()
}

fn validate_role_styles(
    map: &PaperMap,
    path: &Path,
    front_blocks: &BTreeMap<PaperRole, String>,
) -> anyhow::Result<()> {
    let matches_exemplar =
        |role: PaperRole| front_blocks.contains_key(&role) || HEADINGS.contains(&role);
    let mut seen = BTreeMap::new();
    for (&role, proposal) in &map.roles {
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

pub(crate) fn unsupported_heading_warning(level: u16, text: &str, language: Lang) -> String {
    match language {
        Lang::En => format!(
            "Level {level} heading \"{text}\" is written as body text; paper build supports heading levels 1 to 4"
        ),
        Lang::Ko => format!(
            "{level}단계 제목 \"{text}\"은(는) 본문 텍스트로 작성합니다. paper build는 1~4단계 제목만 지원합니다"
        ),
    }
}

fn body_roles(
    fragment: &hwp_model::Document,
    map: &PaperMap,
    equation_number_paragraphs: &[usize],
) -> Vec<PaperRole> {
    let mut after_heading = false;
    fragment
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
        .collect()
}

/// The width a table at `paragraph` is fitted to: `None` when the template states no page, an
/// error when it states one whose margins and gutter leave no body or whose columns have no width.
fn column_width_at(
    map: &PaperMap,
    section: usize,
    paragraph: usize,
) -> anyhow::Result<Option<i32>> {
    let Some(section) = map.sections.iter().find(|entry| entry.section == section) else {
        return Ok(None);
    };
    let Some(page) = section.page else {
        return Ok(None);
    };
    // The page's horizontal extent follows PAGE_DEF bit 0 (landscape), as `insert_blocks` reads it.
    let body_width = hwp_cli::insert_blocks::page_body_width(&page)
        .and_then(|width| i32::try_from(width).ok())
        .filter(|width| *width > 0)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "템플릿 {}번째 구역의 본문 폭을 알 수 없습니다. 쪽 크기, 왼쪽·오른쪽 여백, 제본 여백이 유효한지 확인하세요",
                section.section + 1
            )
        })?;
    column_width_in(section, body_width, paragraph)
        .map(Some)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "템플릿 {}번째 구역의 단 폭을 알 수 없습니다. 단 개수, 단별 폭, 단 간격이 서로 맞고 본문 폭 안에 들어가는지 확인하세요",
                section.section + 1
            )
        })
}

fn column_width_in(
    section: &hwp_cli::paper_map::PaperSection,
    body_width: i32,
    paragraph: usize,
) -> Option<i32> {
    let Some(column) = section
        .columns
        .iter()
        .rfind(|column| column.paragraph <= paragraph)
    else {
        return Some(body_width);
    };
    let definition = &column.definition;
    let count = i32::from(definition.count).max(1);
    if count == 1 {
        return Some(body_width);
    }
    let width = if definition.same_width {
        // A negative gap has no meaning, as in `insert_blocks`.
        if definition.gap < 0 {
            return None;
        }
        body_width.checked_sub(definition.gap.checked_mul(count - 1)?)? / count
    } else {
        let columns = definition.placed_columns(body_width)?;
        columns.iter().map(|(_, width)| *width).min()?
    };
    (width > 0).then_some(width)
}

/// How a table met by [`TableFitter`] is fitted: not at all (a run that sizes pictures only), or to
/// a width, which is 0 in a cell without a positive inner width.
#[derive(Clone, Copy)]
enum TableFit {
    Keep,
    To(i32),
}

/// Ignore the same layout controls that `replace_imported_body` carries onto the first
/// paragraph. They take no space at an inline table's anchor.
fn is_table_only(paragraph: &Paragraph) -> bool {
    let mut content = paragraph
        .controls
        .iter()
        .filter(|control| !hwp_convert::paper::is_layout_control(control));
    matches!(content.next(), Some(Control::Table(_)))
        && content.next().is_none()
        && paragraph
            .chars
            .iter()
            .all(|ch| matches!(ch, HwpChar::ExtCtrl { .. } | HwpChar::CharCtrl(13)))
}

/// Sizes generated pictures and fits generated tables to the template column (#867).
///
/// A table wider than the column is narrowed (see [`fit_table_to_width`]); the pictures in its
/// cells then take the new cell widths. A nested table is fitted to the inside of its cell, the
/// new cell width less the cell's left and right margins (`Table::cell_margins`), and only when
/// the table holding it was narrowed: a table that already fits keeps its nested tables as they
/// are. A nested table that cannot be fitted (its cell has no positive inner width, or fewer
/// units than the nested table has columns) keeps its import widths, which its placement then
/// states, and is counted in `unfitted_nested`, which the build reports as a warning. Pictures are sized at every depth.
///
/// In `.hwpx` a narrowed table is inline, so its paragraph's left and right margins and indent
/// shift it: a paragraph that holds nothing but a narrowed table gets a copy of its paragraph
/// shape with those three values at 0 (the same shape when they already are). `.hwp` tables are
/// floating and placed relative to the column, so their paragraph shape stays.
struct TableFitter<'a> {
    format: PaperOutputFormat,
    para_shapes: &'a mut Vec<hwp_model::ParaShape>,
    unfitted_nested: usize,
}

impl TableFitter<'_> {
    /// Sizes the pictures and fits the tables of a generated body paragraph to `width`; with
    /// `fit_tables` false only pictures are sized.
    fn paragraph(
        &mut self,
        paragraph: &mut Paragraph,
        width: i32,
        fit_tables: bool,
    ) -> anyhow::Result<()> {
        let fit = if fit_tables {
            TableFit::To(width)
        } else {
            TableFit::Keep
        };
        self.walk(paragraph, width, fit, false)
    }

    fn walk(
        &mut self,
        paragraph: &mut Paragraph,
        width: i32,
        fit: TableFit,
        nested: bool,
    ) -> anyhow::Result<()> {
        let mut placed_here = false;
        for control in &mut paragraph.controls {
            match control {
                Control::Picture(picture) if picture.width.0 > 0 => {
                    let height =
                        i64::from(picture.height.0) * i64::from(width) / i64::from(picture.width.0);
                    picture.width = HwpUnit(width);
                    picture.height = HwpUnit(height.clamp(1, i64::from(i32::MAX)) as i32);
                }
                Control::Table(table) => {
                    // A grid that keeps its width keeps the width of the tables in its cells too,
                    // also when it gets its own placement.
                    let (regridded, placed) = match fit {
                        TableFit::Keep => (false, false),
                        TableFit::To(target) => {
                            let (regridded, placed) =
                                fit_generated_table(table, target, self.format);
                            if !nested && target < i32::from(table.cols) {
                                anyhow::bail!(
                                    "템플릿의 단 폭이 너무 좁아 {}열 표를 맞출 수 없습니다. 표의 열 수나 템플릿의 단 개수와 단 간격을 확인하세요",
                                    table.cols
                                );
                            }
                            // A grid of no width still needs a unit for each column.
                            let needed = grid_width(table).map(|g| g.max(i64::from(table.cols)));
                            if !regridded
                                && nested
                                && needed.is_some_and(|needed| needed > i64::from(target))
                            {
                                self.unfitted_nested += 1;
                            }
                            (regridded, placed)
                        }
                    };
                    placed_here |= regridded || placed;
                    let inner_fits: Vec<TableFit> = table
                        .cells
                        .iter()
                        .map(|cell| {
                            if !regridded {
                                // Nothing to fit to: only what the writers cannot size themselves.
                                return match fit {
                                    TableFit::To(_) => TableFit::To(i32::MAX),
                                    TableFit::Keep => TableFit::Keep,
                                };
                            }
                            let margins = table.cell_margins(cell);
                            let inner = i64::from(cell.width.0)
                                - i64::from(margins[0])
                                - i64::from(margins[1]);
                            TableFit::To(inner.clamp(0, i64::from(i32::MAX)) as i32)
                        })
                        .collect();
                    for (cell, inner) in table.cells.iter_mut().zip(inner_fits) {
                        let cell_width = cell.width.0.clamp(1, width);
                        for paragraph in &mut cell.paragraphs {
                            self.walk(paragraph, cell_width, inner, true)?;
                        }
                    }
                }
                _ => {}
            }
        }
        if placed_here && self.format == PaperOutputFormat::Hwpx && is_table_only(paragraph) {
            let mut shape = self
                .para_shapes
                .get(usize::from(paragraph.para_shape.0))
                .context("표 문단의 문단 모양을 찾을 수 없습니다")?
                .clone();
            shape.margin_left = 0;
            shape.margin_right = 0;
            shape.indent = 0;
            paragraph.para_shape = ParaShapeId(shape_id(self.para_shapes, shape)?);
        }
        Ok(())
    }
}

/// Fits `table` to `width` and returns whether its columns changed and whether it was given its own
/// placement. A table
/// whose placement the writers synthesize (no placement, no object common data) gets an explicit one
/// when it is narrowed, fills or exceeds `width` or has a column or a row of merged cells only: the writers size
/// a synthesized table's object from its single-span columns and rows, which misses one every cell of
/// which is merged, and give it a 283-unit outer margin on
/// every side, which pushes a full-width grid past the column edge. The placement carries the
/// width of the grid, fitted or not, zero left and right outer margins, and otherwise the values the writer for
/// `format` synthesizes: inline in HWPX, floating in HWP 5.0 (`0x082A2210`), page break CELL
/// with a repeated header (#868), outer top and bottom 283. Its height is that of
/// [`table_height`], so a table whose every cell spans rows still gets a positive height.
fn fit_generated_table(
    table: &mut hwp_model::Table,
    width: i32,
    format: PaperOutputFormat,
) -> (bool, bool) {
    let synthesized = table.placement.is_none() && table.common_data.is_empty();
    // The margins the writers give a synthesized table do not fit beside one that fills `width`, and
    // the writers find no width or height for a column or row without a cell of its own.
    let hidden = |count: u16, own: HashSet<u16>| (0..count).any(|at| !own.contains(&at));
    let cells = table.cells.iter();
    let needs_placement = synthesized
        && grid_width(table)
            .filter(|total| *total > 0)
            .is_some_and(|total| {
                let columns = cells.clone().filter(|cell| cell.col_span <= 1);
                let rows = cells.filter(|cell| cell.row_span <= 1);
                total > i64::from(width) - 2 * 283
                    || hidden(table.cols, columns.map(|cell| cell.col).collect())
                    || hidden(table.rows, rows.map(|cell| cell.row).collect())
            });
    let regridded = fit_table_to_width(table, width);
    if !synthesized || !(regridded || needs_placement) {
        return (regridded, false);
    }
    let width = grid_width(table)
        .and_then(|total| i32::try_from(total).ok())
        .unwrap_or(width);
    let height = table_height(table);
    let inline = format == PaperOutputFormat::Hwpx;
    table.placement = Some(hwp_model::GsoPlacement {
        treat_as_char: inline,
        flow_with_text: true,
        // PARA (2) vertically in both writers; horizontally PARA (3) in HWPX, COLUMN (2)
        // in the HWP 5.0 floating attribute 0x082A2210.
        vert_rel_to: 2,
        horz_rel_to: if inline { 3 } else { 2 },
        text_wrap: hwp_model::TextWrap::TopAndBottom,
        width,
        height,
        out_margins: [0, 0, 283, 283],
        ..Default::default()
    });
    // The writers give a synthesized table page break CELL and a repeated header when its
    // own bits are clear (#868); an explicit placement keeps the model bits, so set them.
    if table.attr & 0b111 == 0 {
        table.attr |= 0b110;
    }
    (regridded, true)
}

/// The least height of a table's grid in which every cell has its own height: each row ends below
/// the row before it and below every cell that ends there.
fn table_height(table: &hwp_model::Table) -> i32 {
    let rows = usize::from(table.rows.max(1));
    let mut cells_by_end = vec![Vec::new(); rows + 1];
    for cell in &table.cells {
        let start = usize::from(cell.row);
        let end = (start + usize::from(cell.row_span.max(1))).min(rows);
        if start < end {
            cells_by_end[end].push((start, i64::from(cell.height.0)));
        }
    }
    let mut ends = vec![0i64; rows + 1];
    for end in 1..=rows {
        let bottoms = cells_by_end[end].iter().map(|(start, h)| ends[*start] + h);
        ends[end] = bottoms.fold(ends[end - 1], i64::max);
    }
    ends[rows].min(i64::from(i32::MAX)) as i32
}

/// The column boundaries of a table from its cells: `x[0] = 0`, and each cell ties `x[col]`
/// and `x[col + span]` by its width, propagated until stable. `None` for a table with no
/// columns or cells.
fn column_edges(table: &hwp_model::Table) -> Option<Vec<Option<i64>>> {
    let columns = usize::from(table.cols);
    if columns == 0 || table.cells.is_empty() {
        return None;
    }
    let mut edges: Vec<Option<i64>> = vec![None; columns + 1];
    edges[0] = Some(0);
    loop {
        let mut changed = false;
        for cell in &table.cells {
            let (start, end) = cell_span(cell);
            if end > columns {
                continue;
            }
            let cell_width = i64::from(cell.width.0);
            match (edges[start], edges[end]) {
                (Some(left), None) => {
                    edges[end] = Some(left + cell_width);
                    changed = true;
                }
                (None, Some(right)) => {
                    edges[start] = Some(right - cell_width);
                    changed = true;
                }
                _ => {}
            }
        }
        if !changed {
            break;
        }
    }
    Some(edges)
}

fn cell_span(cell: &hwp_model::Cell) -> (usize, usize) {
    let start = usize::from(cell.col);
    (start, start + usize::from(cell.col_span.max(1)))
}

/// The total width of a table's grid, its last column boundary.
fn grid_width(table: &hwp_model::Table) -> Option<i64> {
    column_edges(table)?.last().copied().flatten()
}

/// Narrows a generated table wider than `width` to exactly `width` (#867), in proportion to its
/// column widths, and returns whether it did. Columns are scaled at their boundaries, not cell
/// by cell: every cell edge is placed on the scaled boundary, so each row adds up to `width`
/// exactly and a merged cell keeps the sum of the columns it spans. Every column keeps a
/// positive width: a boundary that rounds onto its neighbour is moved one unit, so the rows
/// still add up exactly. A width narrower than one unit per column is refused before any
/// change. A table that already fits is left alone, unless two of its boundaries coincide: then its
/// columns are set apart within its own width. Row heights are minimums and stay as they are. An
/// explicit object width (placement or common data) follows the new total.
fn fit_table_to_width(table: &mut hwp_model::Table, width: i32) -> bool {
    let columns = usize::from(table.cols);
    // A merge can hide a boundary in every row. Each logical column still needs one unit.
    if width < i32::from(table.cols) {
        return false;
    }
    let Some(edges) = column_edges(table) else {
        return false;
    };
    let Some(total) = edges[columns].filter(|total| *total >= 0) else {
        return false;
    };
    // A table that fits can still have columns the import rounded to nothing, alone or in a merge.
    let known = || {
        (0i64..)
            .zip(&edges)
            .filter_map(|(at, edge)| Some(((*edge)? - at, at)))
    };
    let separate = known().is_sorted_by(|a, b| a.0 <= b.0);
    if total <= i64::from(width) && separate {
        return false;
    }
    let target = i64::from(width).min(total.max(i64::from(table.cols)));
    let width = target as i32;
    let mut scaled: Vec<Option<i64>> = edges
        .iter()
        .map(|edge| edge.map(|x| x * target / total.max(1)))
        .collect();
    // Every boundary leaves one unit for each column before and after it, ending at `target`, so no
    // column, also one hidden in a merged cell, collapses to zero.
    {
        let mut least = 0;
        for (at, edge) in (0i64..).zip(&mut scaled) {
            if let Some(edge) = edge {
                *edge = (*edge).max(least + at);
                least = *edge - at;
            }
        }
        // The last boundary is the target itself; pull the ones before it back below it.
        scaled[columns] = Some(target);
        let mut most = target - columns as i64;
        for (at, edge) in scaled.iter_mut().enumerate().rev() {
            let at = at as i64;
            if let Some(edge) = edge {
                *edge = (*edge).min(most + at);
                most = *edge - at;
            }
        }
    }
    for cell in &mut table.cells {
        let (start, end) = cell_span(cell);
        let fitted = match (
            scaled.get(start).copied().flatten(),
            scaled.get(end).copied().flatten(),
        ) {
            (Some(left), Some(right)) => right - left,
            _ => i64::from(cell.width.0) * target / total.max(1),
        };
        cell.width = HwpUnit(fitted.clamp(1, target) as i32);
    }
    if let Some(placement) = table.placement.as_mut()
        && placement.width > 0
    {
        placement.width = width;
    }
    if let Some(bytes) = table.common_data.get_mut(12..16)
        && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) > 0
    {
        bytes.copy_from_slice(&width.to_le_bytes());
    }
    true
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
    header
        .tab_defs
        .push(hwp5::write::encode_tab_def(&definition)?);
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
            header
                .tab_defs
                .push(hwp5::write::encode_tab_def(&definition)?);
            header.tab_stops.push(definition);
        }
        return Ok(());
    }
    while header.tab_defs.len() < header.tab_stops.len() {
        header.tab_defs.push(hwp5::write::encode_tab_def(
            &header.tab_stops[header.tab_defs.len()],
        )?);
    }
    while header.tab_stops.len() < header.tab_defs.len() {
        header.tab_stops.push(hwp5::doc_info::parse_tab_def(
            &header.tab_defs[header.tab_stops.len()].data,
        ));
    }
    Ok(())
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

/// The next step for a refused `.hwpx` build (#815). The shared refusal names a remedy only for
/// a few codes; for any other code it printed only the code and a count. `.hwp` is offered only
/// for an HWP template: from an HWPX template the `.hwp` branch refuses any loss as well.
fn hwpx_refusal_next_step(
    error: anyhow::Error,
    refusing: &hwp_model::PreservationReport,
    hwp_template: bool,
) -> anyhow::Error {
    use hwp_model::PreservationCode as Code;
    let has_remedy = |code: &Code| {
        matches!(
            code,
            Code::ParagraphRangeTagUnrepresentable
                | Code::FontTypeInfoUnrepresentable
                | Code::TextWrapUnrepresentable
                | Code::LegacyContentOmitted
        )
    };
    if refusing.events.iter().all(|event| has_remedy(&event.code)) {
        return error;
    }
    let step = if hwp_template {
        "\n해결: -o <이름>.hwp로 빌드하거나, 한글에서 양식의 해당 개체를 제거해 저장한 뒤 ahwp paper inspect를 다시 실행하고 다시 빌드하세요."
    } else {
        "\n해결: 한글에서 양식의 해당 개체를 제거해 저장한 뒤 ahwp paper inspect를 다시 실행하고 다시 빌드하세요."
    };
    anyhow::anyhow!("{error}{step}")
}

#[cfg(test)]
mod tests {
    use super::{
        PaperOutputFormat, body_roles, column_width_at, ensure_right_tab_stop, fit_table_to_width,
        hwpx_refusal_next_step,
    };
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
        let roles = body_roles(&document, &map, &[]);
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

    fn refusal(code: hwp_model::PreservationCode) -> (hwp_model::PreservationReport, String) {
        let mut report = hwp_model::PreservationReport::new();
        report.record(hwp_model::PreservationEvent::new(
            code,
            hwp_model::PreservationResourceKind::Control,
            hwp_model::PreservationDisposition::Unrepresentable,
            1,
        ));
        let error = crate::commands::reject_preservation_loss("paper build", &report)
            .unwrap_err()
            .to_string();
        (report, error)
    }

    #[test]
    fn hwpx_refusal_next_step_offers_hwp_only_for_an_hwp_template() {
        use hwp_model::PreservationCode as Code;
        let (report, error) = refusal(Code::GsoShapeUnrepresentable);
        let from_hwp =
            hwpx_refusal_next_step(anyhow::anyhow!(error.clone()), &report, true).to_string();
        assert!(from_hwp.contains("-o <이름>.hwp"), "{from_hwp}");
        assert!(from_hwp.contains("ahwp paper inspect"), "{from_hwp}");
        let from_hwpx = hwpx_refusal_next_step(anyhow::anyhow!(error), &report, false).to_string();
        assert!(!from_hwpx.contains(".hwp로"), "{from_hwpx}");
        assert!(from_hwpx.contains("ahwp paper inspect"), "{from_hwpx}");

        // A code the shared refusal already has a remedy for keeps that one remedy only.
        let (report, error) = refusal(Code::ParagraphRangeTagUnrepresentable);
        let kept =
            hwpx_refusal_next_step(anyhow::anyhow!(error.clone()), &report, true).to_string();
        assert_eq!(kept, error);
        assert_eq!(kept.matches("해결:").count(), 1, "{kept}");
    }

    fn markdown_table(markdown: &str) -> hwp_model::Table {
        hwp_convert::from_markdown(markdown)
            .sections
            .into_iter()
            .flat_map(|section| section.paragraphs)
            .flat_map(|paragraph| paragraph.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .unwrap()
    }

    fn row_sums(table: &hwp_model::Table) -> Vec<i32> {
        (0..table.rows)
            .map(|row| {
                table
                    .cells
                    .iter()
                    .filter(|cell| cell.row <= row && row < cell.row + cell.row_span.max(1))
                    .map(|cell| cell.width.0)
                    .sum()
            })
            .collect()
    }

    #[test]
    fn fit_table_to_width_scales_column_boundaries_without_rounding_loss() {
        let mut table = markdown_table(
            "<table>\n<tr><td colspan=\"2\">a</td><td>b</td></tr>\n<tr><td rowspan=\"2\">c</td><td>d</td><td>e</td></tr>\n<tr><td>f</td><td>g</td></tr>\n</table>\n",
        );
        // Uneven columns, so the scaled boundaries round.
        for cell in &mut table.cells {
            cell.width = hwp_model::HwpUnit(match (cell.col, cell.col_span) {
                (0, 2) => 14_173 + 14_174,
                (0, _) => 14_173,
                (1, _) => 14_174,
                _ => 14_177,
            });
        }
        for width in [23_528, 23_527, 10_001, 1_001] {
            let mut fitted = table.clone();
            fit_table_to_width(&mut fitted, width);
            assert_eq!(row_sums(&fitted), vec![width; 3], "{width}");
            let by_text = |text: &str| {
                fitted
                    .cells
                    .iter()
                    .find(|cell| cell.paragraphs.iter().any(|p| p.own_text() == text))
                    .unwrap()
                    .width
                    .0
            };
            assert_eq!(by_text("a"), by_text("c") + by_text("d"), "{width}");
            assert_eq!(by_text("f"), by_text("d"), "{width}");
            assert_eq!(by_text("g"), by_text("e"), "{width}");
        }
    }

    #[test]
    fn fit_table_to_width_keeps_the_proportions_of_an_uneven_grid() {
        let mut table = markdown_table("| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
        for cell in &mut table.cells {
            cell.width = hwp_model::HwpUnit([30_000, 10_000, 2_520][usize::from(cell.col)]);
        }
        assert!(fit_table_to_width(&mut table, 23_528));
        for row in 0..table.rows {
            let widths: Vec<i32> = table
                .cells
                .iter()
                .filter(|cell| cell.row == row)
                .map(|cell| cell.width.0)
                .collect();
            assert_eq!(widths, vec![16_600, 5_533, 1_395], "row {row}");
        }
    }

    /// A landscape page (PAGE_DEF attr bit 0) stores the portrait width and height; its body
    /// runs along `height`, as `insert_blocks` and the renderer read it.
    #[test]
    fn column_width_at_follows_a_landscape_page() {
        let template = hwp5::read_document(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/samples/journal-template.hwp"),
        )
        .unwrap()
        .document;
        let mut map = hwp_cli::paper_map::inspect(&template, String::new());
        let entry = map
            .sections
            .iter_mut()
            .find(|entry| entry.page.is_some() && !entry.columns.is_empty())
            .expect("the template has a page and a column definition");
        let section = entry.section;
        let paragraph = entry.columns.last().unwrap().paragraph;
        let page = entry.page.as_mut().unwrap();
        assert!(page.height.0 > page.width.0, "a portrait template");
        page.attr |= 1;
        let page = *page;
        let definition = &entry.columns.last().unwrap().definition;
        assert!(definition.same_width && definition.count == 2);
        let gap = definition.gap;
        let body = page.height.0 - page.margin_left.0 - page.margin_right.0 - page.gutter.0;
        assert_eq!(
            column_width_at(&map, section, paragraph).unwrap(),
            Some((body - gap) / 2),
            "the landscape column follows the page height"
        );

        // Columns with their own widths give the narrowest one, as a proportion of the body.
        let columns = map
            .sections
            .iter_mut()
            .find(|entry| entry.section == section)
            .map(|entry| &mut entry.columns)
            .unwrap();
        let definition = &mut columns.last_mut().unwrap().definition;
        definition.same_width = false;
        definition.widths = vec![24576, 8192];
        definition.gaps = vec![0, 0];
        let width = column_width_at(&map, section, paragraph).unwrap().unwrap();
        assert!((width - body / 4).abs() <= 1, "{width} of a {body} body");

        // Columns whose gap takes the whole body have no width to fit a table to.
        let mut full = map.clone();
        let definition = &mut full
            .sections
            .iter_mut()
            .find(|entry| entry.section == section)
            .and_then(|entry| entry.columns.last_mut())
            .unwrap()
            .definition;
        definition.count = 2;
        definition.same_width = true;
        definition.gap = body;
        let error = column_width_at(&full, section, paragraph).unwrap_err();
        assert!(error.to_string().contains("단 폭"), "{error}");
        // A negative gap would make the columns wider than the body holds.
        let definition = &mut full
            .sections
            .iter_mut()
            .find(|entry| entry.section == section)
            .and_then(|entry| entry.columns.last_mut())
            .unwrap()
            .definition;
        definition.gap = -2000;
        let error = column_width_at(&full, section, paragraph).unwrap_err();
        assert!(error.to_string().contains("단 간격"), "{error}");
        // So do columns that do not state one width each.
        let definition = &mut full
            .sections
            .iter_mut()
            .find(|entry| entry.section == section)
            .and_then(|entry| entry.columns.last_mut())
            .unwrap()
            .definition;
        definition.same_width = false;
        definition.widths = vec![8192];
        definition.gaps = vec![0];
        let error = column_width_at(&full, section, paragraph).unwrap_err();
        assert!(error.to_string().contains("단별 폭"), "{error}");

        // One column is the body, whatever the definition says about equal widths.
        for (same_width, widths) in [(true, vec![]), (false, vec![]), (false, vec![8192])] {
            let definition = &mut map
                .sections
                .iter_mut()
                .find(|entry| entry.section == section)
                .and_then(|entry| entry.columns.last_mut())
                .unwrap()
                .definition;
            definition.count = 1;
            definition.same_width = same_width;
            definition.widths = widths;
            assert_eq!(
                column_width_at(&map, section, paragraph).unwrap(),
                Some(body),
                "one column, same width {same_width}"
            );
        }
    }

    /// The rule is the table's own import width, not the column: a five-column table whose
    /// header texts make it 44216 wide is narrowed even in a 42520 column.
    #[test]
    fn fit_table_to_width_narrows_a_table_wider_than_a_default_width_column() {
        let mut table = markdown_table(
            "| A | B | C | TWENTY_CHARACTERS_XX | MW |\n| --- | --- | --- | --- | --- |\n| 1 | 2 | 3 | 4 | 5 |\n",
        );
        let before = row_sums(&table)[0];
        assert!(before > 42_520, "import width {before}");
        assert!(fit_table_to_width(&mut table, 42_520));
        assert_eq!(row_sums(&table), vec![42_520; usize::from(table.rows)]);
        assert!(table.cells.iter().all(|cell| cell.width.0 > 0));
    }

    /// A width with fewer units than the table has columns is refused before any change.
    #[test]
    fn fit_table_to_width_refuses_a_width_below_one_unit_per_column() {
        let table = markdown_table("| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n");
        let mut fitted = table.clone();
        assert!(!fit_table_to_width(&mut fitted, 2));
        assert_eq!(fitted, table);
    }

    #[test]
    fn fit_table_to_width_leaves_a_table_that_fits() {
        let table = markdown_table("| a | b |\n| --- | --- |\n| 1 | 2 |\n");
        let total = row_sums(&table)[0];
        for width in [total, total + 1, 60_000] {
            let mut fitted = table.clone();
            fit_table_to_width(&mut fitted, width);
            assert_eq!(fitted, table, "{width}");
        }
    }

    #[test]
    fn fit_table_to_width_keeps_an_explicit_object_width_equal_to_the_total() {
        let mut table = markdown_table("| a | b |\n| --- | --- |\n| 1 | 2 |\n");
        let total = row_sums(&table)[0];
        table.placement = Some(hwp_model::GsoPlacement {
            width: total,
            ..Default::default()
        });
        // Object common attributes: attribute, vertical offset, horizontal offset, width, height.
        let mut common = vec![0u8; 24];
        common[12..16].copy_from_slice(&total.to_le_bytes());
        table.common_data = common;
        fit_table_to_width(&mut table, 20_000);
        assert_eq!(table.placement.as_ref().unwrap().width, 20_000);
        assert_eq!(
            i32::from_le_bytes(table.common_data[12..16].try_into().unwrap()),
            20_000
        );
        assert_eq!(row_sums(&table), vec![20_000; 2]);
    }

    /// Fits `paragraph` to `width` as the build does, for `.hwp` output (no paragraph shapes).
    fn size_pictures(
        paragraph: &mut hwp_model::Paragraph,
        width: i32,
        format: PaperOutputFormat,
        fit_tables: bool,
    ) {
        let mut shapes = Vec::new();
        super::TableFitter {
            format,
            para_shapes: &mut shapes,
            unfitted_nested: 0,
        }
        .paragraph(paragraph, width, fit_tables)
        .unwrap();
    }

    /// The writers put 283 units beside a table without a placement. One that fills the width needs
    /// its own placement, or its right edge leaves the body; a narrower one keeps the default.
    #[test]
    fn a_table_that_fills_the_width_gets_its_own_placement() {
        let document = hwp_convert::from_markdown("| A | B |\n| --- | --- |\n| 1 | 2 |\n");
        let table = (document.sections[0].paragraphs.iter())
            .flat_map(|paragraph| &paragraph.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("a table");
        let total = super::grid_width(table).expect("a grid") as i32;
        for (room, placed) in [(0, true), (565, true), (566, false)] {
            let mut fitted = table.clone();
            let done =
                super::fit_generated_table(&mut fitted, total + room, PaperOutputFormat::Hwpx);
            assert_eq!(done, (false, placed), "{room} units of room");
            assert_eq!(
                fitted
                    .placement
                    .as_ref()
                    .map(|placement| (placement.width, placement.out_margins)),
                placed.then_some((total, [0, 0, 283, 283])),
                "{room} units of room"
            );
            assert_eq!(super::grid_width(&fitted), Some(i64::from(total)));
        }
        // The writers add up the cells of one column for the width of the object. Two cells over three
        // columns each and three over two leave no such cell.
        let document = hwp_convert::from_markdown(
            "<table>\n<tr><td colspan=\"3\">A</td><td colspan=\"3\">B</td></tr>\n<tr><td colspan=\"2\">C</td><td colspan=\"2\">D</td><td colspan=\"2\">E</td></tr>\n</table>\n",
        );
        let mut merged = (document.sections[0].paragraphs.iter())
            .flat_map(|paragraph| &paragraph.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table.clone()),
                _ => None,
            })
            .expect("a table");
        let total = super::grid_width(&merged).expect("a grid") as i32;
        let done = super::fit_generated_table(&mut merged, total + 5000, PaperOutputFormat::Hwp);
        assert_eq!(done, (false, true));
        assert_eq!(merged.placement.expect("placement").width, total);
    }

    /// The table in the cell of a table that keeps its width keeps its own too, and states it where
    /// the writers find no cell of one column to add up.
    #[test]
    fn a_nested_table_of_merged_cells_in_a_kept_table_states_its_width() {
        let mut document = hwp_convert::from_markdown(
            "<table><tr><td><table>\n<tr><td colspan=\"3\">A</td><td colspan=\"3\">B</td></tr>\n<tr><td colspan=\"2\">C</td><td colspan=\"2\">D</td><td colspan=\"2\">E</td></tr>\n</table></td></tr></table>\n",
        );
        let paragraph = &mut document.sections[0].paragraphs[0];
        let nested = |paragraph: &hwp_model::Paragraph| {
            let tables = |paragraph: &hwp_model::Paragraph| {
                let found = paragraph.controls.iter().find_map(|control| match control {
                    hwp_model::Control::Table(table) => Some(table.clone()),
                    _ => None,
                });
                found.expect("a table")
            };
            let outer = tables(paragraph);
            let holds = |paragraph: &&hwp_model::Paragraph| !paragraph.controls.is_empty();
            tables(
                outer.cells[0]
                    .paragraphs
                    .iter()
                    .find(holds)
                    .expect("a host"),
            )
        };
        let before = nested(paragraph);
        let total = super::grid_width(&before).expect("a grid") as i32;
        size_pictures(paragraph, 60_000, PaperOutputFormat::Hwp, true);
        let after = nested(paragraph);
        assert_eq!(super::grid_width(&after), Some(i64::from(total)));
        assert_eq!(after.placement.expect("placement").width, total);
    }

    /// Two cells that span a shared row leave its height once: rows 1 to 3 and rows 3 to 4.
    #[test]
    fn overlapping_row_spans_count_a_shared_row_once() {
        let mut document = hwp_convert::from_markdown(
            "| A | B |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n| 5 | 6 |\n",
        );
        let table = (document.sections[0].paragraphs.iter_mut())
            .flat_map(|paragraph| &mut paragraph.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("a table");
        for (left, right) in [(0, 1), (1, 0)] {
            let mut merged = table.clone();
            let at = |cell: &hwp_model::Cell, row, col| (cell.row, cell.col) == (row, col);
            merged
                .cells
                .retain(|cell| !at(cell, 1, left) && !at(cell, 2, left) && !at(cell, 3, right));
            for cell in &mut merged.cells {
                cell.row_span = if at(cell, 0, left) {
                    3
                } else if at(cell, 2, right) {
                    2
                } else {
                    1
                };
                cell.height.0 = 1700 * i32::from(cell.row_span);
            }
            assert_eq!(super::table_height(&merged), 6800);
        }
    }

    /// The import can round a column to nothing. It is set apart also when the table already fits.
    #[test]
    fn a_table_that_fits_keeps_every_column_positive() {
        let mut document = hwp_convert::from_markdown("| A | B | C |\n| --- | --- | --- |\n");
        let table = (document.sections[0].paragraphs.iter_mut())
            .flat_map(|paragraph| &mut paragraph.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("a table");
        for (cell, width) in table.cells.iter_mut().zip([20_000, 10_000, 0]) {
            cell.width.0 = width;
        }
        assert!(fit_table_to_width(table, 45_000));
        let widths: Vec<_> = table.cells.iter().map(|cell| cell.width.0).collect();
        assert_eq!(widths, [20_000, 9_999, 1]);
        assert!(!fit_table_to_width(table, 45_000), "it is left alone now");
        // A merged cell keeps one unit for each column it hides.
        table.cells.pop();
        table.cells[0].col_span = 2;
        table.cells[1].col = 2;
        (table.cells[0].width.0, table.cells[1].width.0) = (1, 20_000);
        assert!(fit_table_to_width(table, 45_000));
        let widths: Vec<_> = table.cells.iter().map(|cell| cell.width.0).collect();
        assert_eq!(widths, [2, 19_999]);
    }

    /// A column narrower than one unit per table column cannot hold the table, so the build stops
    /// instead of leaving the table as wide as it was.
    #[test]
    fn a_body_table_with_more_columns_than_the_width_has_units_is_refused() {
        let document = hwp_convert::from_markdown("| A | B |\n| --- | --- |\n| 1 | 2 |\n");
        let mut shapes = Vec::new();
        let mut fit = |width| {
            let mut paragraphs = document.sections[0].paragraphs.clone();
            let mut fitter = super::TableFitter {
                format: PaperOutputFormat::Hwpx,
                para_shapes: &mut shapes,
                unfitted_nested: 0,
            };
            fitter.para_shapes.clone_from(&document.header.para_shapes);
            paragraphs
                .iter_mut()
                .try_for_each(|paragraph| fitter.paragraph(paragraph, width, true))
        };
        let error = fit(1).unwrap_err();
        assert!(error.to_string().contains("2열 표"), "{error}");
        fit(2).unwrap();
        // A cell that spans more columns than its table has units is imported without a width.
        let document = hwp_convert::from_markdown(
            "<table>\n<tr><td colspan=\"42521\">A</td></tr>\n</table>\n",
        );
        let mut paragraph = document.sections[0]
            .paragraphs
            .iter()
            .find(|paragraph| !paragraph.controls.is_empty() && super::is_table_only(paragraph))
            .expect("the table")
            .clone();
        let mut fitter = super::TableFitter {
            format: PaperOutputFormat::Hwpx,
            para_shapes: &mut shapes,
            unfitted_nested: 0,
        };
        let error = fitter.paragraph(&mut paragraph, 23_528, true).unwrap_err();
        assert!(error.to_string().contains("42521열 표"), "{error}");
        // In the cell of another table it stays and is counted for the warning.
        let mut outer = paragraph.clone();
        for control in &mut outer.controls {
            if let hwp_model::Control::Table(table) = control {
                (table.cols, table.cells[0].col_span, table.cells[0].width.0) = (1, 1, 30_000);
                table.cells[0].paragraphs = vec![paragraph.clone()];
            }
        }
        fitter.paragraph(&mut outer, 23_528, true).unwrap();
        assert_eq!(fitter.unfitted_nested, 1);
        // With room for one unit per column it gets them.
        fitter.paragraph(&mut paragraph, 45_354, true).unwrap();
        let table = (paragraph.controls.iter())
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("the table");
        let width = table.placement.as_ref().map(|placement| placement.width);
        assert_eq!((table.cells[0].width.0, width), (42_521, Some(42_521)));
    }

    /// An explicit cell margin other than the 510 default: the nested table fits the inside of
    /// its cell by that cell's own left and right margins.
    #[test]
    fn size_pictures_fits_a_nested_table_inside_a_cell_with_explicit_margins() {
        let mut document = hwp_convert::from_markdown(
            "<table>\n<tr><td>outer<table><tr><td>in_a</td><td>in_b</td></tr></table></td><td>right</td></tr>\n</table>\n",
        );
        let paragraph = document.sections[0]
            .paragraphs
            .iter_mut()
            .find(|paragraph| {
                paragraph
                    .controls
                    .iter()
                    .any(|control| matches!(control, hwp_model::Control::Table(_)))
            })
            .unwrap();
        for control in &mut paragraph.controls {
            if let hwp_model::Control::Table(outer) = control {
                for cell in &mut outer.cells {
                    cell.list_attr |= hwp_model::Cell::OWN_MARGIN;
                    cell.margins = [300, 900, 141, 141];
                }
            }
        }
        size_pictures(paragraph, 20_000, PaperOutputFormat::Hwp, true);
        let outer = paragraph
            .controls
            .iter()
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .unwrap();
        let (cell, nested) = outer
            .cells
            .iter()
            .find_map(|cell| {
                cell.paragraphs
                    .iter()
                    .flat_map(|paragraph| &paragraph.controls)
                    .find_map(|control| match control {
                        hwp_model::Control::Table(table) => Some((cell, table)),
                        _ => None,
                    })
            })
            .unwrap();
        let inner = cell.width.0 - 300 - 900;
        assert_eq!(
            row_sums(nested),
            vec![inner; usize::from(nested.rows)],
            "the nested table fits inside its cell (margins 300 and 900)"
        );
        assert_eq!(
            nested.placement.as_ref().map(|placement| placement.width),
            Some(inner),
            "nested object width"
        );
    }

    #[test]
    fn size_pictures_fits_a_nested_table_inside_its_cell() {
        let mut document = hwp_convert::from_markdown(
            "<table>\n<tr><td>outer<table><tr><td>in_a</td><td>in_b</td></tr></table></td><td>right</td></tr>\n</table>\n",
        );
        let paragraph = document.sections[0]
            .paragraphs
            .iter_mut()
            .find(|paragraph| {
                paragraph
                    .controls
                    .iter()
                    .any(|control| matches!(control, hwp_model::Control::Table(_)))
            })
            .unwrap();
        let nested_before = |paragraph: &hwp_model::Paragraph| {
            paragraph
                .controls
                .iter()
                .find_map(|control| match control {
                    hwp_model::Control::Table(table) => Some(table),
                    _ => None,
                })
                .and_then(|outer| {
                    outer.cells.iter().find_map(|cell| {
                        cell.paragraphs
                            .iter()
                            .flat_map(|paragraph| &paragraph.controls)
                            .find_map(|control| match control {
                                hwp_model::Control::Table(table) => Some(row_sums(table)[0]),
                                _ => None,
                            })
                    })
                })
                .expect("the HTML import keeps the nested table")
        };
        let before = nested_before(paragraph);
        size_pictures(paragraph, 20_000, PaperOutputFormat::Hwp, true);
        let outer = paragraph
            .controls
            .iter()
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .unwrap();
        assert_eq!(row_sums(outer), vec![20_000; usize::from(outer.rows)]);
        let (cell, nested) = outer
            .cells
            .iter()
            .find_map(|cell| {
                cell.paragraphs
                    .iter()
                    .flat_map(|paragraph| &paragraph.controls)
                    .find_map(|control| match control {
                        hwp_model::Control::Table(table) => Some((cell, table)),
                        _ => None,
                    })
            })
            .expect("the HTML import keeps the nested table");
        let nested_total = row_sums(nested)[0];
        assert!(
            before > cell.width.0,
            "the nested table must start wider than its cell"
        );
        let margins = outer.cell_margins(cell);
        let inner = cell.width.0 - i32::from(margins[0]) - i32::from(margins[1]);
        assert_eq!(nested_total, inner, "the nested table fits inside its cell");
        assert_eq!(
            row_sums(nested),
            vec![nested_total; usize::from(nested.rows)]
        );
    }
}
