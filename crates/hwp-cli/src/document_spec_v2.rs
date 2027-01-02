//! DocumentSpec 2.x rich-visual extension.
//!
//! Version 2 wraps a DocumentSpec v1 document and adds
//! target-aware visual objects. Every fallback is explicit, deterministic, and
//! recorded with stable capability reasons and distinct semantic/media hashes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

mod placement;
pub use placement::{
    FloatingMode, FloatingPlacement, HorizontalAlign, HorizontalPosition, PlacementAnchor,
    PlacementWrap, VerticalPosition, VisualPlacement,
};
mod shapes;
pub use shapes::{
    ArrowHead, BorderStyle, GroupChild, GroupSpec, ShapeBorder, ShapeGradient, ShapeKindSpec,
    ShapeSpec, ShapeText, VerticalAlign,
};

use crate::document_spec::{
    self, BodyTable, CompiledSpec, ComposeError, DocumentSpec, SpecInputFormat, SpecIssue,
};

const MAX_VISUALS: usize = 1_000;
const MAX_VISUAL_TEXT: usize = 32_768;
const MAX_ASSET_PATH_CHARS: usize = 4_096;
const MAX_ASSET_PATH_BYTES: usize = 4_096;
const MAX_VISUAL_DIMENSION_MM: f32 = 500.0;
const MAX_RASTER_DIMENSION: u32 = 4_096;
const MAX_RASTER_PIXELS: u64 = 16_777_216;
const MAX_TOTAL_RASTER_PIXELS: u64 = 67_108_864;
const MAX_SVG_RENDER_WORK: u64 = 200_000_000;
const MAX_TOTAL_SVG_RENDER_WORK: u64 = 400_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpecVersionV2 {
    #[serde(rename = "2.0")]
    V2,
    #[serde(rename = "2.1")]
    V21,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSpecV2 {
    pub version: SpecVersionV2,
    /// An unchanged DocumentSpec 1.0 document.
    pub document: DocumentSpec,
    #[serde(default)]
    pub visuals: Vec<VisualSpec>,
    /// Default placement for tables without a block-level override (#296, #884).
    #[serde(default)]
    pub tables: TableDefaultsSpec,
    /// Opt-in report blocks (#620). Headings are paragraphs whose style is named `개요 N`
    /// (declare such styles in `document.styles`).
    #[serde(default)]
    pub report_blocks: ReportBlocksSpec,
}

/// `report_blocks` (#620). Every key is off by default, which leaves the output unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportBlocksSpec {
    /// Front table of contents over the `개요 2`/`개요 3` headings, with page numbers from a
    /// layout pass; body pages restart at 1 after it. Reserves the empty body paragraph 0 of
    /// section 0, heading or not: a floating visual goes to the first text paragraph instead.
    #[serde(default)]
    pub toc: bool,
    /// Table of contents after the front matter, for the body sections only (2.1, #885).
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub body_toc: Option<BodyTocSpec>,
    /// Each `개요 3` heading of the form `N. Title` becomes a 1x3 section strip.
    #[serde(default)]
    pub section_strips: bool,
}

/// `report_blocks.body_toc` (#885): the numbered body, as the first and last of its
/// `document.sections` ids. The contents stand on a page of their own at the end of the section
/// before it, list the `개요 2`/`개요 3` headings of the body, and the body counts from page 1
/// through all of its sections. Unlike `toc`, nothing here is best effort: a body without a
/// heading, or contents that do not fit one page, fail the compose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyTocSpec {
    pub first_section: String,
    pub last_section: String,
}

/// Document-level table defaults (#296). Every key is optional; omitted keys keep the
/// v1-compiled values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableDefaultsSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<TablePlacementSpec>,
}

pub use crate::document_spec::TablePlacementSpec;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualSpec {
    pub id: String,
    pub location: VisualLocation,
    #[serde(default)]
    pub policy: VisualPolicyByTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Required accessible alternative. The target document receives a
    /// human-readable description derived from title + alt; the pair remains
    /// separate only in the report and is not claimed to be reversible.
    pub alt: String,
    pub width_mm: f32,
    pub height_mm: f32,
    #[serde(default)]
    pub placement: VisualPlacement,
    pub content: VisualContent,
}

/// Where a visual goes: a body paragraph or, in version 2.1, a paragraph of a table cell (images
/// only) or of a header or footer (floating visuals only). Exactly one of `paragraph`, `cell`,
/// `header` and `footer` is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualLocation {
    /// Zero-based section of the compiled document.
    pub section: usize,
    /// Zero-based body paragraph of the compiled section.
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub paragraph: Option<usize>,
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub cell: Option<CellLocation>,
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub header: Option<HeaderFooterLocation>,
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub footer: Option<HeaderFooterLocation>,
}

impl VisualLocation {
    /// The stated header or footer: its field name, its control id and the target within it.
    fn header_footer(&self) -> Option<(&'static str, [u8; 4], HeaderFooterLocation)> {
        let header = self.header.map(|target| ("header", *b"head", target));
        header.or_else(|| self.footer.map(|target| ("footer", *b"foot", target)))
    }
}

/// Reads an optional field that may be left out but, as in the schema, may not be null.
fn stated<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// A paragraph of a table cell. All indices are zero-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellLocation {
    /// The authored id of a body table, used once in the section.
    pub table: String,
    /// Grid row and column where the cell starts. A merged cell is named by its top left corner.
    pub row: usize,
    pub column: usize,
    pub paragraph: usize,
}

/// A paragraph of one of the section's headers or footers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderFooterLocation {
    #[serde(default)]
    pub pages: HeaderFooterPages,
    /// Zero-based paragraph of that header or footer.
    pub paragraph: usize,
}

/// The pages a header or footer is shown on, by the name the section gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeaderFooterPages {
    #[default]
    Default,
    Odd,
    Even,
}

impl HeaderFooterPages {
    fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Odd => "odd",
            Self::Even => "even",
        }
    }

    /// The first four bytes of the header or footer control.
    fn apply(self) -> [u8; 4] {
        let value: u32 = match self {
            Self::Default => 0,
            Self::Even => 1,
            Self::Odd => 2,
        };
        value.to_le_bytes()
    }
}

