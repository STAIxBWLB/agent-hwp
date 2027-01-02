//! `hwp render`: page rendering (PNG/JPEG/WebP/SVG/PDF).
//!
//! PNG/JPEG/WebP/SVG are written one file per page (out-1.png ...), PDF as a single multi-page
//! file.

use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::terminal_output::OutputPolicy;

use std::fs::File;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use crate::commands::cat::{LoadOptions, load_document_with_options, resolve_password_args};
use anyhow::Context as _;
use hwp_cli::certification::{
    RenderIssueReportEntry, canonical_render_issue_sha256, map_render_issue,
};
use hwp_cli::cli::{PasswordArgs, RenderFormat};
use image::ImageEncoder as _;
use serde::Serialize;
use sha2::{Digest as _, Sha256};

/// Fixed JPEG quality. D-10 fixes it deliberately so `render` carries no `--quality` flag and
/// there is no flag combination to test. 90 is chosen for the regime a document page raster
/// actually is — black text on white, where ringing around glyph edges shows first — while
/// staying below the size blowup of near-lossless settings.
const JPEG_QUALITY: u8 = 90;

const RENDER_REPORT_SCHEMA_VERSION: &str = "1.0";
const RENDER_REPORT_CONTRACT: &str = "hwp-render-report-v1";

const RENDER_RECEIPT_SCHEMA_VERSION: &str = "1.0";
const RENDER_RECEIPT_CONTRACT: &str = "hwp-render-receipt-v1";

#[derive(Debug, Serialize)]
struct RenderReportFile {
    schema_version: &'static str,
    contract: &'static str,
    input: RenderInputReport,
    format: &'static str,
    dpi: f32,
    total_pages: usize,
    selected_pages: Vec<usize>,
    font_coverage: RenderFontCoverage,
    font_resolution_complete: bool,
    fonts: Vec<RenderFontRecord>,
    issues: Vec<RenderIssueReportEntry>,
    info: Vec<RenderIssueReportEntry>,
    issue_count: u64,
    info_count: u64,
    issue_log_complete: bool,
    issue_sha256: String,
    complete: bool,
}

/// Deterministic privacy-safe per-font identity record: only hashed family
/// names and font bytes, never raw names or paths.
#[derive(Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct RenderFontRecord {
    requested_sha256: String,
    requested_bold: bool,
    resolved_family_sha256: Option<String>,
    resolved_sha256: Option<String>,
    resolved_face_index: Option<u32>,
    outcome: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct RenderInputReport {
    format: &'static str,
    bytes: u64,
    sha256: String,
}

/// Identity of one file this run published. It carries no path, so a receipt can travel with the
/// files it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct RenderArtifact {
    bytes: u64,
    sha256: String,
}

impl RenderArtifact {
    fn of(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.len() as u64,
            sha256: hex_digest(Sha256::digest(bytes).as_slice()),
        }
    }
}

/// Binds the files of one PDF render to each other. A reader hashes the files it holds and
/// compares the digests; page counts alone cannot tell two renders apart.
#[derive(Debug, Serialize)]
struct RenderReceiptFile {
    schema_version: &'static str,
    contract: &'static str,
    renderer: RenderReceiptRenderer,
    input: RenderInputReport,
    output: RenderArtifact,
    layout: RenderArtifact,
    report: RenderArtifact,
    dpi: f32,
    total_pages: usize,
    selected_pages: Vec<usize>,
    font_coverage: RenderFontCoverage,
    font_outcomes: RenderFontOutcomes,
    font_resolution_complete: bool,
}

/// How many font requests ended in each outcome. `font_coverage` describes the text runs as a
/// whole; a request that drew single glyphs from another font shows only here and in the report.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
struct RenderFontOutcomes {
    matched: usize,
    substituted: usize,
    missing: usize,
    coverage_substituted: usize,
}

#[derive(Debug, Serialize)]
struct RenderReceiptRenderer {
    name: &'static str,
    version: &'static str,
}

/// The destinations a receipt needs besides the render output.
struct ReceiptPaths<'a> {
    receipt: &'a Path,
    layout: &'a Path,
    report: &'a Path,
}

#[derive(Debug, Serialize)]
struct RenderFontCoverage {
    matched: u64,
    substituted: u64,
    missing: u64,
    subset_fallback: u64,
    substitution_free: bool,
}

