//! Validate DocumentSpec v1/v2 and compose a native HWP or HWPX document.

use std::io::Read as _;
use std::path::Path;

use anyhow::Context as _;
use hwp_cli::cli::SpecFormatArg;
use hwp_cli::document_spec::{self, ComposeReport, DocumentSpec, MAX_SPEC_BYTES, SpecInputFormat};
use hwp_cli::document_spec_v2::{self, ComposeReportV2};

#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum ComposeReportOutput {
    V1(ComposeReport),
    V2(ComposeReportV2),
}

impl ComposeReportOutput {
    fn counts(&self) -> (usize, usize, usize, usize) {
        match self {
            Self::V1(report) => (
                report.sections,
                report.paragraphs,
                report.tables,
                report.images,
            ),
            Self::V2(report) => (
                report.sections,
                report.paragraphs,
                report.tables,
                report.images,
            ),
        }
    }

    fn warnings(&self) -> &[String] {
        match self {
            Self::V1(report) => &report.warnings,
            Self::V2(report) => &report.warnings,
        }
    }

    #[cfg(test)]
    fn dry_run(&self) -> bool {
        match self {
            Self::V1(report) => report.dry_run,
            Self::V2(report) => report.dry_run,
        }
    }
}

pub fn run(
    spec_path: &Path,
    output: &Path,
    format: Option<SpecFormatArg>,
    dry_run: bool,
    print_report: bool,
    allow_visual_fallback: bool,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    let input = read_bounded(spec_path)?;
    let format = format
        .map(spec_format)
        .map(Ok)
        .unwrap_or_else(|| document_spec::infer_input_format(spec_path))
        .map_err(compose_error)?;
    let base_dir = hwp_cli::asset_snapshot::parent_dir(spec_path);
    let report = execute_text_with_source(
        &input,
        format,
        base_dir,
        output,
        dry_run,
        allow_visual_fallback,
        Some(spec_path),
        &[],
    )?;

    if print_report || dry_run {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        use hwp_cli::i18n::{Lang, ReportLabel as Label};
        for warning in report.warnings() {
            policy.warning(Label::DocumentWrite, warning);
        }
        let (sections, paragraphs, tables, images) = report.counts();
        let counts = match policy.language() {
            Lang::En => format!(
                "sections {sections}, paragraphs {paragraphs}, tables {tables}, images {images}"
            ),
            Lang::Ko => format!("구역 {sections}, 문단 {paragraphs}, 표 {tables}, 이미지 {images}"),
        };
        let label = Label::ComposedDocument.text(policy.language());
        policy.confirmation(&format!("{label}: {} ({counts})", output.display()))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn execute_text_with_source(
    input: &str,
    format: SpecInputFormat,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    allow_visual_fallback: bool,
    source_path: Option<&Path>,
    roots: &[std::path::PathBuf],
) -> anyhow::Result<ComposeReportOutput> {
    execute_text_with_source_and_fonts(
        input,
        format,
        base_dir,
        output,
        dry_run,
        allow_visual_fallback,
        source_path,
        None,
        roots,
    )
}

/// With isolated font files, the writer and preview never load system fonts.
/// When `roots` is non-empty, spec assets are restricted below those roots (MCP sandbox).
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_text_with_source_and_fonts(
    input: &str,
    format: SpecInputFormat,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    allow_visual_fallback: bool,
    source_path: Option<&Path>,
    font_files: Option<&[std::path::PathBuf]>,
    roots: &[std::path::PathBuf],
) -> anyhow::Result<ComposeReportOutput> {
    if matches!(spec_version(input, format).as_deref(), Some("2.0" | "2.1")) {
        if allow_visual_fallback {
            return Err(compose_error(document_spec::ComposeError::Validation {
                issues: vec![document_spec::SpecIssue {
                    code: "policy_conflict".to_string(),
                    path: "$.policy".to_string(),
                    message: "--allow-visual-fallback is deprecated and cannot override DocumentSpec v2 target policies".to_string(),
                    measured_tenths_mm: None,
                }],
            }));
        }
        let spec = document_spec_v2::parse_spec_v2(input, format).map_err(compose_error)?;
        execute_spec_v2_with_source(
            &spec,
            base_dir,
            output,
            dry_run,
            source_path,
            font_files,
            roots,
        )
        .map(ComposeReportOutput::V2)
    } else {
        let spec = document_spec::parse_spec(input, format).map_err(compose_error)?;
        execute_spec_with_source_and_fonts(
            &spec,
            base_dir,
            output,
            dry_run,
            allow_visual_fallback,
            source_path,
            font_files,
            roots,
        )
        .map(ComposeReportOutput::V1)
    }
}

fn spec_version(input: &str, format: SpecInputFormat) -> Option<String> {
    match format {
        SpecInputFormat::Json => serde_json::from_str::<serde_json::Value>(input)
            .ok()?
            .get("version")?
            .as_str()
            .map(str::to_string),
        // A YAML tag has no JSON form: read the tree that keeps tags, and look through them.
        SpecInputFormat::Yaml => serde_yaml::from_str::<serde_yaml::Value>(input)
            .ok()?
            .get("version")?
            .as_str()
            .map(str::to_string),
    }
}

fn compose_fonts(
    font_files: Option<&[std::path::PathBuf]>,
) -> anyhow::Result<hwp_render::FontStore> {
    let store = if let Some(files) = font_files {
        let mut store = hwp_render::FontStore::new_isolated();
        for file in files {
            store.load_file(file).with_context(|| {
                format!("레이아웃 글꼴 파일을 읽을 수 없습니다: {}", file.display())
            })?;
        }
        store
    } else {
        let mut store = hwp_render::FontStore::new();
        let dirs = crate::commands::convert::resolve_font_dirs(Vec::new());
        crate::commands::convert::load_synthesis_dirs(&mut store, &dirs);
        store
    };
    Ok(store)
}

/// Check before staging and in dry runs. Use the same isolated files or
/// synthesis directories as the writer, and disclose uncertain font metrics.
fn check_layout(
    document: &hwp_model::Document,
    sources: &document_spec::BodySources,
    font_files: Option<&[std::path::PathBuf]>,
    warnings: &mut Vec<String>,
) -> anyhow::Result<()> {
    let mut chart_fonts = hwp_render::ChartFonts::new(font_files);
    for (section, body) in document.sections.iter().enumerate() {
        let mut pending = vec![body.paragraphs.as_slice()];
        let mut chart_index = 0;
        while let Some(paragraphs) = pending.pop() {
            for ctrl in paragraphs.iter().flat_map(|p| &p.controls) {
                pending.extend(hwp_model::memo::nested_paragraph_lists(ctrl));
                let hwp_model::Control::Generic(g) = ctrl else {
                    continue;
                };
                let Some(chart) = &g.chart else { continue };
                chart_index += 1;
                if let Some(data) = &chart.data
                    && !hwp_render::chart_labels_fit(
                        document,
                        data,
                        chart.placement.width as f32 * 25.4 / 7200.,
                        chart.placement.height as f32 * 25.4 / 7200.,
                        &mut chart_fonts,
                    )
                {
                    warnings.push(format!(
                        "chart_label_fit: sections[{section}], chart {chart_index}"
                    ));
                }
            }
        }
    }
    let keeps = hwp_render::layout::has_body_keeps(document);
    if !keeps && !hwp_render::layout::has_column_captions(document) {
        return Ok(());
    }
    let mut store = compose_fonts(font_files)?;
    let wrapped = hwp_render::layout::wrapped_column_caption(document, &mut store);
    let overflow = hwp_render::layout::oversized_keep_group(document, &mut store);
    let fonts = store.issues.finish().font_coverage();
    let fallback = if !fonts.substitution_free() {
        "지정된 글꼴이 없어 대체 글꼴로 측정했습니다. 문서의 글꼴을 제공하고 다시 확인하세요."
    } else {
        ""
    };
    if let Some(caption) = wrapped {
        let (code, message) = if caption.measured {
            (
                "column_caption_wraps",
                format!(
                    "다단 구역의 표 캡션이 단 너비에서 한 줄을 넘습니다. caption.text를 줄이거나 표를 더 넓은 단 또는 한 단 구역으로 옮기세요. {fallback}"
                ),
            )
        } else {
            // A caller that supplies the fonts does not read HWP_FONT_DIR.
            let remedy = if font_files.is_some() {
                "문서가 쓰는 글꼴 파일을 글꼴 목록에 더하세요."
            } else {
                "HWP_FONT_DIR에 글꼴 폴더를 지정하거나 글꼴을 설치한 뒤 다시 실행하세요."
            };
            (
                "column_caption_unmeasured",
                format!(
                    "글꼴을 찾지 못해 다단 구역의 표 캡션이 한 줄에 들어가는지 확인할 수 없습니다. {remedy}"
                ),
            )
        };
        return Err(compose_error(document_spec::ComposeError::Validation {
            issues: vec![document_spec::SpecIssue {
                code: code.into(),
                path: sources.caption_path(caption),
                message,
                measured_tenths_mm: None,
            }],
        }));
    }
    if let Some((section, paragraph)) = overflow {
        return Err(compose_error(document_spec::ComposeError::Validation {
            issues: vec![document_spec::SpecIssue {
                code: "keep_group_too_tall".into(),
                path: format!("$.sections[{section}].paragraphs[{paragraph}]"),
                message: format!(
                    "함께 배치할 내용이 한 쪽의 본문 영역보다 큽니다. keep_with_next 또는 keep_lines를 해제하거나 묶음을 나누세요. {fallback}"
                ),
                measured_tenths_mm: None,
            }],
        }));
    }
    if !fallback.is_empty() {
        let check = if keeps {
            "keep_layout"
        } else {
            "column_caption"
        };
        warnings.push(format!("{check}: {fallback}"));
    }
    Ok(())
}

fn execute_spec_v2_with_source(
    spec: &document_spec_v2::DocumentSpecV2,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    source_path: Option<&Path>,
    font_files: Option<&[std::path::PathBuf]>,
    roots: &[std::path::PathBuf],
) -> anyhow::Result<ComposeReportV2> {
    let write_hwp = output_kind(output)?;
    let compiled = document_spec_v2::compile_spec_v2_with_fonts(
        spec, base_dir, output, dry_run, roots, font_files,
    )
    .map_err(compose_error)?;
    let mut report = compiled.report;
    check_layout(
        &compiled.document,
        &compiled.body_sources,
        font_files,
        &mut report.warnings,
    )?;
    if dry_run {
        return Ok(report);
    }
    let mut document = compiled.document;
    let mut toc_warnings = Vec::new();
    if spec.report_blocks.toc {
        match hwp_convert::report_blocks::insert_toc(&mut document) {
            Some(plan) => {
                // The CLI lays out from HWP_FONT_DIR like `render`; hermetic font files (MCP)
                // lay out from exactly those files with no system fallback.
                let font_dirs: Vec<std::path::PathBuf> = if font_files.is_some() {
                    Vec::new()
                } else {
                    crate::commands::convert::resolve_font_dirs(Vec::new())
                };
                let layout = hwp_cli::toc::TocLayout {
                    fonts: match font_files {
                        Some(files) => hwp_cli::toc::TocFonts::Isolated(files),
                        None => hwp_cli::toc::TocFonts::Dirs(&font_dirs),
                    },
                    switch: "report_blocks.toc",
                };
                // Measure each candidate with exactly the writer that publishes `document`
                // below (`compose_writer`), so the layout runs on what the output re-reads as
                // and the published input is the same document as without the TOC.
                let filled = hwp_cli::toc::backfill(&mut document, &plan, &layout, |doc| {
                    crate::commands::new::published_round_trip(
                        doc,
                        write_hwp,
                        "compose",
                        "report_blocks.toc",
                        |d, p| compose_writer(d, p, write_hwp, font_files),
                    )
                })?;
                if filled.font_fallbacks > 0 {
                    let remedy = if font_files.is_some() {
                        "문서가 쓰는 글꼴 파일을 글꼴 목록에 더하세요"
                    } else {
                        "HWP_FONT_DIR로 문서 글꼴을 지정하세요"
                    };
                    toc_warnings.push(format!(
                        "report_blocks.toc: 레이아웃 글꼴 {}건을 대체 글꼴로 맞췄습니다. 한글의 쪽 나눔과 다를 수 있으니 {remedy}",
                        filled.font_fallbacks
                    ));
                }
            }
            None => toc_warnings.push(
                "report_blocks.toc: 목차에 넣을 개요 2·개요 3 제목이 첫 구역에 없어(또는 65535개를 넘어) 목차를 만들지 않았습니다. 해결: 제목 문단의 스타일을 개요 2·개요 3으로 지정하세요"
                    .to_string(),
            ),
        }
    }
    let document = document;
    let writer_report = crate::commands::output::write_validated(
        crate::commands::output::Emitted::hwpx_if(!write_hwp),
        output,
        source_path,
        |staged| compose_writer(&document, staged, write_hwp, font_files),
        |staged, writer_report| {
            crate::commands::reject_preservation_loss("compose", &writer_report.preservation)?;
            if font_files.is_some() {
                crate::commands::edit::verify_document_quiet(staged, &document)
            } else {
                crate::commands::edit::verify_document(staged, &document)
            }
            .context("합성 문서 의미 검증 실패")
        },
    )?;
    report.warnings.extend(writer_report.warnings);
    report.warnings.extend(toc_warnings);
    Ok(report)
}

fn has_tabs(paragraphs: &[hwp_model::Paragraph]) -> bool {
    paragraphs.iter().any(|p| {
        p.chars.iter().any(|ch| {
            matches!(
                ch,
                hwp_model::HwpChar::InlineCtrl {
                    code: hwp_model::ctrl_char::TAB,
                    ..
                }
            )
        }) || p
            .controls
            .iter()
            .flat_map(hwp_model::memo::nested_paragraph_lists)
            .any(has_tabs)
    })
}

/// Use the same resolved inline controls as HWP5 (#902), including aligned
/// fields and nested lists. Restore the original caches because HWPX always
/// emits any line segments present in cells and text boxes. Report font
/// substitutions and layout limits that can affect the chosen stop.
fn write_measured_hwpx_tabs(
    document: &hwp_model::Document,
    staged: &Path,
    mut fonts: hwp_render::FontStore,
    mut issues: hwp_render::RenderIssueAccumulator,
) -> anyhow::Result<hwp_model::WriteReport> {
    fn restore(original: &[hwp_model::Paragraph], measured: &mut [hwp_model::Paragraph]) {
        for (source, target) in original.iter().zip(measured) {
            target.line_segs.clone_from(&source.line_segs);
            let before = source
                .controls
                .iter()
                .flat_map(hwp_model::memo::nested_paragraph_lists);
            let after = target
                .controls
                .iter_mut()
                .flat_map(hwp_model::memo::nested_paragraph_lists_mut);
            for (old, new) in before.zip(after) {
                restore(old, new);
            }
        }
    }

    let mut measured = document.clone();
    hwp_render::lineseg::synthesize_linesegs(&mut measured, &mut fonts, &mut issues);
    issues.absorb(fonts.issues.finish());
    for (old, new) in document.sections.iter().zip(&mut measured.sections) {
        restore(&old.paragraphs, &mut new.paragraphs);
    }
    let mut report = hwpx::write_document_with_report(&measured, staged)?;
    report
        .warnings
        .extend(super::convert::render_issue_messages(&issues.finish()));
    Ok(report)
}

/// The writer used by both compose versions; the `report_blocks.toc` layout pass
/// measures candidates through this same function.
fn compose_writer(
    document: &hwp_model::Document,
    staged: &Path,
    write_hwp: bool,
    font_files: Option<&[std::path::PathBuf]>,
) -> anyhow::Result<hwp_model::WriteReport> {
    if write_hwp {
        match font_files {
            Some(files) => {
                crate::commands::convert::write_hwp_structural_isolated(document, staged, files)
            }
            None => crate::commands::convert::write_hwp_structural(document, staged),
        }
    } else if document
        .header
        .tab_stops
        .iter()
        .any(|def| !def.items.is_empty())
        && document
            .sections
            .iter()
            .any(|section| has_tabs(&section.paragraphs))
    {
        write_measured_hwpx_tabs(
            document,
            staged,
            compose_fonts(font_files)?,
            hwp_render::RenderIssueAccumulator::new(),
        )
    } else {
        Ok(hwpx::write_document_with_report(document, staged)?)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_spec_with_source_and_fonts(
    spec: &DocumentSpec,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    allow_visual_fallback: bool,
    source_path: Option<&Path>,
    font_files: Option<&[std::path::PathBuf]>,
    roots: &[std::path::PathBuf],
) -> anyhow::Result<ComposeReport> {
    let write_hwp = output_kind(output)?;
    let compiled = document_spec::compile_spec(
        spec,
        base_dir,
        output,
        dry_run,
        allow_visual_fallback,
        roots,
    )
    .map_err(compose_error)?;
    let mut report = compiled.report;
    check_layout(
        &compiled.document,
        &compiled.body_sources,
        font_files,
        &mut report.warnings,
    )?;
    if dry_run {
        return Ok(report);
    }

    let document = compiled.document;
    let writer_report = crate::commands::output::write_validated(
        crate::commands::output::Emitted::hwpx_if(!write_hwp),
        output,
        source_path,
        |staged| compose_writer(&document, staged, write_hwp, font_files),
        |staged, writer_report| {
            crate::commands::reject_preservation_loss("compose", &writer_report.preservation)?;
            if font_files.is_some() {
                crate::commands::edit::verify_document_quiet(staged, &document)
            } else {
                crate::commands::edit::verify_document(staged, &document)
            }
            .context("합성 문서 의미 검증 실패")
        },
    )?;
    report.warnings.extend(writer_report.warnings);
    Ok(report)
}

pub fn read_bounded(path: &Path) -> anyhow::Result<String> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("DocumentSpec를 열 수 없습니다: {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take((MAX_SPEC_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .with_context(|| format!("DocumentSpec를 읽을 수 없습니다: {}", path.display()))?;
    if bytes.len() > MAX_SPEC_BYTES {
        anyhow::bail!(
            "DocumentSpec가 최대 {} bytes를 초과합니다: {}",
            MAX_SPEC_BYTES,
            path.display()
        );
    }
    String::from_utf8(bytes)
        .with_context(|| format!("DocumentSpec는 UTF-8이어야 합니다: {}", path.display()))
}

fn output_kind(output: &Path) -> anyhow::Result<bool> {
    match output
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("hwp") => Ok(true),
        Some("hwpx") => Ok(false),
        Some(other) => anyhow::bail!(
            "지원하지 않는 출력 확장자입니다: .{other} (`ahwp compose`는 .hwp 또는 .hwpx만 지원합니다)"
        ),
        None => anyhow::bail!(
            "출력 파일에 확장자가 없습니다: {} (`ahwp compose`는 .hwp 또는 .hwpx만 지원합니다)",
            output.display()
        ),
    }
}

fn spec_format(format: SpecFormatArg) -> SpecInputFormat {
    match format {
        SpecFormatArg::Json => SpecInputFormat::Json,
        SpecFormatArg::Yaml => SpecInputFormat::Yaml,
    }
}

fn compose_error(error: document_spec::ComposeError) -> anyhow::Error {
    let envelope = serde_json::json!({
        "error": "document_spec",
        "issues": error.issues(),
    });
    anyhow::anyhow!(
        "{}",
        serde_json::to_string_pretty(&envelope).unwrap_or_else(|_| error.to_string())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without a font, a caption shapes to one empty line whatever its text, so a multi-column
    /// section refuses it instead of taking it as one line (#881).
    #[test]
    fn a_column_caption_without_a_font_is_refused_as_unmeasured() {
        let input = |count: u32, text: &str| {
            let cell = serde_json::json!({"type":"paragraph","runs":[{"type":"text","text":"1"}]});
            serde_json::json!({"version":"1.0","sections":[{"columns":{"count":count},"blocks":[
                {"type":"table","columns":[{"width_mm":40}],"caption":{"text":text},
                 "rows":[{"cells":[{"blocks":[cell]}]}]}
            ]}]})
            .to_string()
        };
        let long = "Caption ".repeat(25);
        for extension in ["hwpx", "hwp"] {
            let output = std::env::temp_dir().join(format!(
                "ahwp-caption-font-{}.{extension}",
                std::process::id()
            ));
            let run = |input: &str, dry_run: bool| {
                let result = execute_text_with_source_and_fonts(
                    input,
                    SpecInputFormat::Json,
                    Path::new("."),
                    &output,
                    dry_run,
                    false,
                    None,
                    Some(&[]),
                    &[],
                );
                let written = output.exists();
                let _ = std::fs::remove_file(&output);
                (
                    result.map(|_| ()).map_err(|error| format!("{error:#}")),
                    written,
                )
            };
            for dry_run in [true, false] {
                for text in ["Table 1", long.trim()] {
                    let (result, written) = run(&input(2, text), dry_run);
                    let error = result.unwrap_err();
                    for expected in [
                        "column_caption_unmeasured",
                        "$.sections[0].blocks[0]",
                        "글꼴 목록에 더하세요",
                    ] {
                        assert!(error.contains(expected), "{expected}: {error}");
                    }
                    assert!(!written);
                }
            }
            // One column does not depend on the number of caption lines.
            run(&input(1, "Table 1"), true).0.unwrap();
        }
    }

    #[test]
    fn tab_placement_budget_stop_reaches_hwpx_report() {
        // An equation changes the pen before the tab, forcing a placement pass.
        let input = serde_json::json!({
            "version":"1.0",
            "styles":{"Row":{"tab_stops":[{"position_mm":60,"align":"right"}]}},
            "sections":[{"blocks":[{"type":"paragraph","style":"Row","runs":[
                {"type":"equation","script":"x"},
                {"type":"text","text":"\t7"}
            ]}]}]
        });
        let spec = document_spec::parse_spec(&input.to_string(), SpecInputFormat::Json).unwrap();
        let output =
            std::env::temp_dir().join(format!("ahwp-tab-budget-{}.hwpx", std::process::id()));
        let compiled =
            document_spec::compile_spec(&spec, Path::new("."), &output, false, false, &[]).unwrap();
        let mut issues = hwp_render::RenderIssueAccumulator::new();
        issues.set_page_limit(0);
        let report = write_measured_hwpx_tabs(
            &compiled.document,
            &output,
            hwp_render::FontStore::new_isolated(),
            issues,
        )
        .unwrap();
        std::fs::remove_file(output).unwrap();
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("layout_budget_exceeded")),
            "{:?}",
            report.warnings
        );
    }

    fn composed_equations_with_native_line_cache(
        name: &str,
        blocks: Vec<serde_json::Value>,
    ) -> hwp_model::Document {
        composed_equations_with_native_line_cache_as(name, blocks, false)
    }

    fn composed_equations_with_native_line_cache_as(
        name: &str,
        blocks: Vec<serde_json::Value>,
        floating: bool,
    ) -> hwp_model::Document {
        let input = serde_json::json!({
            "version": "1.0",
            "sections": [{"blocks": blocks}],
        });
        let spec = hwp_cli::document_spec::parse_spec(&input.to_string(), SpecInputFormat::Json)
            .expect("equation document spec");
        let output = std::env::temp_dir().join(format!(
            "hwp-compose-cached-equation-{name}-{}.hwp",
            std::process::id()
        ));
        let compiled =
            hwp_cli::document_spec::compile_spec(&spec, Path::new("."), &output, false, false, &[])
                .unwrap();
        // Exercise the same structural writer as compose without the semantic gate from #681.
        // The baseline regression must reach layout, rather than fail before publishing.
        crate::commands::convert::write_hwp_structural(&compiled.document, &output).unwrap();
        let written = if floating {
            use clap::Parser;
            let edited = output.with_extension("floating.hwp");
            let cli = hwp_cli::cli::Cli::try_parse_from([
                std::ffi::OsStr::new("ahwp"),
                std::ffi::OsStr::new("edit"),
                output.as_os_str(),
                std::ffi::OsStr::new("-o"),
                edited.as_os_str(),
                std::ffi::OsStr::new("--table-placement"),
                std::ffi::OsStr::new("floating"),
            ])
            .unwrap();
            let hwp_cli::cli::Cmd::Edit(args) = cli.cmd else {
                unreachable!()
            };
            let (input, destination, plan) = crate::commands::edit::EditPlan::from_args(args);
            crate::commands::edit::execute(&input, &destination, &plan).unwrap();
            let _ = std::fs::remove_file(&output);
            edited
        } else {
            output
        };
        let reread = hwp5::read_document(&written).unwrap().document;
        let _ = std::fs::remove_file(written);
        assert!(
            reread.sections[0]
                .paragraphs
                .iter()
                .any(|p| !p.line_segs.is_empty())
        );
        reread
    }

    fn equation_test_line() -> serde_json::Value {
        serde_json::json!({"type":"paragraph","runs":[
            {"type":"text","text":"Before","bold":true},
            {"type":"equation","script":"matrix{Q & Q # Q & Q # Q & Q}"},
            {"type":"text","text":"After"},
        ]})
    }

    fn equation_test_text(value: &str) -> serde_json::Value {
        serde_json::json!({"type":"paragraph","runs":[{"type":"text","text":value}]})
    }

    fn equation_test_bounds(list: &hwp_render::display::DisplayList, label: &str) -> [f32; 4] {
        list.pages
            .iter()
            .flat_map(|page| &page.items)
            .filter_map(|item| match item {
                hwp_render::display::Item::Glyphs { x, y, run } if run.text == label => Some([
                    *x,
                    x + run.width_pt,
                    y - run.size_pt * 0.8,
                    y + run.size_pt * 0.25,
                ]),
                _ => None,
            })
            .reduce(|a, b| {
                [
                    a[0].min(b[0]),
                    a[1].max(b[1]),
                    a[2].min(b[2]),
                    a[3].max(b[3]),
                ]
            })
            .unwrap_or_else(|| panic!("expected drawn run {label}"))
    }

    #[test]
    fn native_cached_equation_moves_the_following_paragraph() {
        let doc = composed_equations_with_native_line_cache(
            "body",
            vec![equation_test_line(), equation_test_text("Next")],
        );
        let list = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let lead = equation_test_bounds(&list, "Before");
        let equation = equation_test_bounds(&list, "Q");
        let tail = equation_test_bounds(&list, "After");
        let next = equation_test_bounds(&list, "Next");
        assert!(
            lead[1] <= equation[0] + 0.05 && equation[1] <= tail[0] + 0.05,
            "equation overlaps adjacent text: {lead:?} {equation:?} {tail:?}"
        );
        assert!(
            equation[3] <= next[2] + 0.05,
            "equation overlaps the paragraph after it: {equation:?} {next:?}"
        );
    }

    #[test]
    fn native_cached_equation_grows_its_cell_and_moves_the_following_flow() {
        let doc = composed_equations_with_native_line_cache(
            "cell",
            vec![
                serde_json::json!({
                    "type":"table",
                    "columns":[{"width_mm":100}],
                    "rows":[
                        {"cells":[{"blocks":[equation_test_line()]}]},
                        {"cells":[{"blocks":[equation_test_text("NextRow")]}]},
                    ],
                }),
                equation_test_text("AfterTable"),
            ],
        );
        let list = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let equation = equation_test_bounds(&list, "Q");
        let row = equation_test_bounds(&list, "NextRow");
        let after = equation_test_bounds(&list, "AfterTable");
        assert!(
            equation[3] <= row[2] + 0.05 && row[3] <= after[2] + 0.05,
            "equation must grow the row and advance the whole table: {equation:?} {row:?} {after:?}"
        );
    }

    fn test_table(doc: &mut hwp_model::Document) -> &mut hwp_model::Table {
        doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|p| &mut p.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .unwrap()
    }

    fn test_layout(doc: &hwp_model::Document) -> hwp_render::display::DisplayList {
        hwp_render::layout::layout_document(
            doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        )
    }

    fn remove_test_equation(paragraph: &mut hwp_model::Paragraph) {
        for control in &mut paragraph.controls {
            if let hwp_model::Control::Generic(generic) = control
                && generic.ctrl_id == *b"eqed"
            {
                generic.equation = None;
            }
        }
    }

    #[test]
    fn cached_equation_growth_does_not_count_a_floating_table_twice() {
        for rows in [3, 8] {
            for inside in [false, true] {
                let first = if inside {
                    equation_test_line()
                } else {
                    equation_test_text("Cell")
                };
                let mut cells = vec![serde_json::json!({"cells":[{"blocks":[first]}]})];
                for index in 1..rows {
                    cells.push(serde_json::json!({
                        "cells":[{"blocks":[equation_test_text(&format!("Row{index}"))]}]
                    }));
                }
                let mut doc = composed_equations_with_native_line_cache_as(
                    &format!("float-shift-{rows}-{inside}"),
                    vec![
                        if inside {
                            equation_test_text("Lead")
                        } else {
                            equation_test_line()
                        },
                        equation_test_text("PreTable"),
                        serde_json::json!({"type":"table","columns":[{"width_mm":100}],"rows":cells}),
                        equation_test_text("AfterTable"),
                    ],
                    true,
                );
                // Short CELL-policy tables have no original cell split and can grow.
                if inside {
                    let table = test_table(&mut doc);
                    table.attr = (table.attr & !3) | 2;
                }
                let mut original = doc.clone();
                if inside {
                    remove_test_equation(&mut test_table(&mut original).cells[0].paragraphs[0]);
                } else {
                    for para in &mut original.sections[0].paragraphs {
                        remove_test_equation(para);
                    }
                }
                let old = test_layout(&original);
                let new = test_layout(&doc);
                let shift = |label| {
                    equation_test_bounds(&new, label)[2] - equation_test_bounds(&old, label)[2]
                };
                let growth = shift(if inside { "Row1" } else { "PreTable" });
                assert!(growth > 1.0, "equation must grow its line");
                assert!(
                    (shift("AfterTable") - growth).abs() < 0.1,
                    "floating table counted twice: rows={rows} inside={inside}, growth={growth}, after={}",
                    shift("AfterTable"),
                );
            }
        }
    }

    #[test]
    fn cached_equation_growth_does_not_recount_a_sized_object() {
        let sized_object = serde_json::json!({"type":"paragraph","runs":[
            {"type":"equation","script":"X","width_mm":20,"height_mm":18}
        ]});
        let doc = composed_equations_with_native_line_cache(
            "sized-object-shift",
            vec![
                equation_test_line(),
                equation_test_text("BeforeObject"),
                sized_object,
                equation_test_text("AfterObject"),
            ],
        );
        let mut original = doc.clone();
        for para in &mut original.sections[0].paragraphs {
            for control in &mut para.controls {
                if let hwp_model::Control::Generic(g) = control
                    && g.equation
                        .as_ref()
                        .is_some_and(|e| e.inline && e.width == 0 && e.height == 0)
                {
                    g.equation = None;
                }
            }
        }
        let old = test_layout(&original);
        let new = test_layout(&doc);
        let shift =
            |label| equation_test_bounds(&new, label)[2] - equation_test_bounds(&old, label)[2];
        let before = shift("BeforeObject");
        let after = shift("AfterObject");
        assert!(
            before > 1.0 && (after - before).abs() < 0.1,
            "object recount: {before} -> {after}"
        );
    }

    #[test]
    fn a_reflowed_equation_keeps_the_following_saved_paragraph_spacing() {
        for cacheless_between in [false, true] {
            let mut blocks = vec![equation_test_line()];
            if cacheless_between {
                blocks.push(equation_test_text("Cacheless"));
            }
            blocks.extend([equation_test_text("Spaced"), equation_test_text("End")]);
            let mut doc = composed_equations_with_native_line_cache(
                &format!("after-reflow-spacing-{cacheless_between}"),
                blocks,
            );
            let paragraphs = &mut doc.sections[0].paragraphs;
            let before = paragraphs
                .iter()
                .position(|p| p.controls.iter().any(|c| c.ctrl_id() == *b"eqed"))
                .unwrap();
            // Force reflow using a narrow saved band, independently of the shaped font.
            paragraphs[before].line_segs[0].seg_width = 100;
            if cacheless_between {
                paragraphs[before + 1].line_segs.clear();
            }
            let next = before + 1 + usize::from(cacheless_between);
            let original = test_layout(&doc);
            let paragraph = &mut doc.sections[0].paragraphs[next];
            let mut spaced_shape = doc.header.para_shapes[paragraph.para_shape.0 as usize].clone();
            spaced_shape.spacing_top = 12000;
            paragraph.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
            doc.header.para_shapes.push(spaced_shape);
            paragraph.line_segs[0].v_pos += 6000;
            let spaced = test_layout(&doc);
            let before_y = equation_test_bounds(&original, "Spaced")[2];
            let after_y = equation_test_bounds(&spaced, "Spaced")[2];
            assert!(
                after_y > before_y + 0.05,
                "saved space lost: {before_y} -> {after_y}"
            );
        }
    }

    #[test]
    fn a_cell_split_uses_the_original_geometry_of_the_whole_table() {
        let labels = (0..50)
            .map(|n| equation_test_text(&format!("Long{n:02}")))
            .collect::<Vec<_>>();
        let mut doc = composed_equations_with_native_line_cache(
            "cell-policy",
            vec![
                equation_test_text("Start"),
                serde_json::json!({
                    "type":"table",
                    "columns":[{"width_mm":60},{"width_mm":60}],
                    "rows":[
                        {"cells":[{"blocks":[equation_test_line()]},{"blocks":[equation_test_text("X")]}]},
                        {"cells":[{"blocks":labels[..25]},{"blocks":[equation_test_text("Y")]}]},
                        {"cells":[{"blocks":labels[25..]},{"blocks":[equation_test_text("Z")]}]},
                    ],
                }),
                equation_test_text("AfterTable"),
            ],
        );
        let table = test_table(&mut doc);
        table.attr = (table.attr & !3) | 2;
        table.placement.as_mut().unwrap().treat_as_char = false;
        let mut original = doc.clone();
        remove_test_equation(&mut test_table(&mut original).cells[0].paragraphs[0]);
        let pages = |doc: &hwp_model::Document| {
            test_layout(doc)
                .pages
                .iter()
                .enumerate()
                .flat_map(|(page, list)| {
                    list.items.iter().filter_map(move |item| match item {
                        hwp_render::display::Item::Glyphs { run, .. }
                            if run.text.starts_with("Long") =>
                        {
                            Some((run.text.clone(), page))
                        }
                        _ => None,
                    })
                })
                .collect::<Vec<_>>()
        };
        let expected = pages(&original);
        assert_eq!(expected.len(), 50);
        assert_ne!(
            expected.first().unwrap().1,
            expected.last().unwrap().1,
            "the control crosses pages"
        );
        assert_eq!(
            pages(&doc),
            expected,
            "an equation changed the existing cell split"
        );
    }

    #[test]
    fn native_cached_equations_keep_all_lines_and_honor_explicit_page_breaks() {
        let mut blocks = Vec::new();
        for index in 0..55 {
            let label = format!("F{index:02}");
            let text = serde_json::json!({"type":"text","text":label,"bold":true});
            let mut runs = vec![text];
            if index < 18 {
                runs.push(serde_json::json!({
                    "type":"equation",
                    "script":"matrix{Q & Q # Q & Q # Q & Q # Q & Q}",
                }));
            }
            blocks.push(serde_json::json!({"type":"paragraph","runs":runs}));
        }
        let doc = composed_equations_with_native_line_cache("pages", blocks);
        let paragraphs = &doc.sections[0].paragraphs;
        assert!(
            paragraphs.windows(2).any(|pair| {
                matches!(
                    (pair[0].line_segs.last(), pair[1].line_segs.first()),
                    (Some(previous), Some(start))
                        if start.v_pos < previous.v_pos
                            && start.flags & 3 == 0
                            && pair[1].header.break_type & 4 == 0
                )
            }),
            "the structural writer should produce an unflagged automatic reset"
        );
        let page_def = paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| {
                if let hwp_model::Control::SectionDef(def) = c {
                    def.page
                } else {
                    None
                }
            })
            .expect("page definition");
        let list = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let mut pages = std::collections::BTreeMap::new();
        let bottom = (page_def.height.0 - page_def.margin_bottom.0 - page_def.margin_footer.0)
            as f32
            / 100.0;
        for (page_index, page) in list.pages.iter().enumerate() {
            for item in &page.items {
                if let hwp_render::display::Item::Glyphs { y, run, .. } = item {
                    assert!(
                        *y + run.size_pt * 0.25 <= bottom + 0.05,
                        "line exceeds the body bottom: page={page_index}, y={y}"
                    );
                    if let Some(label) = run
                        .text
                        .strip_prefix('F')
                        .and_then(|v| v.parse::<usize>().ok())
                    {
                        assert!(
                            pages.insert(label, page_index).is_none(),
                            "a line appeared twice"
                        );
                    }
                }
            }
        }
        assert_eq!(pages.len(), 55, "all labels survive repagination");
        let first_moved = pages
            .iter()
            .find_map(|(&line, &page)| (page > pages[&0]).then_some(line))
            .expect("the document contains more than one page");

        let mut explicit = doc.clone();
        // Exercise the explicit break immediately after the line that opened a new page.
        // Keep the structural writer's cached coordinates to reproduce that exact transition.
        let next = format!("F{:02}", first_moved + 1);
        let target = explicit.sections[0]
            .paragraphs
            .iter_mut()
            .find(|para| {
                let text: String = para
                    .chars
                    .iter()
                    .filter_map(|ch| match ch {
                        hwp_model::HwpChar::Text(ch) => Some(*ch),
                        _ => None,
                    })
                    .collect();
                text == next
            })
            .expect("paragraph after the moved line");
        target.header.break_type |= 0x04;
        // A break before any content in the section must not make a blank page.
        explicit.sections[0].paragraphs[0].header.break_type |= 0x04;
        let explicit_layout = hwp_render::layout::layout_document(
            &explicit,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let page_of = |label: &str| {
            explicit_layout.pages.iter().position(|page| {
                page.items.iter().any(|item| {
                    matches!(item, hwp_render::display::Item::Glyphs { run, .. } if run.text == label)
                })
            }).unwrap_or_else(|| panic!("expected {label} after the break"))
        };
        let moved_label = format!("F{first_moved:02}");
        assert!(
            page_of(&next) > page_of(&moved_label),
            "a dynamically opened page with content must still honor the next explicit break"
        );
        assert_eq!(page_of("F00"), 0, "no blank page before the first content");
    }

    #[test]
    fn footnote_moves_with_the_cached_line_that_contains_its_anchor() {
        let mut blocks = Vec::new();
        for index in 0..55 {
            let mut value = equation_test_line();
            let runs = value["runs"].as_array_mut().unwrap();
            runs[0]["text"] = format!("B{index:02}").into();
            runs[2]["text"] = format!("A{index:02}").into();
            blocks.push(value);
        }
        let mut doc = composed_equations_with_native_line_cache("footnotes", blocks);
        let reference = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let moved = reference
            .pages
            .iter()
            .skip(1)
            .flat_map(|page| &page.items)
            .find_map(|item| {
                if let hwp_render::display::Item::Glyphs { run, .. } = item {
                    run.text
                        .strip_prefix('A')
                        .and_then(|label| label.parse::<usize>().ok())
                } else {
                    None
                }
            })
            .expect("a shifted line starts a new page");
        let body_label = format!("B{moved:02}A{moved:02}");
        let after_label = format!("A{moved:02}");
        let note_input = hwp_convert::from_markdown("anchor[^1]\n\n[^1]: FootnoteOnly.\n");
        let (anchor, control) =
            note_input.sections[0]
                .paragraphs
                .iter()
                .find_map(|p| {
                    let anchor = p.chars.iter().find(|ch| matches!(
                ch, hwp_model::HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"fn  "
            ))?.clone();
                    let control = p
                        .controls
                        .iter()
                        .find(|control| {
                            matches!(
                                control, hwp_model::Control::Generic(g) if g.ctrl_id == *b"fn  "
                            )
                        })?
                        .clone();
                    Some((anchor, control))
                })
                .expect("note anchor and content");
        let target = &mut doc.sections[0].paragraphs;
        let index = target
            .iter()
            .position(|para| {
                let value: String = para
                    .chars
                    .iter()
                    .filter_map(|ch| {
                        if let hwp_model::HwpChar::Text(ch) = ch {
                            Some(*ch)
                        } else {
                            None
                        }
                    })
                    .collect();
                value == body_label
            })
            .expect("target paragraph");
        let para = &mut target[index];
        let mut anchor = anchor;
        if let hwp_model::HwpChar::ExtCtrl { ctrl_index, .. } = &mut anchor {
            *ctrl_index = Some(para.controls.len() as u32);
        }
        para.chars.push(anchor);
        para.controls.push(control);
        let list = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let found = |label: &str| -> Vec<usize> {
            list.pages
                .iter()
                .enumerate()
                .flat_map(|(page, list)| {
                    list.items.iter().filter_map(move |item| match item {
                        hwp_render::display::Item::Glyphs { run, .. }
                            if run.text.contains(label) =>
                        {
                            Some(page)
                        }
                        _ => None,
                    })
                })
                .collect()
        };
        let anchor_pages = found(&after_label);
        assert_eq!(anchor_pages.len(), 1);
        assert_eq!(
            found("FootnoteOnly"),
            anchor_pages,
            "emit the note once on its anchor's page"
        );
    }

    #[test]
    fn native_cached_equation_reuses_saved_line_starts_and_moves_the_next_line() {
        let mut multiline = equation_test_line();
        multiline["runs"].as_array_mut().unwrap().extend([
            serde_json::json!({"type":"line_break"}),
            serde_json::json!({"type":"text","text":"Second"}),
        ]);
        let doc = composed_equations_with_native_line_cache(
            "multiline",
            vec![multiline, equation_test_text("AfterParagraph")],
        );
        assert!(
            doc.sections[0].paragraphs.iter().any(|para| {
                para.line_segs.len() >= 2 && para.controls.iter().any(|control| {
                matches!(control, hwp_model::Control::Generic(g) if g.equation.is_some())
            })
            }),
            "the structural output kept multiple saved lines"
        );
        let list = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let math = equation_test_bounds(&list, "Q");
        let after = equation_test_bounds(&list, "After");
        let second = equation_test_bounds(&list, "Second");
        let after_para = equation_test_bounds(&list, "AfterParagraph");
        assert!(
            math[1] <= after[0] + 0.05,
            "saved line must reserve horizontal advance"
        );
        assert!(
            math[3] <= second[2] + 0.05,
            "the following saved line must clear the equation"
        );
        assert!(
            second[3] <= after_para[2] + 0.05,
            "the next paragraph must clear the saved line: {second:?} {after_para:?}"
        );
    }

    #[test]
    fn native_cached_equation_that_fits_keeps_text_positions() {
        let mut doc = composed_equations_with_native_line_cache(
            "adequate",
            vec![equation_test_line(), equation_test_text("Next")],
        );
        let para = doc.sections[0]
            .paragraphs
            .iter_mut()
            .find(|para| {
                para.controls.iter().any(|control| {
                matches!(control, hwp_model::Control::Generic(g) if g.equation.is_some())
            })
            })
            .unwrap();
        // Issue #680 applies only when the stored band is short. Make it deliberately
        // adequate without changing the native paragraph positions or its line starts.
        para.line_segs[0].line_height = 8000;
        para.line_segs[0].text_height = 8000;
        para.line_segs[0].baseline_gap = 4500;
        let mut no_equation = doc.clone();
        for para in &mut no_equation.sections[0].paragraphs {
            for control in &mut para.controls {
                if let hwp_model::Control::Generic(g) = control {
                    g.equation = None;
                }
            }
        }
        let render = |doc: &hwp_model::Document| {
            hwp_render::layout::layout_document(
                doc,
                &mut hwp_render::FontStore::new(),
                &mut hwp_render::RenderIssueAccumulator::new(),
            )
        };
        let measured = render(&doc);
        let reference = render(&no_equation);
        for label in ["Before", "After", "Next"] {
            let actual = equation_test_bounds(&measured, label);
            let original = equation_test_bounds(&reference, label);
            assert_eq!(
                &actual[2..],
                &original[2..],
                "unchanged text band for {label}"
            );
        }
        let math = equation_test_bounds(&measured, "Q");
        let before = equation_test_bounds(&measured, "Before");
        let after = equation_test_bounds(&measured, "After");
        assert!(
            before[1] <= math[0] + 0.05 && math[1] <= after[0] + 0.05,
            "an adequate saved line still reserves the equation's width"
        );
    }

    #[test]
    fn native_overwide_equation_keeps_its_box_in_body_and_cell() {
        for in_cell in [false, true] {
            let mut line = equation_test_line();
            line["runs"][0]["text"] = "B".into();
            line["runs"][2]["text"] = "A".into();
            let block = if in_cell {
                serde_json::json!({
                    "type":"table",
                    "columns":[{"width_mm":100}],
                    "rows":[{"cells":[{"blocks":[line]}]}],
                })
            } else {
                line
            };
            let mut doc = composed_equations_with_native_line_cache(
                &format!("overwide-{in_cell}"),
                vec![block, equation_test_text("Next")],
            );
            let render = |doc: &hwp_model::Document| {
                hwp_render::layout::layout_document(
                    doc,
                    &mut hwp_render::FontStore::new(),
                    &mut hwp_render::RenderIssueAccumulator::new(),
                )
            };
            let wide = equation_test_bounds(&render(&doc), "Q");
            let natural_width = wide[1] - wide[0];
            let narrowed = (natural_width * 76.0).round() as i32;
            if in_cell {
                let table = doc.sections[0]
                    .paragraphs
                    .iter_mut()
                    .flat_map(|para| &mut para.controls)
                    .find_map(|control| {
                        if let hwp_model::Control::Table(table) = control {
                            Some(table)
                        } else {
                            None
                        }
                    })
                    .expect("cached table cell");
                let margins = table.cell_margins(&table.cells[0]);
                let cell = &mut table.cells[0];
                cell.width.0 = narrowed + i32::from(margins[0]) + i32::from(margins[1]);
                for seg in &mut cell.paragraphs[0].line_segs {
                    seg.seg_width = narrowed;
                }
            } else {
                let page = doc.sections[0]
                    .paragraphs
                    .iter_mut()
                    .flat_map(|para| &mut para.controls)
                    .find_map(|control| {
                        if let hwp_model::Control::SectionDef(def) = control {
                            def.page.as_mut()
                        } else {
                            None
                        }
                    })
                    .expect("body page definition");
                page.width.0 = page.margin_left.0 + page.margin_right.0 + narrowed;
                for para in &mut doc.sections[0].paragraphs {
                    if para.controls.iter().any(|control| {
                        matches!(
                            control, hwp_model::Control::Generic(g) if g.equation.is_some()
                        )
                    }) {
                        for seg in &mut para.line_segs {
                            seg.seg_width = narrowed;
                        }
                    }
                }
            }
            let layout = render(&doc);
            let before = equation_test_bounds(&layout, "B");
            let after = equation_test_bounds(&layout, "A");
            let math = equation_test_bounds(&layout, "Q");
            assert!(
                ((math[1] - math[0]) - natural_width).abs() < 0.05,
                "natural equation size survives the narrow band (cell={in_cell})"
            );
            assert!(
                before[3] <= math[2] + 0.05 && math[3] <= after[2] + 0.05,
                "over-wide equation gets its own line (cell={in_cell}): {before:?} {math:?} {after:?}"
            );
        }
    }

    const MINIMAL_SPEC: &str = r#"{
      "version": "1.0",
      "sections": [{
        "blocks": [{
          "type": "paragraph",
          "runs": [{"type": "text", "text": "본문"}]
        }]
      }]
    }"#;

    #[test]
    fn dry_run_still_rejects_invalid_output_extension() {
        let error = execute_text_with_source(
            MINIMAL_SPEC,
            SpecInputFormat::Json,
            Path::new("."),
            Path::new("out.txt"),
            true,
            false,
            None,
            &[],
        )
        .expect_err("invalid output extension");
        assert!(error.to_string().contains(".txt"));
    }

    #[test]
    fn dry_run_does_not_publish_output() {
        let output = std::env::temp_dir().join(format!(
            "hwp-compose-dry-run-{}-{}.hwpx",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "-")
        ));
        let report = execute_text_with_source(
            MINIMAL_SPEC,
            SpecInputFormat::Json,
            Path::new("."),
            &output,
            true,
            false,
            None,
            &[],
        )
        .expect("dry-run");
        assert!(report.dry_run());
        assert!(!output.exists());
    }
}