/// A [`VisualLocation`] found in the compiled document.
#[derive(Clone, Copy)]
struct ResolvedLocation {
    section: usize,
    /// The body paragraph, or the one that holds the table, header or footer.
    paragraph: usize,
    place: Place,
    /// Distance of a floating visual from its anchor's left and top edge, in HWPUNIT.
    offset: (i32, i32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Body,
    /// Index into `Table::cells`, and the paragraph within that cell.
    Cell(usize, usize),
    /// Named by its content, not by its control index: attaching a picture moves the indices.
    HeaderFooter {
        ctrl_id: [u8; 4],
        pages: HeaderFooterPages,
        paragraph: usize,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualPolicy {
    #[default]
    RequiredNative,
    PreferNative,
    ForceVisualFallback,
}

/// Per-target policy. An omitted map or omitted target fails closed to
/// `required_native`; choosing fallback is therefore always explicit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisualPolicyByTarget {
    #[serde(default)]
    pub hwp: VisualPolicy,
    #[serde(default)]
    pub hwpx: VisualPolicy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum VisualContent {
    Chart {
        data: Box<hwp_model::ChartData>,
    },
    Image {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crop: Option<CropSpec>,
        #[serde(default)]
        rotation: Rotation,
    },
    Svg {
        path: PathBuf,
    },
    TextBox {
        text: String,
        #[serde(default = "default_fill")]
        fill: String,
        #[serde(default = "default_border")]
        border: String,
    },
    Shape(Box<ShapeSpec>),
    Group(GroupSpec),
}

fn default_fill() -> String {
    "#F2F4F7".to_string()
}

fn default_border() -> String {
    "#344054".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CropSpec {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rotation {
    #[default]
    #[serde(rename = "0")]
    Deg0,
    #[serde(rename = "90")]
    Deg90,
    #[serde(rename = "180")]
    Deg180,
    #[serde(rename = "270")]
    Deg270,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualRepresentation {
    Native,
    VisualFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisualDimensions {
    pub width_mm: f32,
    pub height_mm: f32,
    pub width_px: u32,
    pub height_px: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VisualReport {
    pub id: String,
    pub kind: String,
    pub requested_policy: VisualPolicy,
    pub resolved_representation: VisualRepresentation,
    pub target_format: String,
    pub capability_reason: String,
    pub semantic_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sanitized_svg_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    pub dimensions: VisualDimensions,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeReportV2 {
    pub schema_version: SpecVersionV2,
    pub base_schema_version: document_spec::SpecVersion,
    pub dry_run: bool,
    pub deterministic: bool,
    pub target_format: String,
    pub sections: usize,
    pub paragraphs: usize,
    pub tables: usize,
    pub images: usize,
    pub equations: usize,
    pub fields: usize,
    pub visuals: Vec<VisualReport>,
    pub warnings: Vec<String>,
}

pub struct CompiledSpecV2 {
    pub document: hwp_model::Document,
    pub report: ComposeReportV2,
    pub body_sources: document_spec::BodySources,
    /// The contents `report_blocks.body_toc` inserted, with placeholder page numbers.
    pub body_toc: Option<hwp_convert::report_blocks::TocPlan>,
}

pub fn parse_spec_v2(input: &str, format: SpecInputFormat) -> Result<DocumentSpecV2, ComposeError> {
    document_spec::parse_wire(input, format, true)
}

pub fn compile_spec_v2(
    spec: &DocumentSpecV2,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    roots: &[PathBuf],
) -> Result<CompiledSpecV2, ComposeError> {
    compile_spec_v2_with_fonts(spec, base_dir, output, dry_run, roots, None)
}

/// Keep MCP rendering isolated to the caller's font files, including an empty set.
pub fn compile_spec_v2_with_fonts(
    spec: &DocumentSpecV2,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    roots: &[PathBuf],
    font_files: Option<&[PathBuf]>,
) -> Result<CompiledSpecV2, ComposeError> {
    let target = TargetFormat::from_output(output)?;
    // `validate_v2` reports what is wrong with the range, once the base document compiles.
    let body = body_toc_range(spec, &mut Vec::new());
    let CompiledSpec {
        mut document,
        report: base_report,
        mut body_tables,
        body_sources,
    } = document_spec::compile_spec_with_options(
        &spec.document,
        base_dir,
        output,
        dry_run,
        false,
        roots,
        document_spec::CompileOptions {
            placement: spec.tables.placement,
            continued_numbers: body.clone().unwrap_or_default(),
        },
        "$.document",
    )
    .map_err(under_document)?;
    // Every target is found before any visual or generated report block is added.
    let sources = &spec.document.sections;
    let spec_columned: Vec<bool> = sources.iter().map(|s| s.multi_column()).collect();
    let in_columned_entry = |section: usize| {
        body_sources
            .spec_section(section, 0)
            .is_some_and(|from| spec_columned[from])
    };
    let locations = validate_v2(spec, base_dir, &document, &body_tables, &in_columned_entry)?;
    refuse_report_blocks_in_columns(&spec.report_blocks, &document)?;

    let mut warnings: Vec<String> = base_report
        .warnings
        .iter()
        .map(|warning| {
            // Only the path right after the lead. Any other `$` can be part of a name the author
            // chose, so it stays.
            let lead = document_spec::CHART_LABEL_POSITION;
            warning.replacen(&format!("{lead}$."), &format!("{lead}$.document."), 1)
        })
        .collect();
    let mut chart_fonts = hwp_render::ChartFonts::new(font_files);
    let mut reports = Vec::with_capacity(spec.visuals.len());
    let mut assets = AssetStore::new(base_dir, roots);
    let mut checked = BTreeSet::new();
    for (index, (visual, location)) in spec.visuals.iter().zip(locations).enumerate() {
        let report = compile_visual(
            &mut document,
            &spec.document.styles,
            visual,
            location,
            in_columned_entry(location.section),
            index,
            target,
            &mut assets,
            &mut chart_fonts,
            &mut warnings,
        )?;
        refuse_visual_in_columns(
            spec,
            &document,
            &spec_columned,
            &body_sources,
            (index, location),
            &mut checked,
        )?;
        reports.push(report);
    }
    // A visual in a cell can rule out the heights the base table was compiled with.
    for anchor in &mut body_tables {
        let paragraph = &mut document.sections[anchor.section].paragraphs[anchor.paragraph];
        for control in &mut paragraph.controls {
            if let hwp_model::Control::Table(table) = control {
                document_spec::restore_raised_cells(table, &mut anchor.raised_cells);
            }
        }
    }
    let strips = if !spec.report_blocks.section_strips {
        0
    } else if spec.report_blocks.toc {
        // The output of `toc` stays as it was, also on a narrow page.
        hwp_convert::report_blocks::apply_section_strips(&mut document)
    } else {
        // A strip stays inside a page narrower than the one it is made for, and beside a column it
        // is as wide as a line there (#984).
        let width = |section: usize, paragraph: usize| {
            let line = body_sources.line_width(section, paragraph);
            if in_columned_entry(section) {
                line
            } else {
                line.min(hwp_convert::report_blocks::STRIP_WIDTH)
            }
        };
        refuse_strips_without_room(&document, &body_sources, &width, &in_columned_entry)
            .map_err(under_document)?;
        let count = hwp_convert::report_blocks::apply_section_strips_with(&mut document, width);
        refuse_wide_strip_titles(
            &document,
            &body_sources,
            &in_columned_entry,
            &mut chart_fonts,
        )
        .map_err(under_document)?;
        count
    };
    let body_toc = match body {
        Some(body) => {
            // A section break in a block gives one entry several sections.
            let mut compiled = (0..document.sections.len()).filter(|&section| {
                body_sources
                    .spec_section(section, 0)
                    .is_some_and(|from| body.contains(&from))
            });
            let first = compiled.next().unwrap_or_default();
            let last = compiled.next_back().unwrap_or(first);
            let plan = hwp_convert::report_blocks::insert_body_toc(&mut document, first..last + 1)
                .map_err(|reason| match reason {
                    hwp_convert::report_blocks::BodyTocError::MissingLabel {
                        section,
                        paragraph,
                    } => under_document(compile_error(
                        body_sources.path(section, paragraph),
                        reason.to_string(),
                    )),
                    hwp_convert::report_blocks::BodyTocError::Invalid(message) => {
                        compile_error("$.report_blocks.body_toc", message)
                    }
                })?;
            Some(plan)
        }
        None => None,
    };
    // Counted here, so the report has the strips, the contents and the text of native shapes too.
    let paragraphs = document_spec::count_document_paragraphs(&document);
    let toc_tables = usize::from(body_toc.is_some());
    document.meta.source_format = "document-spec-v2".to_string();
    document.meta.source_version = match spec.version {
        SpecVersionV2::V2 => "2.0",
        SpecVersionV2::V21 => "2.1",
    }
    .into();
    Ok(CompiledSpecV2 {
        document,
        body_sources,
        body_toc,
        report: ComposeReportV2 {
            schema_version: spec.version,
            base_schema_version: document_spec::SpecVersion::V1,
            dry_run,
            deterministic: true,
            target_format: target.name().to_string(),
            sections: base_report.sections,
            paragraphs,
            tables: base_report.tables + strips + toc_tables,
            images: base_report.images
                + reports
                    .iter()
                    .filter(|report| {
                        report.kind == "image"
                            || report.resolved_representation
                                == VisualRepresentation::VisualFallback
                    })
                    .count(),
            equations: base_report.equations,
            fields: base_report.fields,
            visuals: reports,
            warnings,
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetFormat {
    Hwp,
    Hwpx,
}

impl TargetFormat {
    fn from_output(output: &Path) -> Result<Self, ComposeError> {
        match output
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("hwp") => Ok(Self::Hwp),
            Some("hwpx") => Ok(Self::Hwpx),
            _ => Err(validation_issue(
                "unsupported_output_format",
                "$.output",
                "DocumentSpec 2.x output must be .hwp or .hwpx",
            )),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Hwp => "hwp",
            Self::Hwpx => "hwpx",
        }
    }

    fn policy(self, policies: VisualPolicyByTarget) -> VisualPolicy {
        match self {
            Self::Hwp => policies.hwp,
            Self::Hwpx => policies.hwpx,
        }
    }
}

struct AssetStore<'a> {
    base_dir: &'a Path,
    /// MCP sandbox allowed roots (canonicalized). When empty, asset paths get no extra check.
    roots: &'a [PathBuf],
    by_path: BTreeMap<PathBuf, Rc<[u8]>>,
    by_hash: BTreeMap<[u8; 32], Rc<[u8]>>,
    total_bytes: u64,
    svg_render_work: u64,
}

struct SvgAsset {
    source_sha256: String,
    sanitized_sha256: String,
    canonical: String,
}

impl<'a> AssetStore<'a> {
    fn new(base_dir: &'a Path, roots: &'a [PathBuf]) -> Self {
        Self {
            base_dir,
            roots,
            by_path: BTreeMap::new(),
            by_hash: BTreeMap::new(),
            total_bytes: 0,
            svg_render_work: 0,
        }
    }

    /// Counts a picture this compose pass drew itself against the asset byte budget.
    fn count_picture(&mut self, png: &[u8], kind: &str, path: &str) -> Result<(), ComposeError> {
        let (size, most) = (png.len() as u64, document_spec::MAX_ASSET_BYTES);
        self.total_bytes = self.total_bytes.saturating_add(size);
        let (total, most_total) = (self.total_bytes, document_spec::MAX_TOTAL_ASSET_BYTES);
        let message = if size > most {
            format!("{kind} is {size} bytes; maximum is {most}. Make the visual smaller or simpler")
        } else if total > most_total {
            format!(
                "{kind} brings the visual assets to {total} bytes; maximum is {most_total}. Use fewer or smaller visuals"
            )
        } else {
            return Ok(());
        };
        Err(compile_error(path, message))
    }

    fn read_asset(
        &mut self,
        asset: &Path,
        issue_path: &str,
        max_bytes: u64,
    ) -> Result<Rc<[u8]>, ComposeError> {
        if let Some(bytes) = self.by_path.get(asset) {
            if bytes.len() as u64 > max_bytes {
                return Err(compile_error(issue_path, "asset exceeds the byte budget"));
            }
            return Ok(Rc::clone(bytes));
        }
        let snapshot = crate::asset_snapshot::read_contained_with_roots(
            self.base_dir,
            asset,
            max_bytes,
            self.roots,
        )
        .map_err(|error| {
            compile_error(
                issue_path,
                format!("asset_snapshot_{}: {error}", error.code.as_str()),
            )
        })?;
        // Equal files under several names are held once, as the budget counts them.
        let bytes = if let Some(held) = self.by_hash.get(&snapshot.sha256) {
            Rc::clone(held)
        } else {
            self.total_bytes = self.total_bytes.saturating_add(snapshot.data.len() as u64);
            if self.total_bytes > document_spec::MAX_TOTAL_ASSET_BYTES {
                return Err(compile_error(
                    issue_path,
                    "visual assets exceed the aggregate byte budget",
                ));
            }
            let bytes = Rc::<[u8]>::from(snapshot.data);
            self.by_hash.insert(snapshot.sha256, Rc::clone(&bytes));
            bytes
        };
        self.by_path.insert(asset.to_path_buf(), Rc::clone(&bytes));
        Ok(bytes)
    }

    fn read_valid_raster(
        &mut self,
        asset: &Path,
        issue_path: &str,
    ) -> Result<Rc<[u8]>, ComposeError> {
        let bytes = self.read_asset(asset, issue_path, document_spec::MAX_ASSET_BYTES)?;
        image_mime(&bytes)
            .map_err(|_| compile_error(issue_path, "unsupported raster image type"))?;
        let (width, height) = hwp_convert::image_pixel_size(&bytes)
            .filter(|(width, height)| *width > 0 && *height > 0)
            .ok_or_else(|| compile_error(issue_path, "raster header has no valid dimensions"))?;
        if width > MAX_RASTER_DIMENSION
            || height > MAX_RASTER_DIMENSION
            || u64::from(width) * u64::from(height) > MAX_RASTER_PIXELS
        {
            return Err(compile_error(
                issue_path,
                "raster dimensions exceed the pixel budget",
            ));
        }
        image::load_from_memory(&bytes)
            .map_err(|_| compile_error(issue_path, "raster image decode failed"))?;
        Ok(bytes)
    }

    fn read_sanitized_svg(
        &mut self,
        asset: &Path,
        issue_path: &str,
        output_pixels: u64,
    ) -> Result<SvgAsset, ComposeError> {
        let bytes = self.read_asset(asset, issue_path, hwp_convert::svg::MAX_SVG_BYTES as u64)?;
        let source_sha256 = sha256_hex(&bytes);
        let source = std::str::from_utf8(&bytes)
            .map_err(|_| compile_error(issue_path, "SVG must be UTF-8"))?;
        let sanitized = sanitize_svg_with_stats(source)?;
        if sanitized.canonical.len() > hwp_convert::svg::MAX_SVG_BYTES {
            return Err(compile_error(
                issue_path,
                "canonical SVG exceeds the byte budget",
            ));
        }
        let work = (sanitized.elements as u64)
            .saturating_add(sanitized.geometry_tokens as u64)
            .saturating_mul(output_pixels);
        if work > MAX_SVG_RENDER_WORK {
            return Err(compile_error(
                issue_path,
                "SVG complexity exceeds the per-item render-work budget",
            ));
        }
        self.svg_render_work = self.svg_render_work.saturating_add(work);
        if self.svg_render_work > MAX_TOTAL_SVG_RENDER_WORK {
            return Err(compile_error(
                issue_path,
                "SVG visuals exceed the aggregate render-work budget",
            ));
        }
        Ok(SvgAsset {
            source_sha256,
            sanitized_sha256: sha256_hex(sanitized.canonical.as_bytes()),
            canonical: sanitized.canonical,
        })
    }
}

/// Whether a section uses several columns anywhere.
fn has_columns(section: &hwp_model::Section) -> bool {
    section
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .any(|c| {
            matches!(c, hwp_model::Control::Generic(g)
            if g.column_def.as_ref().is_some_and(|def| def.count > 1))
        })
}

/// A table of contents does not go into a section with columns yet (#984): its page break would
/// land on a paragraph that can also change the columns. A definition anywhere in the section
/// counts, not only the first.
fn refuse_report_blocks_in_columns(
    blocks: &ReportBlocksSpec,
    document: &hwp_model::Document,
) -> Result<(), ComposeError> {
    if !document.sections.iter().any(has_columns) {
        return Ok(());
    }
    for (on, name) in [(blocks.toc, "toc"), (blocks.body_toc.is_some(), "body_toc")] {
        if on {
            return Err(compile_error(
                format!("$.report_blocks.{name}"),
                format!(
                    "{name} cannot be combined with a multi-column section yet. Turn {name} off or make every section single-column"
                ),
            ));
        }
    }
    Ok(())
}

/// A strip has a number cell of a fixed width, so a narrow page or column leaves its title no room.
/// Beside a column a title through the last letter that a no-break space joins has to fit on one
/// line too: the joined letters could reach into the next column (#984). Each letter counts as wide as
/// it is high, whatever the fonts here; [`refuse_wide_strip_titles`] measures the title itself.
fn refuse_strips_without_room(
    document: &hwp_model::Document,
    sources: &document_spec::BodySources,
    width: &impl Fn(usize, usize) -> i32,
    in_columns: &impl Fn(usize) -> bool,
) -> Result<(), ComposeError> {
    use hwp_convert::report_blocks::{
        letters_through_last_joint, min_strip_width, section_strip_heading,
    };
    for (at, section) in document.sections.iter().enumerate() {
        for (index, paragraph) in section.paragraphs.iter().enumerate() {
            let Some((_, title)) = section_strip_heading(document, paragraph) else {
                continue;
            };
            let joined = if in_columns(at) {
                letters_through_last_joint(&title).max(1)
            } else {
                1
            };
            let (width, least) = (width(at, index), min_strip_width(document, joined));
            if width < least {
                let mm = |unit: i32| f64::from(unit) * 25.4 / 7200.;
                return Err(compile_error(
                    sources.path(at, index),
                    format!(
                        "a section strip needs a line of at least {:.3} mm, and a line there is {:.3} mm. Use {}a wider page, smaller side margins or fewer columns, or turn section_strips off",
                        mm(least),
                        mm(width),
                        if joined > 1 {
                            "ordinary spaces for the no-break spaces in the title, "
                        } else {
                            ""
                        }
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The strips in columns whose title, in the fonts the preview draws it with, has a line wider than
/// its cell: a letter wider than it is high, or such letters that no-break spaces join (#984).
fn refuse_wide_strip_titles(
    document: &hwp_model::Document,
    sources: &document_spec::BodySources,
    in_columns: &impl Fn(usize) -> bool,
    fonts: &mut hwp_render::ChartFonts<'_>,
) -> Result<(), ComposeError> {
    for (at, section) in document.sections.iter().enumerate() {
        if !in_columns(at) {
            continue;
        }
        for (index, paragraph) in section.paragraphs.iter().enumerate() {
            let wide = paragraph.controls.iter().any(|control| match control {
                hwp_model::Control::Table(table) => {
                    hwp_convert::report_blocks::strip_heading(document, paragraph, table).is_some()
                        && (table.cells.iter()).any(|cell| {
                            hwp_render::cell_text_too_wide(document, table, cell, fonts)
                        })
                }
                _ => false,
            });
            if wide {
                return Err(compile_error(
                    sources.path(at, index),
                    "the title of this section strip has a line wider than its cell in the fonts of this computer. Use ordinary spaces for no-break spaces in the title, a narrower letter for its widest one, a wider page, smaller side margins or fewer columns, or turn section_strips off".to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// The path of a 1.0 compiler error starts at the root of its own document, which a 2.x spec holds
/// under `document`. Its messages are right already (`root` of `compile_spec_with_options`).
fn under_document(mut error: ComposeError) -> ComposeError {
    let place = |path: &mut String| {
        if path.starts_with('$') {
            path.insert_str(1, ".document");
        }
    };
    match &mut error {
        ComposeError::Validation { issues } => issues.iter_mut().for_each(|i| place(&mut i.path)),
        ComposeError::Compile { path, .. } => place(path),
        ComposeError::Parse { .. } | ComposeError::Asset { .. } => {}
    }
    error
}

/// The column checks of the 1.0 body for a visual just attached, which the body did not hold yet.
/// The document passed them before, so only the paragraph of this visual is checked.
/// `columned` tells which `sections[]` entries of the spec have several columns; the checks apply to
/// the whole entry, on both sides of a section break.
/// `checked` holds the table paragraphs measured in this pass: a visual in a cell does not change
/// the width of its table, so one look at the table answers for all of them.
fn refuse_visual_in_columns(
    spec: &DocumentSpecV2,
    document: &hwp_model::Document,
    columned: &[bool],
    sources: &document_spec::BodySources,
    (index, location): (usize, ResolvedLocation),
    checked: &mut BTreeSet<(usize, usize)>,
) -> Result<(), ComposeError> {
    // A header or footer is as wide as the body, whatever the columns.
    if matches!(location.place, Place::HeaderFooter { .. }) {
        return Ok(());
    }
    let Some(from) = sources
        .spec_section(location.section, location.paragraph)
        .filter(|&from| columned[from])
    else {
        return Ok(());
    };
    let section = &document.sections[location.section];
    let id = &spec.visuals[index].id;
    let path = format!("$.visuals[{index}]");
    if let Place::Cell(cell, paragraph) = location.place {
        let refusal = section.paragraphs[location.paragraph]
            .controls
            .iter()
            .find_map(|control| match control {
                hwp_model::Control::Table(table) => Some(table),
                _ => None,
            })
            .and_then(|table| {
                document_spec::cell_object_refusal(&table.cells[cell].paragraphs[paragraph])
            });
        if let Some(refusal) = refusal {
            let message = document_spec::column_refusal_message("$.document", from, refusal);
            return Err(compile_error(
                format!("{path}.location.cell"),
                format!("visual {id:?}: {message}"),
            ));
        }
    }
    let paragraph = location.paragraph;
    if matches!(location.place, Place::Cell(..)) && !checked.insert((location.section, paragraph)) {
        return Ok(());
    }
    let Some(width) = sources.column_paragraph_refusal(
        location.section,
        paragraph,
        &section.paragraphs[paragraph],
    ) else {
        return Ok(());
    };
    let reason = match width {
        Some(width) => document_spec::column_width_message(paragraph, width),
        None => format!(
            "unsupported object in column layout at paragraph {paragraph}. Use a standalone inline visual within the column width without a caption or margins, or move it to a single-column section"
        ),
    };
    Err(compile_error(
        path,
        format!("visual {id:?} in $.document.sections[{from}]: {reason}"),
    ))
}

/// The `document.sections` entries `report_blocks.body_toc` numbers, or `None` without the option
/// or with ids that name no such range. Everything the option refuses goes to `issues`.
fn body_toc_range(
    spec: &DocumentSpecV2,
    issues: &mut Vec<SpecIssue>,
) -> Option<std::ops::Range<usize>> {
    const PATH: &str = "$.report_blocks.body_toc";
    let toc = spec.report_blocks.body_toc.as_ref()?;
    if spec.version == SpecVersionV2::V2 {
        issues.push(issue(
            "body_toc_requires_v2_1",
            PATH,
            "body_toc requires version 2.1",
        ));
    }
    if spec.report_blocks.toc {
        issues.push(issue(
            "invalid_value",
            "$.report_blocks.toc",
            "toc cannot be combined with body_toc: a document has one table of contents",
        ));
    }
    let sections = &spec.document.sections;
    let mut find = |key: &str, id: &str| {
        let found = sections.iter().position(|s| s.id.as_deref() == Some(id));
        if found.is_none() {
            issues.push(issue(
                "unknown_reference",
                format!("{PATH}.{key}"),
                "no entry of $.document.sections has this id",
            ));
        }
        found
    };
    let first = find("first_section", &toc.first_section);
    let last = find("last_section", &toc.last_section);
    let (first, last) = (first?, last?);
    if first == 0 {
        issues.push(issue(
            "invalid_value",
            format!("{PATH}.first_section"),
            "the contents stand in the section before the body, so the body cannot start with the first section. Use report_blocks.toc for a document without front matter",
        ));
        return None;
    }
    if last < first {
        issues.push(issue(
            "invalid_value",
            format!("{PATH}.last_section"),
            "last_section must not come before first_section",
        ));
        return None;
    }
    for (index, section) in sections.iter().enumerate().take(last + 1) {
        let Some(number) = &section.page_number else {
            continue;
        };
        let path = format!("$.document.sections[{index}].page_number");
        if index < first {
            issues.push(issue(
                "invalid_value",
                path,
                "a section before the body carries no page number with body_toc",
            ));
        } else if number.start != 1 {
            issues.push(issue(
                "invalid_value",
                format!("{path}.start"),
                "body_toc numbers the body from page 1 through all of its sections, so start must be left out or 1",
            ));
        }
    }
    Some(first..last + 1)
}

fn validate_v2(
    spec: &DocumentSpecV2,
    base_dir: &Path,
    document: &hwp_model::Document,
    body_tables: &[BodyTable],
    in_columned_entry: &dyn Fn(usize) -> bool,
) -> Result<Vec<ResolvedLocation>, ComposeError> {
    let mut issues = Vec::new();
    body_toc_range(spec, &mut issues);
    let mut locations = Vec::with_capacity(spec.visuals.len());
    if spec.visuals.len() > MAX_VISUALS {
        // Nothing below runs on a list of unlimited length.
        return Err(ComposeError::Validation {
            issues: vec![issue(
                "limit_exceeded",
                "$.visuals",
                format!("at most {MAX_VISUALS} visuals are allowed"),
            )],
        });
    }
    let mut ids = BTreeSet::new();
    let mut total_raster_pixels = 0_u64;
    let mut placed = Vec::new();
    let mut anchored = Vec::new();
    for (index, visual) in spec.visuals.iter().enumerate() {
        let path = format!("$.visuals[{index}]");
        let earlier_issues = issues.len();
        if !valid_id(&visual.id) {
            issues.push(issue(
                "invalid_id",
                format!("{path}.id"),
                "id must match [A-Za-z][A-Za-z0-9_-]{0,63}",
            ));
        } else if !ids.insert(&visual.id) {
            issues.push(issue(
                "duplicate_id",
                format!("{path}.id"),
                "visual id must be unique",
            ));
        }
        if visual.alt.trim().is_empty() || visual.alt.chars().count() > MAX_VISUAL_TEXT {
            issues.push(issue(
                "invalid_accessibility",
                format!("{path}.alt"),
                format!("alt is required and cannot exceed {MAX_VISUAL_TEXT} Unicode scalars"),
            ));
        }
        let description = target_description(visual.title.as_deref(), &visual.alt);
        if description.encode_utf16().count() > u16::MAX as usize
            || description.chars().any(is_invalid_authoring_character)
        {
            issues.push(issue(
                "invalid_accessibility",
                format!("{path}.alt"),
                "derived description must be valid XML text and fit 65535 UTF-16 code units",
            ));
        }
        if let Some(title) = &visual.title {
            if title.chars().count() > MAX_VISUAL_TEXT {
                issues.push(issue(
                    "limit_exceeded",
                    format!("{path}.title"),
                    format!("title cannot exceed {MAX_VISUAL_TEXT} Unicode scalars"),
                ));
            }
            if title.chars().any(is_invalid_authoring_character) {
                issues.push(issue(
                    "invalid_accessibility",
                    format!("{path}.title"),
                    "title must be valid XML text without CR",
                ));
            }
        }
        for (name, value) in [
            ("width_mm", visual.width_mm),
            ("height_mm", visual.height_mm),
        ] {
            if !value.is_finite() || !(0.1..=MAX_VISUAL_DIMENSION_MM).contains(&value) {
                issues.push(issue(
                    "invalid_dimension",
                    format!("{path}.{name}"),
                    format!(
                        "dimension must be finite and within 0.1..={MAX_VISUAL_DIMENSION_MM} mm"
                    ),
                ));
            }
        }
        if visual.location.cell.is_some() {
            validate_cell_use(spec.version, visual, &path, &mut issues);
        }
        if let Some((name, ..)) = visual.location.header_footer() {
            validate_header_footer_use(spec.version, visual, name, &path, &mut issues);
        }
        placement::validate(spec.version, visual, &path, &mut issues);
        match resolve_location(&visual.location, document, body_tables, &path) {
            Ok(mut location) => {
                validate_cell_width(visual, location, document, &path, &mut issues);
                if location.place == Place::Body {
                    anchored.push((index, visual, (location.section, location.paragraph)));
                }
                if issues.len() == earlier_issues
                    && let Some(area) = placement::resolve(
                        visual,
                        &document.sections[location.section],
                        location,
                        &path,
                        &mut issues,
                    )
                {
                    location.offset = area.offset;
                    placed.push((index, visual, location, area));
                }
                locations.push(location);
            }
            Err(problem) => issues.push(problem),
        }
        if spec.version == SpecVersionV2::V2
            && matches!(visual.content, VisualContent::Chart { .. })
        {
            issues.push(issue(
                "chart_requires_v2_1",
                format!("{path}.content.type"),
                "chart visuals require version 2.1",
            ));
        }
        if spec.version == SpecVersionV2::V2
            && matches!(
                visual.content,
                VisualContent::Shape(_) | VisualContent::Group(_)
            )
        {
            issues.push(issue(
                "shape_requires_v2_1",
                format!("{path}.content.type"),
                "shape visuals require version 2.1",
            ));
        }
        validate_content(&visual.content, base_dir, &path, &mut issues);
        shapes::validate(spec, visual, &path, &mut issues);
        if visual.width_mm.is_finite()
            && visual.height_mm.is_finite()
            && visual.width_mm > 0.0
            && visual.height_mm > 0.0
        {
            // A drawing's picture also covers what its borders and arrowheads paint outside the
            // stated box.
            let frame = (issues.len() == earlier_issues)
                .then(|| shapes::picture_frame(visual))
                .flatten();
            let (width, height) = frame.map_or_else(
                || {
                    let pixels = |mm: f32| (mm * 96.0 / 25.4).round().max(1.0) as u32;
                    (pixels(visual.width_mm), pixels(visual.height_mm))
                },
                |frame| frame.pixels(),
            );
            let pixels = u64::from(width).saturating_mul(u64::from(height));
            total_raster_pixels = total_raster_pixels.saturating_add(pixels);
        }
    }
    placement::validate_overlap(document, &placed, &mut issues);
    placement::validate_anchor_paragraphs(
        &anchored,
        document,
        &spec.report_blocks,
        in_columned_entry,
        &mut issues,
    );
    if total_raster_pixels > MAX_TOTAL_RASTER_PIXELS {
        issues.push(issue(
            "limit_exceeded",
            "$.visuals",
            format!(
                "visual raster budget is {total_raster_pixels} pixels; maximum is {MAX_TOTAL_RASTER_PIXELS}"
            ),
        ));
    }
    if issues.is_empty() {
        Ok(locations)
    } else {
        Err(ComposeError::Validation { issues })
    }
}

/// Finds the paragraph `location` names, or says which part of it names nothing.
fn resolve_location(
    location: &VisualLocation,
    document: &hwp_model::Document,
    body_tables: &[BodyTable],
    path: &str,
) -> Result<ResolvedLocation, SpecIssue> {
    let invalid = |field: &str, message: String| {
        issue(
            "invalid_location",
            format!("{path}.location{field}"),
            message,
        )
    };
    let section = document.sections.get(location.section).ok_or_else(|| {
        invalid(
            ".section",
            "section index is outside the compiled document".into(),
        )
    })?;
    let stated = [
        location.paragraph.is_some(),
        location.cell.is_some(),
        location.header.is_some(),
        location.footer.is_some(),
    ];
    if stated.into_iter().filter(|stated| *stated).count() != 1 {
        return Err(invalid(
            "",
            "a location names exactly one of paragraph, cell, header and footer".into(),
        ));
    }
    if let Some((name, ctrl_id, target)) = location.header_footer() {
        let pages = target.pages.name();
        let (paragraph, list) = section
            .paragraphs
            .iter()
            .enumerate()
            .find_map(|(index, holder)| {
                let list = holder
                    .controls
                    .iter()
                    .find_map(|control| header_footer(control, ctrl_id, target.pages))?;
                Some((index, list))
            })
            .ok_or_else(|| {
                invalid(
                    &format!(".{name}"),
                    format!(
                        "the section has no {pages} {name}. Add {name}.{pages} to the section, or name one it has"
                    ),
                )
            })?;
        if target.paragraph >= list.len() {
            return Err(invalid(
                &format!(".{name}.paragraph"),
                match list.len() {
                    1 => format!(
                        "the {pages} {name} has one paragraph, and paragraphs count from 0. Use 0, \
                         or add a paragraph to {name}.{pages}"
                    ),
                    count => format!(
                        "the {pages} {name} has {count} paragraphs, counted from 0. Use 0 to {}, or \
                         add a paragraph to {name}.{pages}",
                        count.saturating_sub(1)
                    ),
                },
            ));
        }
        return Ok(ResolvedLocation {
            section: location.section,
            paragraph,
            place: Place::HeaderFooter {
                ctrl_id,
                pages: target.pages,
                paragraph: target.paragraph,
            },
            offset: (0, 0),
        });
    }
    let target = match (location.paragraph, &location.cell) {
        (Some(paragraph), _) => {
            if paragraph >= section.paragraphs.len() {
                return Err(invalid(
                    ".paragraph",
                    "paragraph index is outside the compiled section".into(),
                ));
            }
            return Ok(ResolvedLocation {
                section: location.section,
                paragraph,
                place: Place::Body,
                offset: (0, 0),
            });
        }
        (None, Some(target)) => target,
        (None, None) => return Err(invalid("", "the location names no paragraph".into())),
    };
    let mut named = body_tables
        .iter()
        .filter(|table| table.section == location.section && table.id == target.table);
    let anchor = named.next().ok_or_else(|| {
        invalid(
            ".cell.table",
            format!("no body table in the section has the id {:?}", target.table),
        )
    })?;
    if named.next().is_some() {
        return Err(issue(
            "ambiguous_location",
            format!("{path}.location.cell.table"),
            format!(
                "more than one body table in the section has the id {:?}",
                target.table
            ),
        ));
    }
    let table = document
        .sections
        .get(anchor.section)
        .and_then(|section| section.paragraphs.get(anchor.paragraph))
        .and_then(table_of)
        .ok_or_else(|| invalid(".cell.table", "the compiled table is missing".into()))?;
    for (name, index, count) in [
        ("row", target.row, table.rows),
        ("column", target.column, table.cols),
    ] {
        if index >= usize::from(count) {
            return Err(invalid(
                &format!(".cell.{name}"),
                format!("{name} index is outside the table, which has {count}"),
            ));
        }
    }
    let (index, cell) = table
        .cells
        .iter()
        .enumerate()
        .find(|(_, cell)| {
            let (row, column) = (usize::from(cell.row), usize::from(cell.col));
            (row..row + usize::from(cell.row_span)).contains(&target.row)
                && (column..column + usize::from(cell.col_span)).contains(&target.column)
        })
        .ok_or_else(|| invalid(".cell", "no cell covers this row and column".into()))?;
    if (usize::from(cell.row), usize::from(cell.col)) != (target.row, target.column) {
        return Err(issue(
            "covered_cell",
            format!("{path}.location.cell"),
            format!(
                "a merged cell covers this place; it starts at row {}, column {}",
                cell.row, cell.col
            ),
        ));
    }
    if target.paragraph >= cell.paragraphs.len() {
        return Err(invalid(
            ".cell.paragraph",
            format!(
                "paragraph index is outside the cell, which has {}",
                cell.paragraphs.len()
            ),
        ));
    }
    Ok(ResolvedLocation {
        section: anchor.section,
        paragraph: anchor.paragraph,
        place: Place::Cell(index, target.paragraph),
        offset: (0, 0),
    })
}

/// The paragraphs of `control` if it is the header or footer shown on `pages`.
fn header_footer(
    control: &hwp_model::Control,
    ctrl_id: [u8; 4],
    pages: HeaderFooterPages,
) -> Option<&Vec<hwp_model::Paragraph>> {
    match control {
        hwp_model::Control::Generic(generic)
            if generic.ctrl_id == ctrl_id && generic.data.starts_with(&pages.apply()) =>
        {
            generic.paragraph_lists.first().map(|list| &list.paragraphs)
        }
        _ => None,
    }
}

/// The table a compiled body table block anchors in its paragraph.
fn table_of(paragraph: &hwp_model::Paragraph) -> Option<&hwp_model::Table> {
    paragraph.controls.iter().find_map(|control| match control {
        hwp_model::Control::Table(table) => Some(table),
        _ => None,
    })
}

/// The rules for a stated cell target that hold wherever the cell is: version 2.1 and an image.
fn validate_cell_use(
    version: SpecVersionV2,
    visual: &VisualSpec,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    if version == SpecVersionV2::V2 {
        issues.push(issue(
            "cell_location_requires_v2_1",
            format!("{path}.location.cell"),
            "cell locations require version 2.1",
        ));
    }
    if !matches!(visual.content, VisualContent::Image { .. }) {
        issues.push(issue(
            "cell_location_requires_image",
            format!("{path}.content.type"),
            "only an image can be placed in a table cell",
        ));
    }
}

/// The rules for a stated header or footer target that hold wherever it is: version 2.1 and a
/// floating placement.
fn validate_header_footer_use(
    version: SpecVersionV2,
    visual: &VisualSpec,
    name: &str,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    if version == SpecVersionV2::V2 {
        issues.push(issue(
            "header_footer_location_requires_v2_1",
            format!("{path}.location.{name}"),
            "header and footer locations require version 2.1",
        ));
    }
    if visual.placement == VisualPlacement::Inline {
        issues.push(issue(
            "unsupported_placement",
            format!("{path}.placement"),
            format!(
                "a visual in a {name} needs a floating placement. Supported there: paper or page with behind_text. Write an inline image as a block of the {name} itself"
            ),
        ));
    }
}

/// An image in a cell fits between the left and right padding the cell has, its own or the table's.
fn validate_cell_width(
    visual: &VisualSpec,
    location: ResolvedLocation,
    document: &hwp_model::Document,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    let Place::Cell(index, _) = location.place else {
        return;
    };
    let Some(table) = table_of(&document.sections[location.section].paragraphs[location.paragraph])
    else {
        return;
    };
    let Some(cell) = table.cells.get(index) else {
        return;
    };
    let [left, right, ..] = table.cell_margins(cell);
    let usable = (cell.width.0 - i32::from(left) - i32::from(right)).max(0);
    // One unit more fits, as in a 1.0 cell: every column is rounded by itself, so the cell can be a
    // unit narrower than the picture of the same length.
    if visual.width_mm.is_finite()
        && document_spec::mm_to_hwp(visual.width_mm) > usable.saturating_add(1)
    {
        issues.push(issue(
            "layout_overflow",
            format!("{path}.width_mm"),
            format!(
                "image width exceeds the {:.3} mm between the cell's left and right padding. Reduce width_mm or the padding, or widen the columns",
                hwp_to_mm(usable)
            ),
        ));
    }
}

fn validate_content(
    content: &VisualContent,
    _base_dir: &Path,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    match content {
        VisualContent::Chart { data } => {
            if let Err(message) = hwpx::validate_chart_part(data) {
                issues.push(issue(
                    "invalid_value",
                    format!("{path}.content.data"),
                    message,
                ));
            }
        }
        VisualContent::Svg { path: asset } => {
            if !valid_asset_path(asset) {
                issues.push(issue(
                    "invalid_asset_path",
                    format!("{path}.content.path"),
                    "asset path must contain only relative normal components",
                ));
            }
        }
        VisualContent::Image {
            path: asset, crop, ..
        } => {
            if !valid_asset_path(asset) {
                issues.push(issue(
                    "invalid_asset_path",
                    format!("{path}.content.path"),
                    "asset path must contain only relative normal components",
                ));
            }
            if let Some(crop) = crop
                && (!crop.x.is_finite()
                    || !crop.y.is_finite()
                    || !crop.width.is_finite()
                    || !crop.height.is_finite()
                    || crop.x < 0.0
                    || crop.y < 0.0
                    || crop.width <= 0.0
                    || crop.height <= 0.0
                    || crop.x + crop.width > 1.0
                    || crop.y + crop.height > 1.0)
            {
                issues.push(issue(
                    "invalid_crop",
                    format!("{path}.content.crop"),
                    "crop uses normalized coordinates and must fit within 0..=1",
                ));
            }
        }
        VisualContent::TextBox { text, fill, border } => {
            if text.trim().is_empty()
                || text.chars().count() > MAX_VISUAL_TEXT
                || text.encode_utf16().count() > u16::MAX as usize
                || text.chars().any(is_invalid_authoring_character)
            {
                issues.push(issue(
                    "invalid_text",
                    format!("{path}.content.text"),
                    format!(
                        "text is required, must be XML-safe without CR, and cannot exceed {MAX_VISUAL_TEXT} Unicode scalars or 65535 UTF-16 code units"
                    ),
                ));
            }
            validate_colors(fill, border, path, issues);
        }
        // `shapes::validate` checks these; it needs the visual's size and the document's styles.
        VisualContent::Shape(_) | VisualContent::Group(_) => {}
    }
}

fn valid_asset_path(path: &Path) -> bool {
    path.to_str().is_some_and(|value| {
        value.chars().count() <= MAX_ASSET_PATH_CHARS
            && value.len() <= MAX_ASSET_PATH_BYTES
            && crate::asset_snapshot::validate_relative_path(path).is_ok()
    })
}

fn validate_colors(fill: &str, border: &str, path: &str, issues: &mut Vec<SpecIssue>) {
    for (name, value) in [("fill", fill), ("border", border)] {
        if parse_color(value).is_none() {
            issues.push(issue(
                "invalid_color",
                format!("{path}.content.{name}"),
                "color must be #RRGGBB",
            ));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_visual(
    document: &mut hwp_model::Document,
    styles: &BTreeMap<String, document_spec::StyleSpec>,
    visual: &VisualSpec,
    mut location: ResolvedLocation,
    columned: bool,
    index: usize,
    target: TargetFormat,
    assets: &mut AssetStore<'_>,
    chart_fonts: &mut hwp_render::ChartFonts<'_>,
    warnings: &mut Vec<String>,
) -> Result<VisualReport, ComposeError> {
    let path = format!("$.visuals[{index}]");
    let mut dimensions = dimensions(visual.width_mm, visual.height_mm)?;
    let description = target_description(visual.title.as_deref(), &visual.alt);
    if let VisualContent::Chart { data } = &visual.content {
        document_spec::report_chart_positions(data, &format!("{path}.content.data"), warnings);
    }
    let requested_policy = target.policy(visual.policy);
    let (native, native_reason) = native_capability(visual, target);
    let (fallback, fallback_reason) = fallback_capability(&visual.content);
    let (representation, capability_reason) = match requested_policy {
        VisualPolicy::RequiredNative if native => {
            (VisualRepresentation::Native, native_reason.to_string())
        }
        VisualPolicy::RequiredNative => {
            let mut message = format!("native_unavailable: {native_reason}");
            let object = match &visual.content {
                VisualContent::Chart { .. } => Some("차트를"),
                VisualContent::Shape(_) | VisualContent::Group(_) => Some("도형을"),
                _ => None,
            };
            let floating = visual.placement != VisualPlacement::Inline;
            let (format, policy) = match target {
                TargetFormat::Hwp => ("HWP", "policy.hwp"),
                TargetFormat::Hwpx => ("HWPX", "policy.hwpx"),
            };
            if let Some(object) = object.filter(|_| target == TargetFormat::Hwp || floating) {
                message.push_str(&format!(". {format}에 {object} 그림으로 넣으려면 {policy}를 prefer_native 또는 force_visual_fallback으로 설정하세요."));
            }
            return Err(compile_error(&path, message));
        }
        VisualPolicy::PreferNative if native => {
            (VisualRepresentation::Native, native_reason.to_string())
        }
        VisualPolicy::PreferNative if fallback => (
            VisualRepresentation::VisualFallback,
            format!("{native_reason}; {fallback_reason}"),
        ),
        VisualPolicy::PreferNative => {
            return Err(compile_error(
                &path,
                format!("visual_fallback_unavailable: {native_reason}; {fallback_reason}"),
            ));
        }
        VisualPolicy::ForceVisualFallback if fallback => (
            VisualRepresentation::VisualFallback,
            format!("forced_by_policy; {fallback_reason}"),
        ),
        VisualPolicy::ForceVisualFallback => {
            return Err(compile_error(
                &path,
                format!("visual_fallback_unavailable: {fallback_reason}"),
            ));
        }
    };

    let mut media_sha256 = None;
    let mut media_type = None;
    let raster = match &visual.content {
        VisualContent::Image { path: asset, .. } => {
            Some(assets.read_valid_raster(asset, &format!("{path}.content.path"))?)
        }
        _ => None,
    };
    let svg = match &visual.content {
        VisualContent::Svg { path: asset } => Some(assets.read_sanitized_svg(
            asset,
            &format!("{path}.content.path"),
            u64::from(dimensions.width_px) * u64::from(dimensions.height_px),
        )?),
        _ => None,
    };
    let source_sha256 = raster
        .as_deref()
        .map(sha256_hex)
        .or_else(|| svg.as_ref().map(|asset| asset.source_sha256.clone()));
    let sanitized_svg_sha256 = svg.as_ref().map(|asset| asset.sanitized_sha256.clone());
    let semantic_sha256 = semantic_sha256(visual, source_sha256.as_deref())?;
    let drawing = match &visual.content {
        VisualContent::Shape(_) | VisualContent::Group(_) => {
            let control = shapes::control(
                document,
                styles,
                visual,
                &description,
                (assets.base_dir, assets.roots),
                &path,
            )?;
            shapes::report_text_fit(document, &control, &path, chart_fonts, warnings);
            Some(control)
        }
        _ => None,
    };

    if representation == VisualRepresentation::Native {
        match &visual.content {
            VisualContent::Image { .. } => {
                let bytes = raster.expect("image asset loaded");
                media_sha256 = Some(sha256_hex(&bytes));
                media_type = Some(image_mime(&bytes)?.to_string());
                attach_picture(
                    document,
                    visual,
                    location,
                    columned,
                    bytes.as_ref().to_vec(),
                    &description,
                    dimensions,
                    index,
                )?;
            }
            VisualContent::TextBox { text, fill, border } => {
                attach_text_box(document, visual, location, text, fill, border, &description)?
            }
            VisualContent::Chart { data } => attach_control(
                document,
                location,
                document_spec::chart_control(
                    data,
                    visual.width_mm,
                    visual.height_mm,
                    Some(description),
                ),
            )?,
            VisualContent::Shape(_) | VisualContent::Group(_) => {
                attach_control(document, location, drawing.expect("drawing object built"))?
            }
            VisualContent::Svg { .. } => unreachable!(),
        }
    } else {
        let media = match &visual.content {
            VisualContent::Chart { data } => {
                let (png, diagnostics) = hwp_render::render_chart_png(
                    document,
                    &document_spec::chart_data(data),
                    dimensions.width_px,
                    dimensions.height_px,
                    chart_fonts,
                )
                .map_err(|e| compile_error(&path, e))?;
                assets.count_picture(&png, "chart_picture", &path)?;
                warnings.extend(
                    diagnostics
                        .into_iter()
                        .map(|d| format!("{}: {d}", visual.id)),
                );
                png
            }
            VisualContent::Shape(_) | VisualContent::Group(_) => {
                let (png, frame, diagnostics) = hwp_render::render_drawing_png(
                    document,
                    &drawing.expect("drawing object built"),
                    chart_fonts,
                )
                .map_err(|e| compile_error(&path, e))?;
                assets.count_picture(&png, "shape_picture", &path)?;
                // Borders and arrowheads reach outside the box. The picture includes them, so it
                // is placed larger than the box and the shape keeps its size.
                (dimensions.width_px, dimensions.height_px) = frame.pixels();
                (dimensions.width_mm, dimensions.height_mm) =
                    (hwp_to_mm(frame.width), hwp_to_mm(frame.height));
                // An inline picture has no offset to correct.
                if visual.placement != VisualPlacement::Inline {
                    location.offset.0 -= frame.left;
                    location.offset.1 -= frame.top;
                }
                warnings.extend(
                    diagnostics
                        .into_iter()
                        .map(|d| format!("{}: {d}", visual.id)),
                );
                png
            }
            VisualContent::Svg { .. } => hwp_convert::svg::rasterize_svg_png(
                &svg.expect("SVG asset loaded").canonical,
                dimensions.width_px,
                dimensions.height_px,
                document_spec::MAX_ASSET_BYTES,
            )
            .map_err(|e| compile_error(&path, e))?,
            _ => fallback_png(visual, raster.as_deref(), dimensions, &path)?,
        };
        media_sha256 = Some(sha256_hex(&media));
        media_type = Some(image_mime(&media)?.to_string());
        attach_picture(
            document,
            visual,
            location,
            columned,
            media,
            &description,
            dimensions,
            index,
        )?;
    }

    Ok(VisualReport {
        id: visual.id.clone(),
        kind: visual_kind(&visual.content).to_string(),
        requested_policy,
        resolved_representation: representation,
        target_format: target.name().to_string(),
        capability_reason,
        semantic_sha256,
        source_sha256,
        sanitized_svg_sha256,
        media_sha256,
        media_type,
        dimensions,
    })
}

fn native_capability(visual: &VisualSpec, target: TargetFormat) -> (bool, &'static str) {
    // Only pictures were measured in files Hangul saved with a floating object (#880).
    if visual.placement != VisualPlacement::Inline
        && !matches!(
            visual.content,
            VisualContent::Image { .. } | VisualContent::Svg { .. }
        )
    {
        return (false, "native_floating_object_unmeasured");
    }
    match &visual.content {
        VisualContent::Chart { .. } if target == TargetFormat::Hwpx => {
            (true, "native_hwpx_chart_available")
        }
        VisualContent::Chart { .. } => (false, "chart_control_unrepresentable"),
        VisualContent::Image { crop, rotation, .. } => {
            if crop.is_none() && *rotation == Rotation::Deg0 {
                (true, "exact_raster_embedding_available")
            } else {
                (false, "crop_or_rotation_requires_raster_fallback")
            }
        }
        VisualContent::TextBox { .. } if target == TargetFormat::Hwpx => {
            (true, "native_hwpx_rectangle_text_box_available")
        }
        VisualContent::TextBox { .. } => (false, "native_text_box_unavailable_for_hwp"),
        VisualContent::Svg { .. } => (false, "svg_requires_deterministic_png_fallback"),
        VisualContent::Shape(_) | VisualContent::Group(_) if target == TargetFormat::Hwpx => {
            (true, "native_hwpx_shape_available")
        }
        VisualContent::Shape(_) | VisualContent::Group(_) => {
            (false, "native_shape_unavailable_for_hwp")
        }
    }
}

fn fallback_capability(content: &VisualContent) -> (bool, &'static str) {
    match content {
        VisualContent::Chart { .. } => (true, "chart_picture"),
        VisualContent::Shape(_) | VisualContent::Group(_) => (true, "shape_picture"),
        VisualContent::Image { .. } => (true, "deterministic_raster_fallback_available"),
        VisualContent::Svg { .. } => (true, "sanitized_svg_to_png_fallback_available"),
        VisualContent::TextBox { .. } => (
            false,
            "deterministic_font_renderer_unavailable_for_semantic_labels",
        ),
    }
}

fn visual_kind(content: &VisualContent) -> &'static str {
    match content {
        VisualContent::Chart { .. } => "chart",
        VisualContent::Image { .. } => "image",
        VisualContent::Svg { .. } => "svg",
        VisualContent::TextBox { .. } => "text_box",
        VisualContent::Shape(_) => "shape",
        VisualContent::Group(_) => "group",
    }
}

fn dimensions(width_mm: f32, height_mm: f32) -> Result<VisualDimensions, ComposeError> {
    let width_px = (width_mm * 96.0 / 25.4).round().max(1.0) as u32;
    let height_px = (height_mm * 96.0 / 25.4).round().max(1.0) as u32;
    if width_px > MAX_RASTER_DIMENSION
        || height_px > MAX_RASTER_DIMENSION
        || u64::from(width_px) * u64::from(height_px) > MAX_RASTER_PIXELS
    {
        return Err(validation_issue(
            "limit_exceeded",
            "$.visuals",
            "raster dimensions exceed the deterministic renderer budget",
        ));
    }
    Ok(VisualDimensions {
        width_mm,
        height_mm,
        width_px,
        height_px,
    })
}

fn semantic_sha256(
    visual: &VisualSpec,
    source_sha256: Option<&str>,
) -> Result<String, ComposeError> {
    let canonical = serde_json::to_vec(&(visual, source_sha256))
        .map_err(|_| compile_error("$.visuals", "visual semantics could not be encoded"))?;
    Ok(sha256_hex(&canonical))
}

/// Validates a bounded, closed SVG subset. External references, scripts,
/// event handlers, CSS URLs, DTDs, processing instructions, and text nodes are
/// rejected. The function never dereferences a network or filesystem resource.
/// This function and `from_html` share the implementation in `hwp_convert::svg`.
pub fn sanitize_svg(input: &str) -> Result<String, ComposeError> {
    hwp_convert::svg::sanitize_svg(input).map_err(|e| compile_error("$.visuals", e))
}

fn sanitize_svg_with_stats(input: &str) -> Result<hwp_convert::svg::SanitizedSvg, ComposeError> {
    hwp_convert::svg::sanitize_svg_with_stats(input).map_err(|e| compile_error("$.visuals", e))
}

fn fallback_png(
    visual: &VisualSpec,
    raster: Option<&[u8]>,
    dimensions: VisualDimensions,
    path: &str,
) -> Result<Vec<u8>, ComposeError> {
    match &visual.content {
        VisualContent::Image {
            path: asset,
            crop,
            rotation,
        } => {
            let _ = asset;
            transform_image(
                raster.ok_or_else(|| compile_error(path, "raster snapshot is unavailable"))?,
                *crop,
                *rotation,
                dimensions,
                path,
            )
        }
        VisualContent::Chart { .. } => {
            Err(compile_error(path, "chart requires the chart renderer"))
        }
        VisualContent::Svg { .. } => Err(compile_error(
            path,
            "sanitized SVG must use the dedicated rasterizer",
        )),
        VisualContent::TextBox { .. } => Err(compile_error(
            path,
            "text box fallback is unavailable without deterministic font rendering",
        )),
        VisualContent::Shape(_) | VisualContent::Group(_) => {
            Err(compile_error(path, "shape fallback is drawn, not decoded"))
        }
    }
}

fn transform_image(
    bytes: &[u8],
    crop: Option<CropSpec>,
    rotation: Rotation,
    dimensions: VisualDimensions,
    path: &str,
) -> Result<Vec<u8>, ComposeError> {
    let mut image = image::load_from_memory(bytes)
        .map_err(|error| compile_error(path, format!("image decode failed: {error}")))?;
    if u64::from(image.width()) * u64::from(image.height()) > MAX_RASTER_PIXELS {
        return Err(compile_error(
            path,
            "decoded image exceeds the pixel budget",
        ));
    }
    if let Some(crop) = crop {
        let x = (crop.x * image.width() as f32).floor() as u32;
        let y = (crop.y * image.height() as f32).floor() as u32;
        let width = (crop.width * image.width() as f32).round().max(1.0) as u32;
        let height = (crop.height * image.height() as f32).round().max(1.0) as u32;
        image = image.crop_imm(
            x.min(image.width() - 1),
            y.min(image.height() - 1),
            width.min(image.width() - x.min(image.width() - 1)),
            height.min(image.height() - y.min(image.height() - 1)),
        );
    }
    image = match rotation {
        Rotation::Deg0 => image,
        Rotation::Deg90 => image.rotate90(),
        Rotation::Deg180 => image.rotate180(),
        Rotation::Deg270 => image.rotate270(),
    };
    let image = image.resize_exact(
        dimensions.width_px,
        dimensions.height_px,
        image::imageops::FilterType::Triangle,
    );
    hwp_convert::svg::encode_png(image.to_rgba8()).map_err(|e| compile_error("$.visuals", e))
}

#[allow(clippy::too_many_arguments)]
fn attach_picture(
    document: &mut hwp_model::Document,
    visual: &VisualSpec,
    location: ResolvedLocation,
    columned: bool,
    bytes: Vec<u8>,
    description: &str,
    dimensions: VisualDimensions,
    index: usize,
) -> Result<(), ComposeError> {
    let hash = sha256_hex(&bytes);
    let extension = image_extension(&bytes)?;
    // Visuals with equal bytes share the stream of the first one, as the asset budget counts them.
    let shared = document
        .bin_streams
        .iter()
        .find(|stream| stream.name.starts_with("v2-") && stream.data == bytes)
        .map(|stream| stream.name.clone());
    let name = shared.unwrap_or_else(|| {
        let name = format!("v2-{:04}-{}.{}", index + 1, &hash[..16], extension);
        document.bin_streams.push(hwp_model::BinStream {
            name: name.clone(),
            data: bytes,
        });
        name
    });
    // In a cell or a text column the width follows the conversion the width check measured it
    // with: a picture as wide as its column must not come out one unit wider.
    let width = if matches!(location.place, Place::Cell(..)) || columned {
        document_spec::mm_to_hwp(dimensions.width_mm)
    } else {
        mm_to_hwp(dimensions.width_mm)
    };
    let picture = hwp_model::Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: hwp_model::HwpUnit(width),
        height: hwp_model::HwpUnit(mm_to_hwp(dimensions.height_mm)),
        treat_as_char: visual.placement == VisualPlacement::Inline,
        // Inline objects are ordered by their paragraph control position. HWPX
        // materializes inline `zOrder=0`, so canonical authoring must do the
        // same rather than inventing an unstable stacking order.
        z_order: match visual.placement {
            VisualPlacement::Inline => 0,
            // Validation keeps it within `i32::MAX`.
            VisualPlacement::Floating(floating) => {
                u32::try_from(floating.z_order).unwrap_or(u32::MAX)
            }
        },
        vert_offset: location.offset.1,
        horz_offset: location.offset.0,
        description: Some(description.to_string()),
        crop: None,
        flip: 0,
        rotation: None,
        brightness: 0,
        contrast: 0,
        effect_flags: 0,
        effects_raw: Vec::new(),
        placement: placement::stored(visual),
        caption: None,
        bin_ref: hwp_model::BinRef::ItemRef(name),
        extras: Vec::new(),
    };
    attach_control(document, location, hwp_model::Control::Picture(picture))
}

fn attach_text_box(
    document: &mut hwp_model::Document,
    visual: &VisualSpec,
    location: ResolvedLocation,
    text: &str,
    fill: &str,
    border: &str,
    description: &str,
) -> Result<(), ComposeError> {
    let width = mm_to_hwp(visual.width_mm);
    let height = mm_to_hwp(visual.height_mm);
    let shape = hwp_model::ShapeGeom {
        placement: None,
        kind: hwp_model::ShapeKind::Rect,
        x: 0,
        y: 0,
        w: width,
        h: height,
        points: Vec::new(),
        fill: color_to_bgr(parse_color(fill).expect("validated")),
        fill_gradient: None,
        border_color: color_to_bgr(parse_color(border).expect("validated")),
        border_width: 20,
        round_ratio: 0,
        border_style: 0,
        arrow_start: 0,
        arrow_end: 0,
        anchored: visual.placement == VisualPlacement::Inline,
        description: Some(description.to_string()),
        image_fill_dropped: false,
        text_margins: None,
        text_vert_align: None,
    };
    let paragraph_lists = vec![hwp_model::ParagraphList {
        header_data: Vec::new(),
        paragraphs: text
            .split('\n')
            .map(|line| hwp_model::Paragraph {
                chars: line.chars().map(hwp_model::HwpChar::Text).collect(),
                char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
                ..hwp_model::Paragraph::default()
            })
            .collect(),
    }];
    attach_control(
        document,
        location,
        hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists,
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![shape],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    )
}

/// Where a floating picture goes among the leading controls of its paragraph: after the section and
/// column definitions, headers, footers and page numbers, and after the floating pictures it is
/// stacked on. Any other control, such as the start of a field, ends the leading run, so the
/// picture never becomes part of a field's content.
fn floating_index(paragraph: &hwp_model::Paragraph, z_order: u32) -> usize {
    use hwp_model::ctrl_char::{HEADER_FOOTER, OBJECT, PAGE_CONTROL, SECTION_COLUMN_DEF};

    paragraph
        .chars
        .iter()
        .zip(&paragraph.controls)
        .take_while(|(char, control)| match (char, control) {
            (
                hwp_model::HwpChar::ExtCtrl { code: OBJECT, .. },
                hwp_model::Control::Picture(earlier),
            ) => !earlier.treat_as_char && earlier.z_order <= z_order,
            (hwp_model::HwpChar::ExtCtrl { code, .. }, _) => {
                matches!(*code, SECTION_COLUMN_DEF | HEADER_FOOTER | PAGE_CONTROL)
            }
            _ => false,
        })
        .count()
}

/// Attaches an inline object after the paragraph text and a floating picture before it. Hangul
/// measures a paragraph-anchored object from the line that holds its control, and its own files
/// put that control first (gt880 set, #880). The floating pictures of a paragraph are written in
/// ascending `z_order`, because `ahwp render` paints them in document order (rule B20).
fn attach_control(
    document: &mut hwp_model::Document,
    location: ResolvedLocation,
    control: hwp_model::Control,
) -> Result<(), ComposeError> {
    let paragraph = document
        .sections
        .get_mut(location.section)
        .and_then(|section| section.paragraphs.get_mut(location.paragraph))
        .and_then(|anchor| match location.place {
            Place::Body => Some(anchor),
            Place::HeaderFooter {
                ctrl_id,
                pages,
                paragraph,
            } => anchor
                .controls
                .iter_mut()
                .find(|control| header_footer(control, ctrl_id, pages).is_some())
                .and_then(|control| match control {
                    hwp_model::Control::Generic(generic) => generic.paragraph_lists.first_mut(),
                    _ => None,
                })
                .and_then(|list| list.paragraphs.get_mut(paragraph)),
            Place::Cell(cell, paragraph) => anchor
                .controls
                .iter_mut()
                .find_map(|control| match control {
                    hwp_model::Control::Table(table) => Some(table),
                    _ => None,
                })
                .and_then(|table| table.cells.get_mut(cell))
                .and_then(|cell| cell.paragraphs.get_mut(paragraph)),
        })
        .ok_or_else(|| compile_error("$.visuals.location", "compiled location disappeared"))?;
    let ctrl_id = control.ctrl_id();
    let object = hwp_model::HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::OBJECT,
        ctrl_id,
        payload: hwp_convert::field::rev_payload(&ctrl_id),
        ctrl_index: Some(paragraph.controls.len() as u32),
    };
    if let hwp_model::Control::Picture(picture) = &control
        && !picture.treat_as_char
    {
        let index = floating_index(paragraph, picture.z_order);
        let at: u32 = paragraph.chars[..index]
            .iter()
            .map(hwp_model::HwpChar::wchar_width)
            .sum();
        for (start, _) in &mut paragraph.char_shape_runs {
            if *start > at {
                *start += object.wchar_width();
            }
        }
        paragraph.chars.insert(index, object);
        paragraph.controls.insert(index, control);
        hwp_convert::field::relink_ctrl_index(paragraph);
    } else {
        paragraph.chars.push(object);
        paragraph.controls.push(control);
    }
    paragraph.header.ctrl_mask = 0;
    paragraph.line_segs.clear();
    Ok(())
}

fn image_mime(bytes: &[u8]) -> Result<&'static str, ComposeError> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Ok("image/png"),
        [0xFF, 0xD8, ..] => Ok("image/jpeg"),
        [b'G', b'I', b'F', ..] => Ok("image/gif"),
        [b'B', b'M', ..] => Ok("image/bmp"),
        _ => Err(compile_error(
            "$.visuals",
            "only PNG, JPEG, GIF, and BMP raster images are allowed",
        )),
    }
}

fn image_extension(bytes: &[u8]) -> Result<&'static str, ComposeError> {
    Ok(match image_mime(bytes)? {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => unreachable!(),
    })
}

fn parse_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some([
        u8::from_str_radix(&hex[0..2], 16).ok()?,
        u8::from_str_radix(&hex[2..4], 16).ok()?,
        u8::from_str_radix(&hex[4..6], 16).ok()?,
    ])
}

fn color_to_bgr([r, g, b]: [u8; 3]) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

fn hwp_to_mm(value: i32) -> f32 {
    (f64::from(value) * 25.4 / 7200.0) as f32
}

fn mm_to_hwp(value: f32) -> i32 {
    (value * 7200.0 / 25.4).round().max(1.0) as i32
}

fn target_description(title: Option<&str>, alt: &str) -> String {
    match title.map(str::trim).filter(|title| !title.is_empty()) {
        Some(title) if title != alt.trim() => format!("{title}\n\n{}", alt.trim()),
        _ => alt.trim().to_string(),
    }
}

fn is_invalid_authoring_character(character: char) -> bool {
    character == '\r'
        || !matches!(
            character as u32,
            0x9 | 0xA | 0xD | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
        )
}

fn valid_id(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
        && value.len() <= 64
        && chars.all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn issue(code: &str, path: impl Into<String>, message: impl Into<String>) -> SpecIssue {
    SpecIssue {
        code: code.to_string(),
        path: path.into(),
        message: message.into(),
        measured_tenths_mm: None,
    }
}

fn validation_issue(
    code: &str,
    path: impl Into<String>,
    message: impl Into<String>,
) -> ComposeError {
    ComposeError::Validation {
        issues: vec![issue(code, path, message)],
    }
}

fn compile_error(path: impl Into<String>, message: impl Into<String>) -> ComposeError {
    ComposeError::Compile {
        path: path.into(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_files_under_two_names_are_held_once() {
        let dir = std::env::temp_dir().join(format!("ahwp-equal-assets-{}", std::process::id()));
        // Not `create_dir_all`: a directory another program left there is not this test's to remove.
        std::fs::create_dir(&dir).unwrap();
        for name in ["one.png", "two.png"] {
            std::fs::write(dir.join(name), b"equal bytes").unwrap();
        }
        let mut store = AssetStore::new(&dir, &[]);
        let [one, two] =
            ["one.png", "two.png"].map(|name| store.read_asset(Path::new(name), "$", 64).unwrap());
        assert!(Rc::ptr_eq(&one, &two));
        assert_eq!(store.total_bytes, one.len() as u64);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unsafe_svg_is_rejected_fail_closed() {
        for hostile in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><script/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///etc/passwd"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect onload="alert(1)"/></svg>"#,
            r#"<!DOCTYPE svg><svg xmlns="http://www.w3.org/2000/svg"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text>font required</text></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:evil="urn:evil"><evil:rect/></svg>"#,
            r#"<evil:svg xmlns:evil="http://www.w3.org/2000/svg"><evil:rect/></evil:svg>"#,
        ] {
            assert!(
                sanitize_svg(hostile).is_err(),
                "accepted hostile SVG: {hostile}"
            );
        }
    }

    #[test]
    fn svg_numeric_and_path_surface_is_bounded_and_canonical() {
        for rejected in [
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 NaN 10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000001 10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><path d="M0 0L1 1"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 0 10"/>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="-1" height="2"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><g transform="scale(1000000)"><rect width="1" height="1"/></g></svg>"#,
        ] {
            assert!(sanitize_svg(rejected).is_err(), "accepted {rejected}");
        }

        let input = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0,10,10"><rect y="0" x="0" width="10.0" height="10" fill="#abcdef"/></svg>"##;
        let canonical = sanitize_svg(input).unwrap();
        assert_eq!(
            canonical,
            r##"<svg viewBox="0 0 10 10" xmlns="http://www.w3.org/2000/svg"><rect fill="#ABCDEF" height="10" width="10" x="0" y="0"/></svg>"##
        );
        assert_eq!(sanitize_svg(&canonical).unwrap(), canonical);
    }

    #[test]
    fn sanitized_svg_raster_is_deterministic_and_nonempty() {
        let canonical = sanitize_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="#2563eb"/></svg>"##,
        )
        .unwrap();
        let dimensions = VisualDimensions {
            width_mm: 20.0,
            height_mm: 20.0,
            width_px: 96,
            height_px: 96,
        };
        let raster = |svg: &str| {
            hwp_convert::svg::rasterize_svg_png(
                svg,
                dimensions.width_px,
                dimensions.height_px,
                1 << 20,
            )
            .unwrap()
        };
        let first = raster(&canonical);
        let second = raster(&canonical);
        assert_eq!(first, second);
        assert_eq!(sha256_hex(&first), sha256_hex(&second));
        let decoded = image::load_from_memory(&first).unwrap().to_rgba8();
        assert!(decoded.pixels().any(|pixel| pixel[3] != 0));

        let empty = sanitize_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="none"/></svg>"#,
        )
        .unwrap();
        assert!(
            hwp_convert::svg::rasterize_svg_png(
                &empty,
                dimensions.width_px,
                dimensions.height_px,
                1 << 20
            )
            .is_err()
        );
    }

    #[test]
    fn svg_fallback_writes_png_and_reopens_for_both_targets() {
        let root = std::env::temp_dir().join(format!(
            "hwp-v2-svg-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "-")
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0,10,10"><rect y="1" x="1" width="8" height="8" fill="#2563eb"/></svg>"##;
        std::fs::write(root.join("visual.svg"), source).unwrap();
        let input = r#"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[{"id":"vector","location":{"section":0,"paragraph":0},"policy":{"hwp":"force_visual_fallback","hwpx":"force_visual_fallback"},"alt":"blue square","width_mm":30,"height_mm":30,"content":{"type":"svg","path":"visual.svg"}}]
        }"#;
        let spec = parse_spec_v2(input, SpecInputFormat::Json).unwrap();

        for extension in ["hwpx", "hwp"] {
            let output = root.join(format!("vector.{extension}"));
            let compiled = compile_spec_v2(&spec, &root, &output, false, &[]).unwrap();
            let visual = &compiled.report.visuals[0];
            assert_eq!(
                visual.resolved_representation,
                VisualRepresentation::VisualFallback
            );
            assert!(visual.source_sha256.is_some());
            assert!(visual.sanitized_svg_sha256.is_some());
            assert!(visual.media_sha256.is_some());
            assert_eq!(visual.media_type.as_deref(), Some("image/png"));
            assert_ne!(visual.source_sha256, visual.sanitized_svg_sha256);
            assert_ne!(visual.sanitized_svg_sha256, visual.media_sha256);
            if extension == "hwpx" {
                hwpx::write_document(&compiled.document, &output).unwrap();
            } else {
                hwp5::write_document(&compiled.document, &output, &hwp5::WriteOptions::default())
                    .unwrap();
            }
            let reopened = if extension == "hwpx" {
                hwpx::read_document(&output).unwrap().document
            } else {
                hwp5::read_document(&output).unwrap().document
            };
            assert!(
                reopened
                    .bin_streams
                    .iter()
                    .any(|stream| stream.data.starts_with(&[0x89, b'P', b'N', b'G']))
            );
            assert!(
                reopened
                    .bin_streams
                    .iter()
                    .all(|stream| !stream.data.starts_with(b"<svg"))
            );
            let rendered = hwp_render::render_document(
                &reopened,
                &hwp_render::RenderOptions {
                    dpi: 72.0,
                    font_dirs: Vec::new(),
                },
            )
            .unwrap();
            assert!(rendered.pages.iter().any(|page| {
                page.pixels().iter().any(|pixel| {
                    pixel.blue() > pixel.red().saturating_add(20)
                        && pixel.blue() > pixel.green().saturating_add(10)
                })
            }));
            let pdf = hwp_render::render_document_pdf(
                &reopened,
                &hwp_render::RenderOptions::default(),
                None,
            )
            .unwrap();
            assert!(pdf.data.starts_with(b"%PDF-") && pdf.data.len() > 1_000);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sandbox_roots_bind_visual_assets() {
        let root = std::env::temp_dir().join(format!(
            "hwp-v2-roots-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "-")
        ));
        let _ = std::fs::remove_dir_all(&root);
        let sandbox = root.join("sandbox");
        std::fs::create_dir_all(&sandbox).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([10, 20, 30, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        std::fs::write(root.join("asset.png"), png.into_inner()).unwrap();
        let input = r#"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[{"id":"image","location":{"section":0,"paragraph":0},"alt":"pixel","width_mm":20,"height_mm":20,"content":{"type":"image","path":"asset.png"}}]
        }"#;
        let spec = parse_spec_v2(input, SpecInputFormat::Json).unwrap();

        // An asset below base_dir but outside the allowed roots is rejected.
        let sandbox_only = vec![std::fs::canonicalize(&sandbox).unwrap()];
        let error = match compile_spec_v2(&spec, &root, &root.join("out.hwpx"), true, &sandbox_only)
        {
            Ok(_) => panic!("visual asset outside roots must fail"),
            Err(error) => error,
        };
        assert!(
            error
                .issues()
                .iter()
                .any(|issue| issue.message.contains("asset_snapshot_outside_roots")),
            "{:?}",
            error.issues()
        );

        // An asset under the allowed roots composes as usual.
        let parent_root = vec![std::fs::canonicalize(&root).unwrap()];
        let compiled = compile_spec_v2(&spec, &root, &root.join("out.hwpx"), true, &parent_root)
            .expect("visual asset under roots");
        assert_eq!(compiled.report.visuals[0].kind, "image");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn target_policy_is_distinct_and_fails_closed_by_default() {
        let default = VisualPolicyByTarget::default();
        assert_eq!(
            TargetFormat::Hwp.policy(default),
            VisualPolicy::RequiredNative
        );
        assert_eq!(
            TargetFormat::Hwpx.policy(default),
            VisualPolicy::RequiredNative
        );
        let split = VisualPolicyByTarget {
            hwp: VisualPolicy::PreferNative,
            hwpx: VisualPolicy::ForceVisualFallback,
        };
        assert_eq!(TargetFormat::Hwp.policy(split), VisualPolicy::PreferNative);
        assert_eq!(
            TargetFormat::Hwpx.policy(split),
            VisualPolicy::ForceVisualFallback
        );
    }

    #[test]
    fn multiline_native_textboxes_reopen_and_report_is_redacted() {
        let input = r##"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[
            {"id":"box1","location":{"section":0,"paragraph":0},"policy":{"hwpx":"required_native"},"title":"SECRET TITLE","alt":"SECRET ALT","width_mm":40,"height_mm":20,"content":{"type":"text_box","text":"first\nsecond","fill":"#FFFFFF","border":"#000000"}},
            {"id":"box2","location":{"section":0,"paragraph":0},"policy":{"hwpx":"required_native"},"alt":"second box","width_mm":30,"height_mm":15,"content":{"type":"text_box","text":"third","fill":"#FFFFFF","border":"#000000"}}
          ]
        }"##;
        let spec = parse_spec_v2(input, SpecInputFormat::Json).unwrap();
        let root = std::env::temp_dir().join(format!(
            "hwp-v2-textbox-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("test")
                .replace(':', "-")
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let output = root.join("boxes.hwpx");
        let compiled = compile_spec_v2(&spec, &root, &output, false, &[]).unwrap();
        let report = serde_json::to_string(&compiled.report).unwrap();
        assert!(!report.contains("SECRET TITLE"));
        assert!(!report.contains("SECRET ALT"));
        assert_eq!(compiled.report.target_format, "hwpx");
        assert_eq!(
            compiled.report.visuals[0].resolved_representation,
            VisualRepresentation::Native
        );
        hwpx::write_document(&compiled.document, &output).unwrap();
        let reopened = hwpx::read_document(&output).unwrap().document;
        let shapes = reopened.sections[0].paragraphs[0]
            .controls
            .iter()
            .filter_map(|control| match control {
                hwp_model::Control::Generic(generic) if generic.ctrl_id == *b"rect" => {
                    Some(generic)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(shapes.len(), 2);
        assert_eq!(shapes[0].paragraph_lists.len(), 1);
        assert_eq!(shapes[0].paragraph_lists[0].paragraphs.len(), 2);
        assert_eq!(
            shapes[0].gso_shapes[0].description.as_deref(),
            Some("SECRET TITLE\n\nSECRET ALT")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn carriage_return_is_rejected_before_native_xml_write() {
        let input = r#"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[{"id":"box","location":{"section":0,"paragraph":0},"policy":{"hwpx":"required_native"},"title":"\r","alt":"safe alt","width_mm":40,"height_mm":20,"content":{"type":"text_box","text":"bad\rtext"}}]
        }"#;
        let spec = parse_spec_v2(input, SpecInputFormat::Json).unwrap();
        let error = match compile_spec_v2(&spec, Path::new("."), Path::new("out.hwpx"), true, &[]) {
            Ok(_) => panic!("CR must be rejected"),
            Err(error) => error,
        };
        let ComposeError::Validation { issues } = error else {
            panic!("expected validation error")
        };
        assert!(
            issues.iter().any(
                |issue| issue.code == "invalid_accessibility" && issue.path.ends_with(".title")
            )
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.code == "invalid_text"
                    && issue.path == "$.visuals[0].content.text")
        );
    }

    #[test]
    fn a_text_box_color_is_refused_at_its_field() {
        let input = r#"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[{"id":"box","location":{"section":0,"paragraph":0},"alt":"box","width_mm":40,"height_mm":20,"content":{"type":"text_box","text":"text","fill":"red","border":"blue"}}]
        }"#;
        let spec = parse_spec_v2(input, SpecInputFormat::Json).unwrap();
        let Err(ComposeError::Validation { issues }) =
            compile_spec_v2(&spec, Path::new("."), Path::new("out.hwpx"), true, &[])
        else {
            panic!("expected validation error")
        };
        let paths: Vec<_> = issues.iter().map(|issue| issue.path.as_str()).collect();
        assert_eq!(
            paths,
            ["$.visuals[0].content.fill", "$.visuals[0].content.border"]
        );
    }

    #[test]
    fn schema_field_bounds_are_followed_by_runtime_path_and_crop_semantic_gates() {
        let overlong = "가".repeat(MAX_ASSET_PATH_BYTES / "가".len() + 1);
        assert!(overlong.chars().count() <= MAX_ASSET_PATH_CHARS);
        assert!(overlong.len() > MAX_ASSET_PATH_BYTES);
        let path_input = format!(
            r#"{{
              "version":"2.0",
              "document":{{"version":"1.0","sections":[{{"blocks":[{{"type":"paragraph","runs":[{{"type":"text","text":"anchor"}}]}}]}}]}},
              "visuals":[{{"id":"image","location":{{"section":0,"paragraph":0}},"alt":"image","width_mm":20,"height_mm":20,"content":{{"type":"image","path":"{overlong}"}}}}]
            }}"#
        );
        let spec = parse_spec_v2(&path_input, SpecInputFormat::Json).unwrap();
        let error = match compile_spec_v2(&spec, Path::new("."), Path::new("out.hwpx"), true, &[]) {
            Ok(_) => panic!("over-byte-limit path must fail"),
            Err(error) => error,
        };
        let ComposeError::Validation { issues } = error else {
            panic!("expected validation error")
        };
        assert!(issues.iter().any(|issue| {
            issue.code == "invalid_asset_path" && issue.path == "$.visuals[0].content.path"
        }));

        // This object satisfies the schema's independent 0..1 field bounds.
        // Cross-property arithmetic is intentionally a typed runtime gate.
        let crop_input = r#"{
          "version":"2.0",
          "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"anchor"}]}]}]},
          "visuals":[{"id":"crop","location":{"section":0,"paragraph":0},"alt":"crop","width_mm":20,"height_mm":20,"content":{"type":"image","path":"missing.png","crop":{"x":0.8,"y":0.0,"width":0.3,"height":1.0}}}]
        }"#;
        let spec = parse_spec_v2(crop_input, SpecInputFormat::Json).unwrap();
        let error = match compile_spec_v2(&spec, Path::new("."), Path::new("out.hwpx"), true, &[]) {
            Ok(_) => panic!("crop sum must fail at runtime"),
            Err(error) => error,
        };
        let ComposeError::Validation { issues } = error else {
            panic!("expected validation error")
        };
        assert!(
            issues
                .iter()
                .any(|issue| issue.code == "invalid_crop"
                    && issue.path == "$.visuals[0].content.crop")
        );
    }

    #[test]
    fn checked_in_v2_contract_example_and_schema_hashes_are_frozen() {
        let example = include_str!("../../../examples/document-spec-v2/basic.json");
        let spec = parse_spec_v2(example, SpecInputFormat::Json).expect("v2 example parses");
        let base_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join("examples/document-spec-v2");
        for extension in ["hwp", "hwpx"] {
            let output = PathBuf::from(format!("contract.{extension}"));
            let compiled = compile_spec_v2(&spec, &base_dir, &output, true, &[])
                .expect("v2 example compiles for both targets");
            assert_eq!(compiled.report.target_format, extension);
            assert_eq!(compiled.report.visuals.len(), 1);
            assert_eq!(
                compiled.report.visuals[0].resolved_representation,
                VisualRepresentation::VisualFallback
            );
            let report = serde_json::to_string(&compiled.report).unwrap();
            for redacted in [
                "visual.svg",
                "Blue square",
                "A blue square inside a transparent margin.",
            ] {
                assert!(!report.contains(redacted), "report leaked {redacted:?}");
            }
        }

        let text_box = parse_spec_v2(
            include_str!("../../../examples/document-spec-v2/native-text-box.json"),
            SpecInputFormat::Json,
        )
        .expect("native text-box example parses");
        let compiled = compile_spec_v2(
            &text_box,
            &base_dir,
            Path::new("native-text-box.hwpx"),
            true,
            &[],
        )
        .expect("native text-box example compiles for HWPX");
        assert_eq!(
            compiled.report.visuals[0].resolved_representation,
            VisualRepresentation::Native
        );
        assert!(compiled.report.visuals[0].media_sha256.is_none());

        let spec_schema: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../schemas/document-spec-v2.schema.json"
        ))
        .expect("DocumentSpec v2 schema JSON");
        let report_schema: serde_json::Value = serde_json::from_slice(include_bytes!(
            "../../../schemas/document-report-v2.schema.json"
        ))
        .expect("DocumentReport v2 schema JSON");
        assert_eq!(
            spec_schema["$id"],
            "https://hwp-cli.staix.net/schemas/document-spec-v2.schema.json"
        );
        assert_eq!(
            report_schema["$id"],
            "https://hwp-cli.staix.net/schemas/document-report-v2.schema.json"
        );
        assert_eq!(
            spec_schema["properties"]["visuals"]["maxItems"],
            MAX_VISUALS
        );
        assert_eq!(
            spec_schema["$defs"]["visual"]["properties"]["content"]["oneOf"]
                .as_array()
                .unwrap()
                .len(),
            6
        );
        for raw_field in ["path", "title", "alt", "description", "output"] {
            assert!(
                report_schema["properties"].get(raw_field).is_none(),
                "report root exposes {raw_field}"
            );
            assert!(
                report_schema["$defs"]["visualReport"]["properties"]
                    .get(raw_field)
                    .is_none(),
                "visual report exposes {raw_field}"
            );
        }

        for (bytes, expected) in [
            (
                include_bytes!("../../../schemas/document-spec-v1.schema.json").as_slice(),
                "70166038d870f4644b4901d72555de000109e030b13664ff1c8a365eac5b986d",
            ),
            (
                include_bytes!("../../../schemas/document-spec-v2.schema.json").as_slice(),
                "15cd3519acad6fc7294eee28c5fb03c7090d0fe870a5ec1a0800ab73db17888a",
            ),
            (
                include_bytes!("../../../schemas/document-report-v2.schema.json").as_slice(),
                "8e36f9a63f2f7337aa91aa8ddb97876e0ad9370ea41e38b717ca0dd53bcfd4c0",
            ),
        ] {
            assert_eq!(sha256_hex(bytes), expected);
        }
    }
}