impl From<hwp_render::FontCoverage> for RenderFontCoverage {
    fn from(coverage: hwp_render::FontCoverage) -> Self {
        Self {
            matched: coverage.matched,
            substituted: coverage.substituted,
            missing: coverage.missing,
            subset_fallback: coverage.subset_fallback,
            substitution_free: coverage.substitution_free(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run_with_password(
    input: &Path,
    output: &Path,
    pages_spec: &str,
    dpi: f64,
    format: Option<RenderFormat>,
    font_dirs: Vec<PathBuf>,
    report_path: Option<&Path>,
    layout_path: Option<&Path>,
    receipt_path: Option<&Path>,
    password_args: PasswordArgs,
    policy: &OutputPolicy,
) -> anyhow::Result<()> {
    // Check options and known path conflicts before reading a password. A volume may
    // only reveal that two names coincide when we stage or publish the files.
    let receipt = receipt_paths(
        receipt_path,
        layout_path,
        report_path,
        format.unwrap_or_else(|| infer_format(output)),
    )?;
    if let Some(paths) = &receipt {
        check_receipt_paths(paths, input, output)?;
    }
    let password = resolve_password_args(password_args, input)?;
    run_with_report_with_options(
        input,
        output,
        pages_spec,
        dpi,
        format,
        font_dirs,
        report_path,
        layout_path,
        receipt,
        &LoadOptions {
            password: password.as_ref(),
        },
        policy,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_with_report_with_options(
    input: &Path,
    output: &Path,
    pages_spec: &str,
    dpi: f64,
    format: Option<RenderFormat>,
    font_dirs: Vec<PathBuf>,
    report_path: Option<&Path>,
    layout_path: Option<&Path>,
    receipt: Option<ReceiptPaths<'_>>,
    options: &LoadOptions<'_>,
    policy: &OutputPolicy,
) -> anyhow::Result<()> {
    let dpi = validated_dpi(dpi)?;
    let format = format.unwrap_or_else(|| infer_format(output));
    let input_report = report_path.map(|_| build_input_report(input)).transpose()?;
    let doc = load_document_with_options(input, options).map_err(anyhow::Error::new)?;
    if let Some(before) = &input_report {
        let after = build_input_report(input)?;
        if before != &after {
            anyhow::bail!("렌더 입력이 문서 로드 중 바뀌었습니다");
        }
    }
    // Use --font-dir if given, otherwise HWP_FONT_DIR or, if unset, ./fonts.
    let opts = hwp_render::RenderOptions {
        dpi,
        font_dirs: crate::commands::convert::resolve_font_dirs(font_dirs),
    };

    match format {
        RenderFormat::Png | RenderFormat::Jpeg | RenderFormat::Webp => {
            let total = hwp_render::count_pages(&doc, &opts);
            let selected = parse_pages(pages_spec, total)?;
            let result = hwp_render::render_document_pages(&doc, &opts, Some(&selected))?;
            report(&result.report, policy);
            let multi = selected.len() > 1;
            let mut outputs = Vec::with_capacity(selected.len());
            let mut dimensions = Vec::with_capacity(selected.len());
            for (&page_no, pixmap) in selected.iter().zip(&result.pages) {
                let path = page_path(output, page_no, multi);
                let encoded = encode_raster(pixmap, format).map_err(|error| {
                    anyhow::anyhow!(
                        "{} 인코딩 실패 ({}): {error}",
                        raster_format_name(format).to_ascii_uppercase(),
                        path.display()
                    )
                })?;
                dimensions.push((path.clone(), pixmap.width(), pixmap.height()));
                outputs.push((path, encoded));
            }
            if let Some(report_path) = report_path {
                ensure_report_destination(
                    "--report",
                    report_path,
                    input,
                    outputs.iter().map(|(path, _)| path.as_path()),
                    None,
                )?;
            }
            if let Some(layout_path) = layout_path {
                ensure_report_destination(
                    "--layout-json",
                    layout_path,
                    input,
                    outputs.iter().map(|(path, _)| path.as_path()),
                    report_path,
                )?;
            }
            publish_render_set(&outputs, input)?;
            for (path, width, height) in dimensions {
                let label = Label::RenderedOutput.text(policy.language());
                policy.confirmation(&format!(
                    "{label}: {} ({width} x {height} px)",
                    path.display()
                ))?;
            }
            ensure_reports_not_published(
                report_path,
                layout_path,
                outputs.iter().map(|(path, _)| path.as_path()),
            )?;
            if let Some(layout_path) = layout_path {
                name_failed_file(
                    write_layout(layout_path, &doc, &opts, &selected),
                    false,
                    "--layout-json",
                    layout_path,
                )?;
                policy.diagnostic(Label::LayoutReport, &layout_path.display().to_string());
            }
            if let Some(report_path) = report_path {
                ensure_report_not_on_layout(report_path, layout_path)?;
                name_failed_file(
                    write_report(
                        report_path,
                        input_report
                            .clone()
                            .expect("report path guarantees an input report"),
                        raster_format_name(format),
                        dpi,
                        result.total_pages,
                        selected,
                        &result.diagnostics.fonts,
                        result.diagnostics.font_resolution_complete,
                        result.report,
                    ),
                    false,
                    "--report",
                    report_path,
                )?;
                policy.diagnostic(Label::RenderReport, &report_path.display().to_string());
            }
        }
        RenderFormat::Svg => {
            let result = hwp_render::render_document_svg(&doc, &opts);
            report(&result.report, policy);
            let total_pages = result.pages.len();
            let selected = parse_pages(pages_spec, total_pages)?;
            let multi = selected.len() > 1;
            let outputs = selected
                .iter()
                .map(|&page_no| {
                    (
                        page_path(output, page_no, multi),
                        result.pages[page_no - 1].as_bytes().to_vec(),
                    )
                })
                .collect::<Vec<_>>();
            if let Some(report_path) = report_path {
                ensure_report_destination(
                    "--report",
                    report_path,
                    input,
                    outputs.iter().map(|(path, _)| path.as_path()),
                    None,
                )?;
            }
            if let Some(layout_path) = layout_path {
                ensure_report_destination(
                    "--layout-json",
                    layout_path,
                    input,
                    outputs.iter().map(|(path, _)| path.as_path()),
                    report_path,
                )?;
            }
            publish_render_set(&outputs, input)?;
            for &page_no in &selected {
                let path = page_path(output, page_no, multi);
                let label = Label::RenderedOutput.text(policy.language());
                policy.confirmation(&format!("{label}: {}", path.display()))?;
            }
            ensure_reports_not_published(
                report_path,
                layout_path,
                outputs.iter().map(|(path, _)| path.as_path()),
            )?;
            if let Some(layout_path) = layout_path {
                name_failed_file(
                    write_layout(layout_path, &doc, &opts, &selected),
                    false,
                    "--layout-json",
                    layout_path,
                )?;
                policy.diagnostic(Label::LayoutReport, &layout_path.display().to_string());
            }
            if let Some(report_path) = report_path {
                ensure_report_not_on_layout(report_path, layout_path)?;
                name_failed_file(
                    write_report(
                        report_path,
                        input_report
                            .clone()
                            .expect("report path guarantees an input report"),
                        "svg",
                        dpi,
                        total_pages,
                        selected,
                        &result.fonts,
                        result.font_resolution_complete,
                        result.report,
                    ),
                    false,
                    "--report",
                    report_path,
                )?;
                policy.diagnostic(Label::RenderReport, &report_path.display().to_string());
            }
        }
        RenderFormat::Pdf => {
            // Unlike PNG/SVG, PDF is a single multi-page file (no per-page split).
            let total = hwp_render::count_pages(&doc, &opts);
            let selected = parse_pages(pages_spec, total)?;
            let result = hwp_render::render_document_pdf(&doc, &opts, Some(&selected))?;
            report(&result.report, policy);
            if let Some(report_path) = report_path {
                ensure_report_destination(
                    "--report",
                    report_path,
                    input,
                    std::iter::once(output),
                    None,
                )?;
            }
            if let Some(layout_path) = layout_path {
                ensure_report_destination(
                    "--layout-json",
                    layout_path,
                    input,
                    std::iter::once(output),
                    report_path,
                )?;
            }
            let new_receipt = receipt
                .as_ref()
                .map(|paths| stage_receipt(paths, output))
                .transpose()?;
            name_failed_file(
                write_render_bytes(output, input, &result.data),
                receipt.is_some(),
                "-o",
                output,
            )?;
            let label = Label::RenderedOutput.text(policy.language());
            let pages = selected.len();
            let bytes = result.data.len();
            let detail = match policy.language() {
                Lang::En => format!("{pages} pages, {bytes} bytes"),
                Lang::Ko => format!("{pages}쪽, {bytes}바이트"),
            };
            policy.confirmation(&format!("{label}: {} ({detail})", output.display()))?;
            ensure_reports_not_published(report_path, layout_path, std::iter::once(output))?;
            let font_coverage = result.report.font_coverage();
            let mut layout_artifact = None;
            if let Some(layout_path) = layout_path {
                layout_artifact = Some(name_failed_file(
                    write_layout(layout_path, &doc, &opts, &selected),
                    receipt.is_some(),
                    "--layout-json",
                    layout_path,
                )?);
                policy.diagnostic(Label::LayoutReport, &layout_path.display().to_string());
            }
            let mut report_artifact = None;
            if let Some(report_path) = report_path {
                ensure_report_not_on_layout(report_path, layout_path)?;
                report_artifact = Some(name_failed_file(
                    write_report(
                        report_path,
                        input_report
                            .clone()
                            .expect("report path guarantees an input report"),
                        "pdf",
                        dpi,
                        total,
                        selected.clone(),
                        &result.fonts,
                        result.font_resolution_complete,
                        result.report,
                    ),
                    receipt.is_some(),
                    "--report",
                    report_path,
                )?);
                policy.diagnostic(Label::RenderReport, &report_path.display().to_string());
            }
            if let (Some(paths), Some(new_receipt)) = (&receipt, new_receipt) {
                let receipt = RenderReceiptFile {
                    schema_version: RENDER_RECEIPT_SCHEMA_VERSION,
                    contract: RENDER_RECEIPT_CONTRACT,
                    renderer: RenderReceiptRenderer {
                        name: "ahwp",
                        version: env!("CARGO_PKG_VERSION"),
                    },
                    input: input_report.expect("a receipt requires --report"),
                    output: RenderArtifact::of(&result.data),
                    layout: layout_artifact.expect("a receipt requires --layout-json"),
                    report: report_artifact.expect("a receipt requires --report"),
                    dpi,
                    total_pages: total,
                    selected_pages: selected,
                    font_coverage: font_coverage.into(),
                    font_outcomes: font_outcomes(&result.fonts),
                    font_resolution_complete: result.font_resolution_complete,
                };
                if let Some(warning) = write_receipt(paths, new_receipt, output, &receipt)? {
                    policy.warning(Label::RenderReceipt, &warning);
                }
                policy.diagnostic(Label::RenderReceipt, &paths.receipt.display().to_string());
            }
        }
    }
    Ok(())
}

fn build_input_report(input: &Path) -> anyhow::Result<RenderInputReport> {
    let file = File::open(input).map_err(|error| {
        anyhow::anyhow!("렌더 입력을 열 수 없습니다 ({}): {error}", input.display())
    })?;
    let bytes = file
        .metadata()
        .map_err(|error| {
            anyhow::anyhow!(
                "렌더 입력 상태를 확인할 수 없습니다 ({}): {error}",
                input.display()
            )
        })?
        .len();
    let found = hash_at_most(file, bytes.saturating_add(1)).map_err(|error| {
        anyhow::anyhow!(
            "렌더 입력을 읽을 수 없습니다 ({}): {error}",
            input.display()
        )
    })?;
    if found.bytes != bytes {
        anyhow::bail!(
            "렌더 입력이 해시 계산 중 바뀌었습니다: {} != {bytes} bytes",
            found.bytes
        );
    }
    Ok(RenderInputReport {
        format: input_format(input),
        bytes,
        sha256: found.sha256,
    })
}

/// The format the loader reads the input as, whatever its extension says.
fn input_format(input: &Path) -> &'static str {
    match crate::format::detect(input) {
        Ok(crate::format::FileFormat::Hwp5) => "hwp5",
        Ok(crate::format::FileFormat::Hwpx) => "hwpx",
        Err(_) => "unknown",
    }
}

/// Hashes at most `limit` bytes in fixed-size pieces, so a file that grew costs no memory.
fn hash_at_most(reader: impl std::io::Read, limit: u64) -> std::io::Result<RenderArtifact> {
    let mut reader = reader.take(limit);
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok(RenderArtifact {
        bytes,
        sha256: hex_digest(hasher.finalize().as_slice()),
    })
}

fn font_outcomes(fonts: &[hwp_render::FontResolution]) -> RenderFontOutcomes {
    let mut counts = RenderFontOutcomes::default();
    for font in fonts {
        let count = match font.outcome {
            hwp_render::FontResolutionOutcome::Matched => &mut counts.matched,
            hwp_render::FontResolutionOutcome::Substituted => &mut counts.substituted,
            hwp_render::FontResolutionOutcome::Missing => &mut counts.missing,
            hwp_render::FontResolutionOutcome::CoverageSubstituted => {
                &mut counts.coverage_substituted
            }
        };
        *count += 1;
    }
    counts
}

fn format_issue_report(source: hwp_render::RenderIssueReport) -> RenderReportIssueChannels {
    let issues: Vec<_> = source.issues.into_iter().map(map_render_issue).collect();
    let info: Vec<_> = source.info.into_iter().map(map_render_issue).collect();
    let issue_count = issues.iter().map(|issue| issue.count).sum();
    let info_count = info.iter().map(|issue| issue.count).sum();
    let issue_sha256 = canonical_render_issue_sha256(&issues);
    assert_eq!(issue_count, source.issue_count);
    assert_eq!(info_count, source.info_count);
    assert_eq!(issue_sha256, source.sha256);
    RenderReportIssueChannels {
        issues,
        info,
        issue_count,
        info_count,
        issue_log_complete: source.complete,
        issue_sha256,
        complete: source.complete,
    }
}

struct RenderReportIssueChannels {
    issues: Vec<RenderIssueReportEntry>,
    info: Vec<RenderIssueReportEntry>,
    issue_count: u64,
    info_count: u64,
    issue_log_complete: bool,
    issue_sha256: String,
    complete: bool,
}

fn sha256_text(value: &str) -> String {
    hex_digest(Sha256::digest(value.as_bytes()).as_slice())
}

fn font_record(resolution: &hwp_render::FontResolution) -> RenderFontRecord {
    RenderFontRecord {
        requested_sha256: sha256_text(&resolution.requested),
        requested_bold: resolution.requested_bold,
        resolved_family_sha256: resolution.resolved.as_deref().map(sha256_text),
        resolved_sha256: resolution.resolved_sha256.clone(),
        resolved_face_index: resolution.resolved_face_index,
        outcome: match resolution.outcome {
            hwp_render::FontResolutionOutcome::Matched => "matched",
            hwp_render::FontResolutionOutcome::Substituted => "substituted",
            hwp_render::FontResolutionOutcome::Missing => "missing",
            hwp_render::FontResolutionOutcome::CoverageSubstituted => "coverage_substituted",
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn write_report(
    report_path: &Path,
    input: RenderInputReport,
    format: &'static str,
    dpi: f32,
    total_pages: usize,
    selected_pages: Vec<usize>,
    fonts: &[hwp_render::FontResolution],
    font_resolution_complete: bool,
    source: hwp_render::RenderIssueReport,
) -> anyhow::Result<RenderArtifact> {
    let coverage = source.font_coverage();
    let channels = format_issue_report(source);
    let mut font_records: Vec<RenderFontRecord> = fonts.iter().map(font_record).collect();
    font_records.sort();
    font_records.truncate(hwp_render::fonts::MAX_FONT_RESOLUTIONS);
    let report = RenderReportFile {
        schema_version: RENDER_REPORT_SCHEMA_VERSION,
        contract: RENDER_REPORT_CONTRACT,
        input,
        format,
        dpi,
        total_pages,
        selected_pages,
        font_coverage: coverage.into(),
        font_resolution_complete,
        fonts: font_records,
        issues: channels.issues,
        info: channels.info,
        issue_count: channels.issue_count,
        info_count: channels.info_count,
        issue_log_complete: channels.issue_log_complete,
        issue_sha256: channels.issue_sha256,
        complete: channels.complete,
    };
    let bytes = serde_json::to_vec_pretty(&report)?;
    write_side_json(report_path, "렌더 보고서", &bytes)
}

/// Writes the layout artifact for the selected pages.
///
/// The recording layout pass is run HERE and only when the flag is present, because
/// `layout_document_with_segments` is opt-in: every ordinary render entry point uses a
/// disabled recorder, so a render without `--layout-json` pays nothing. It takes no dpi and
/// knows no output format, which is why the bytes are identical across PNG, SVG, PDF and every
/// `--dpi` by construction rather than by convention.
///
/// The pass's own warnings are discarded: the render that just ran reported the same issues
/// from the same document, and re-reporting them would print every message twice.
fn write_layout(
    layout_path: &Path,
    doc: &hwp_model::Document,
    opts: &hwp_render::RenderOptions,
    selected: &[usize],
) -> anyhow::Result<RenderArtifact> {
    // This store MUST match what `hwp_render::build_display_list` hands the png/svg/pdf paths
    // - `FontStore::new()` plus `opts.font_dirs`, nothing else. Fonts decide line breaking, so
    // a different font set is a different layout and different boxes, and the JSON would then
    // describe a layout that was never drawn with every test still passing. See the "second
    // silent coupling" section of `hwp_cli::render_layout`'s module doc before changing either
    // side.
    let mut store = hwp_render::FontStore::new();
    for dir in &opts.font_dirs {
        store.load_dir(dir);
    }
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let (list, map) =
        hwp_render::layout::layout_document_with_segments(doc, &mut store, &mut warnings);
    let bytes =
        serde_json::to_vec_pretty(&hwp_cli::render_layout::layout_json(&list, &map, selected))?;
    write_side_json(layout_path, "레이아웃 JSON", &bytes)
}

/// Checks that `--receipt` was given everything it binds, before anything is read or written.
fn receipt_paths<'a>(
    receipt: Option<&'a Path>,
    layout: Option<&'a Path>,
    report: Option<&'a Path>,
    format: RenderFormat,
) -> anyhow::Result<Option<ReceiptPaths<'a>>> {
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    if !matches!(format, RenderFormat::Pdf) {
        anyhow::bail!(
            "--receipt는 PDF 렌더에만 쓸 수 있습니다. 출력 확장자를 .pdf로 하거나 --format pdf를 지정하세요"
        );
    }
    let (Some(layout), Some(report)) = (layout, report) else {
        anyhow::bail!(
            "--receipt는 PDF와 함께 레이아웃과 보고서를 묶습니다. --layout-json과 --report를 함께 지정하세요"
        );
    };
    Ok(Some(ReceiptPaths {
        receipt,
        layout,
        report,
    }))
}

/// Refuses a receipt run whose paths cannot work. Reads only, so a refused run changes nothing.
/// The receipt path is settled by name and metadata before any file content is read.
fn check_receipt_paths(
    paths: &ReceiptPaths<'_>,
    input: &Path,
    output: &Path,
) -> anyhow::Result<()> {
    crate::commands::output::reject_same_name(
        "--receipt",
        paths.receipt,
        &[
            ("INPUT", input),
            ("-o", output),
            ("--report", paths.report),
            ("--layout-json", paths.layout),
        ],
    )?;
    for (flag, path) in [
        ("-o", output),
        ("--layout-json", paths.layout),
        ("--report", paths.report),
        ("--receipt", paths.receipt),
    ] {
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let found =
            std::fs::metadata(parent).map_err(|error| hwpx::long_name::explain(error, parent));
        if let Err(error) = &found
            && hwp_cli::path_length::is_length_error(error)
        {
            anyhow::bail!(
                "{flag} 경로가 너무 깁니다 ({}): {error}. 아무 파일도 쓰지 않았습니다. {flag}에 더 짧은 경로를 지정하세요",
                path.display()
            );
        }
        if !found.is_ok_and(|found| found.is_dir()) {
            anyhow::bail!(
                "{flag} 경로의 디렉터리가 없습니다 ({}). 아무 파일도 쓰지 않았습니다. 디렉터리를 만들거나 {flag}에 있는 디렉터리의 경로를 지정하세요",
                parent.display()
            );
        }
    }
    check_receipt_path_is_free(paths.receipt)?;
    crate::commands::output::reject_report_aliases("-o", output, &[("INPUT", input)])?;
    crate::commands::output::reject_report_aliases(
        "--layout-json",
        paths.layout,
        &[("INPUT", input), ("-o", output)],
    )?;
    crate::commands::output::reject_report_aliases(
        "--report",
        paths.report,
        &[
            ("INPUT", input),
            ("-o", output),
            ("--layout-json", paths.layout),
        ],
    )
}

/// A receipt run removes and replaces nothing at `--receipt`, so nothing may be there: not an
/// earlier receipt, an empty file or a link either.
fn check_receipt_path_is_free(path: &Path) -> anyhow::Result<()> {
    match std::fs::symlink_metadata(path)
        .map_err(|error| hwpx::long_name::explain(error, path))
    {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) if hwp_cli::path_length::is_length_error(&error) => {
            Err(anyhow::Error::new(error).context(format!(
                "--receipt 경로가 너무 깁니다 ({}). 아무 파일도 쓰지 않았습니다. --receipt에 더 짧은 파일 이름을 지정하세요",
                path.display()
            )))
        }
        Err(error) => Err(anyhow::Error::new(error).context(format!(
            "--receipt 경로를 확인할 수 없습니다 ({}). 아무 파일도 쓰지 않았습니다. 권한을 확인하거나 --receipt에 다른 경로를 지정하세요",
            path.display()
        ))),
        Ok(_) => anyhow::bail!(
            "--receipt 경로에 이미 파일이나 폴더, 링크가 있습니다 ({}). 있는 것을 지우거나 덮어쓰지 않으며, 아무 파일도 쓰지 않았습니다. --receipt에 새 이름을 지정하거나, 필요 없는 이전 영수증이면 직접 지운 뒤 다시 렌더하세요",
            path.display()
        ),
    }
}

/// The last checks of a receipt run before its first file is published. The PDF, the layout and the
/// report replace what is at their paths, so none of them may share a name with the receipt on its
/// volume: a file that another process puts there during the run would be replaced with them.
fn stage_receipt(
    paths: &ReceiptPaths<'_>,
    output: &Path,
) -> anyhow::Result<crate::commands::output::NewFile> {
    check_receipt_path_is_free(paths.receipt)?;
    let staged = crate::commands::output::NewFile::stage(paths.receipt).map_err(|error| {
        let advice = if crate::commands::output::staging_name_too_long(&error) {
            "이름이 너무 깁니다. --receipt에 더 짧은 파일 이름을 지정하세요"
        } else {
            "디렉터리의 쓰기 권한과 남은 공간을 확인하거나, --receipt에 다른 디스크의 경로를 지정하세요"
        };
        error.context(format!(
            "--receipt 파일을 만들 준비를 하지 못했습니다 ({}). 아무 파일도 쓰지 않았습니다. {advice}",
            paths.receipt.display()
        ))
    })?;
    for (flag, path) in [
        ("-o", output),
        ("--layout-json", paths.layout),
        ("--report", paths.report),
    ] {
        if name_failed_file(staged.shares_name_with(path), false, flag, path)? {
            anyhow::bail!(
                "--receipt 경로가 {flag} 경로와 같은 파일입니다 (파일시스템이 같은 이름으로 취급): {}. 아무 파일도 쓰지 않았습니다. --receipt에 다른 이름을 지정하세요",
                paths.receipt.display()
            );
        }
    }
    Ok(staged)
}

/// Names the flag of a file that failed in a receipt run or for its long name, and what to do.
/// Other failures keep their message.
fn name_failed_file<T>(
    result: anyhow::Result<T>,
    in_receipt_run: bool,
    flag: &str,
    path: &Path,
) -> anyhow::Result<T> {
    result.map_err(|error| {
        let too_long = crate::commands::output::staging_name_too_long(&error);
        if !in_receipt_run && !too_long {
            return error;
        }
        let failed = if in_receipt_run {
            "쓰지 못해 영수증을 남기지 않았습니다"
        } else {
            "쓰지 못했습니다"
        };
        let advice = if too_long {
            format!("이름이 너무 깁니다. {flag}에 더 짧은 파일 이름을 지정하세요")
        } else {
            "경로가 쓸 수 있는 파일인지와 남은 공간을 확인하고 다시 렌더하세요".to_string()
        };
        error.context(format!(
            "{flag} 파일을 {failed} ({}). {advice}",
            path.display()
        ))
    })
}

/// Publishes the receipt last, after reading the three files back: a file another process
/// replaced in between is refused instead of being bound to this render. A replacement after the
/// read back is not seen here. Callers verify the files again when they use them.
/// A parent directory sync failure after publication is a warning. Reporting it is best effort.
fn write_receipt(
    paths: &ReceiptPaths<'_>,
    new_receipt: crate::commands::output::NewFile,
    output: &Path,
    receipt: &RenderReceiptFile,
) -> anyhow::Result<Option<String>> {
    let published = [
        ("-o", output, &receipt.output),
        ("--layout-json", paths.layout, &receipt.layout),
        ("--report", paths.report, &receipt.report),
    ];
    for (flag, path, artifact) in published {
        let found = File::open(path)
            .and_then(|file| hash_at_most(file, artifact.bytes.saturating_add(1)))
            .with_context(|| {
                format!(
                    "{flag} 결과를 다시 읽을 수 없어 영수증을 쓰지 않았습니다 ({}). 다른 작업이 같은 경로를 쓰는지 확인하고 다시 렌더하세요",
                    path.display()
                )
            })?;
        if found != *artifact {
            anyhow::bail!(
                "{flag} 결과가 기록한 뒤 바뀌어 영수증을 쓰지 않았습니다 ({}). 다른 작업이 같은 경로를 쓰는지 확인하고 다시 렌더하세요",
                path.display()
            );
        }
    }
    let bytes = serde_json::to_vec_pretty(receipt)?;
    new_receipt.publish(&bytes).with_context(|| {
        format!(
            "영수증을 쓰지 못해 --receipt 경로에 아무것도 남기지 않았습니다 ({}). 이번에 쓴 PDF와 레이아웃, 보고서는 그대로 있습니다. 렌더하는 동안 같은 이름의 파일이 생겼는지와 디렉터리의 쓰기 권한, 남은 공간을 확인하고 다시 렌더하세요",
            paths.receipt.display()
        )
    })
}

/// Writes one JSON side file atomically and returns the identity of what it published.
fn write_side_json(path: &Path, what: &str, bytes: &[u8]) -> anyhow::Result<RenderArtifact> {
    crate::commands::output::write_validated(
        crate::commands::output::Emitted::Other,
        path,
        None,
        |staged| {
            let mut file = File::create(staged)?;
            file.write_all(bytes)?;
            file.flush()?;
            Ok(())
        },
        |staged, _| {
            let written = std::fs::read(staged)?;
            if written != bytes {
                anyhow::bail!("{what} 검증 중 바이트 불일치: {}", staged.display());
            }
            let parsed: serde_json::Value = serde_json::from_slice(&written)
                .map_err(|error| anyhow::anyhow!("{what} 검증 실패: {error}"))?;
            if !parsed.is_object() {
                anyhow::bail!("{what}: JSON 객체가 아닙니다");
            }
            Ok(())
        },
    )?;
    Ok(RenderArtifact::of(bytes))
}

/// After the render outputs are published: neither side file may reach one of them.
fn ensure_reports_not_published<'a>(
    report_path: Option<&Path>,
    layout_path: Option<&Path>,
    outputs: impl IntoIterator<Item = &'a Path>,
) -> anyhow::Result<()> {
    let published: Vec<(&str, &Path)> = outputs.into_iter().map(|path| ("-o", path)).collect();
    for (flag, path) in [("--report", report_path), ("--layout-json", layout_path)] {
        if let Some(path) = path {
            crate::commands::output::reject_report_over_published(flag, path, &published)?;
        }
    }
    Ok(())
}

/// The layout JSON is written before the render report, which may not reach it either.
fn ensure_report_not_on_layout(
    report_path: &Path,
    layout_path: Option<&Path>,
) -> anyhow::Result<()> {
    let published: Vec<(&str, &Path)> = layout_path
        .map(|path| ("--layout-json", path))
        .into_iter()
        .collect();
    crate::commands::output::reject_report_over_published("--report", report_path, &published)
}

/// The destination vetting both `--report` and `--layout-json` route through: a published
/// side file may never alias the input document, any render output or the other side file, so it
/// cannot clobber the thing it describes.
fn ensure_report_destination<'a>(
    flag: &str,
    path: &Path,
    input: &Path,
    outputs: impl IntoIterator<Item = &'a Path>,
    other_report: Option<&Path>,
) -> anyhow::Result<()> {
    let mut others = vec![("INPUT", input)];
    others.extend(outputs.into_iter().map(|output| ("-o", output)));
    others.extend(other_report.map(|report| ("--report", report)));
    crate::commands::output::reject_report_aliases(flag, path, &others)
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn validated_dpi(dpi: f64) -> anyhow::Result<f32> {
    let min = f64::from(hwp_render::MIN_DPI);
    let max = f64::from(hwp_render::MAX_DPI);
    if !dpi.is_finite() || !(min..=max).contains(&dpi) {
        anyhow::bail!("DPI는 유한한 {min}..={max} 범위여야 합니다: {dpi}");
    }
    hwp_render::validate_dpi(dpi as f32).map_err(Into::into)
}

pub(crate) fn publish_render_set(
    outputs: &[(PathBuf, Vec<u8>)],
    input: &Path,
) -> anyhow::Result<()> {
    if let Some(warning) = crate::commands::output::write_validated_files(outputs, Some(input))? {
        eprintln!("경고: {warning}");
    }
    Ok(())
}

pub(crate) fn write_render_bytes(
    destination: &Path,
    input: &Path,
    bytes: &[u8],
) -> anyhow::Result<()> {
    crate::commands::output::write_validated(
        crate::commands::output::Emitted::Other,
        destination,
        Some(input),
        |staged| {
            std::fs::write(staged, bytes)?;
            Ok(())
        },
        |staged, _| {
            let written = std::fs::read(staged)?;
            if written != bytes {
                anyhow::bail!("렌더 출력 검증 중 바이트 불일치: {}", staged.display());
            }
            Ok(())
        },
    )
}

/// Report/diagnostic name of a raster format. Only the raster arm calls this.
fn raster_format_name(format: RenderFormat) -> &'static str {
    match format {
        RenderFormat::Jpeg => "jpeg",
        RenderFormat::Webp => "webp",
        _ => "png",
    }
}

/// Encode one already-rendered page. Both arms consume the `Pixmap` the budgeted raster path
/// produced (`MAX_RASTER_DIMENSION` / `MAX_RASTER_PIXELS` / `MAX_TOTAL_RASTER_PIXELS` are charged
/// upstream in `hwp-render`), so no second raster path exists.
fn encode_raster(pixmap: &tiny_skia::Pixmap, format: RenderFormat) -> anyhow::Result<Vec<u8>> {
    match format {
        RenderFormat::Jpeg => {
            // JPEG carries no alpha, so composite onto opaque white first. The pixel source is
            // `take_demultiplied()` (straight RGBA8); `data()` is premultiplied and would darken
            // anti-aliased edges.
            let (width, height) = (pixmap.width(), pixmap.height());
            let rgba = pixmap.clone().take_demultiplied();
            let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
            for px in rgba.as_chunks::<4>().0 {
                let a = f32::from(px[3]) / 255.0;
                for &channel in &px[..3] {
                    rgb.push((f32::from(channel) * a + 255.0 * (1.0 - a)).round() as u8);
                }
            }
            let mut out = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY)
                .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)?;
            Ok(out)
        }
        RenderFormat::Webp => {
            // WebP carries alpha, so no white compositing: the straight RGBA8 buffer goes in as
            // is. `image`'s WebP encoder is VP8L lossless only - that is the encoder's single
            // mode, not a quality preference, so there is no knob to look for here.
            let (width, height) = (pixmap.width(), pixmap.height());
            let rgba = pixmap.clone().take_demultiplied();
            let mut out = Vec::new();
            image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(
                &rgba,
                width,
                height,
                image::ExtendedColorType::Rgba8,
            )?;
            Ok(out)
        }
        _ => pixmap
            .encode_png()
            .map_err(|error| anyhow::anyhow!("{error}")),
    }
}

fn report(report: &hwp_render::RenderIssueReport, policy: &OutputPolicy) {
    for issue in &report.info {
        policy.diagnostic(Label::RenderDiagnostics, &issue.to_string());
    }
    for issue in &report.issues {
        policy.warning(Label::RenderDiagnostics, &issue.to_string());
    }
    let coverage = report.font_coverage();
    if coverage.matched > 0 || !coverage.substitution_free() {
        let detail = format!(
            "matched={} substituted={} missing={} subset_fallback={}",
            coverage.matched, coverage.substituted, coverage.missing, coverage.subset_fallback
        );
        policy.diagnostic(Label::FontCoverage, &detail);
    }
    if !coverage.substitution_free() {
        let message = match policy.language() {
            Lang::En => {
                "Font substitution or resolution failure. Use matching fonts before publishing parity results (F1 gate)."
            }
            Lang::Ko => {
                "글꼴 대체 또는 해결 실패가 발생했습니다. 일치하는 글꼴로 다시 렌더한 뒤 패리티 결과를 게시하세요(F1 게이트)."
            }
        };
        policy.warning(Label::FontCoverage, message);
    }
    if !report.complete {
        let message = match policy.language() {
            Lang::En => "The render issue log is incomplete",
            Lang::Ko => "렌더 진단 기록이 불완전합니다",
        };
        policy.warning(Label::RenderDiagnostics, message);
    }
}

fn infer_format(output: &Path) -> RenderFormat {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("svg") => RenderFormat::Svg,
        Some("pdf") => RenderFormat::Pdf,
        Some("jpg" | "jpeg") => RenderFormat::Jpeg,
        Some("webp") => RenderFormat::Webp,
        _ => RenderFormat::Png,
    }
}

/// Per-page output path: `<stem>-<N>.<ext>` for multiple pages, the path as-is for a single page.
/// MCP render output_path filenames follow the same rule.
pub(crate) fn page_path(base: &Path, page: usize, multi: bool) -> PathBuf {
    if multi {
        numbered_path(base, page)
    } else {
        base.to_path_buf()
    }
}

/// "all" | "3" | "1-5" to a list of 1-based page numbers.
pub(crate) fn parse_pages(spec: &str, total: usize) -> anyhow::Result<Vec<usize>> {
    if total == 0 {
        anyhow::bail!("렌더링된 페이지가 없습니다");
    }
    let pages: Vec<usize> = if spec.eq_ignore_ascii_case("all") {
        (1..=total).collect()
    } else if let Some((a, b)) = spec.split_once('-') {
        let (a, b): (usize, usize) = (a.trim().parse()?, b.trim().parse()?);
        (a..=b.min(total)).collect()
    } else {
        vec![spec.trim().parse()?]
    };
    if pages.is_empty() || pages.iter().any(|&p| p == 0 || p > total) {
        anyhow::bail!("페이지 범위가 잘못되었습니다 (문서: {total}쪽, 요청: {spec})");
    }
    Ok(pages)
}

/// A per-page path of the form out.png to out-3.png.
fn numbered_path(base: &Path, page: usize) -> PathBuf {
    let stem = base.file_stem().and_then(|s| s.to_str()).unwrap_or("page");
    let ext = base.extension().and_then(|s| s.to_str()).unwrap_or("png");
    base.with_file_name(format!("{stem}-{page}.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The path was free when the run checked it, and another process took it while the run drew.
    /// #1072: only a name that is too long gets the advice to shorten it.
    #[test]
    fn a_failure_other_than_a_long_name_keeps_its_advice() {
        let failed = |in_receipt_run| {
            let result: anyhow::Result<()> = Err(anyhow::anyhow!("원인"));
            let error = name_failed_file(result, in_receipt_run, "-o", Path::new("a.pdf"));
            format!("{:#}", error.unwrap_err())
        };
        assert_eq!(failed(false), "원인");
        let in_receipt_run = failed(true);
        assert!(in_receipt_run.contains("남은 공간"), "{in_receipt_run}");
        assert!(in_receipt_run.ends_with(": 원인"), "{in_receipt_run}");
        assert!(!in_receipt_run.contains("더 짧은"), "{in_receipt_run}");
    }

    #[test]
    fn a_receipt_path_taken_during_the_render_keeps_its_file() {
        let dir =
            std::env::temp_dir().join(format!("hwp-cli-receipt-taken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| {
            let path = dir.join(name);
            std::fs::write(&path, name).unwrap();
            path
        };
        let (output, layout, report) = (file("o.pdf"), file("l.json"), file("r.json"));
        let taken = dir.join("receipt.json");
        let paths = ReceiptPaths {
            receipt: &taken,
            layout: &layout,
            report: &report,
        };
        let staged = stage_receipt(&paths, &output).unwrap();
        file("receipt.json");
        let written = write_receipt(
            &paths,
            staged,
            &output,
            &RenderReceiptFile {
                schema_version: RENDER_RECEIPT_SCHEMA_VERSION,
                contract: RENDER_RECEIPT_CONTRACT,
                renderer: RenderReceiptRenderer {
                    name: "ahwp",
                    version: "0",
                },
                input: RenderInputReport {
                    format: "hwpx",
                    bytes: 0,
                    sha256: String::new(),
                },
                output: RenderArtifact::of(b"o.pdf"),
                layout: RenderArtifact::of(b"l.json"),
                report: RenderArtifact::of(b"r.json"),
                dpi: 96.0,
                total_pages: 1,
                selected_pages: vec![1],
                font_coverage: hwp_render::FontCoverage::default().into(),
                font_outcomes: RenderFontOutcomes::default(),
                font_resolution_complete: true,
            },
        );
        let kept = std::fs::read(&taken).unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        let error = format!("{:#}", written.unwrap_err());
        assert!(
            error.contains("--receipt 경로에 아무것도 남기지 않았습니다"),
            "{error}"
        );
        assert_eq!(kept, b"receipt.json");
        // The private directory of the unpublished receipt is gone.
        assert_eq!(left, ["l.json", "o.pdf", "r.json", "receipt.json"]);
    }

    /// The aggregate coverage can call a render free of substitutions while one request drew single
    /// glyphs from another font. The receipt has to show that request.
    #[test]
    fn a_receipt_counts_the_fonts_a_clean_aggregate_hides() {
        let font = |outcome| hwp_render::FontResolution {
            requested: "A".into(),
            requested_bold: false,
            resolved: None,
            resolved_sha256: None,
            resolved_face_index: None,
            outcome,
        };
        let counts = font_outcomes(&[
            font(hwp_render::FontResolutionOutcome::Matched),
            font(hwp_render::FontResolutionOutcome::CoverageSubstituted),
            font(hwp_render::FontResolutionOutcome::Missing),
            font(hwp_render::FontResolutionOutcome::Missing),
        ]);
        assert_eq!(
            counts,
            RenderFontOutcomes {
                matched: 1,
                substituted: 0,
                missing: 2,
                coverage_substituted: 1,
            }
        );
    }

    #[test]
    fn hashing_stops_at_the_limit() {
        let grown = hash_at_most(&b"0123456789"[..], 4).unwrap();
        assert_eq!(grown, RenderArtifact::of(b"0123"));
    }
}
