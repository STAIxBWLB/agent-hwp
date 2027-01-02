//! LineSegLayouter restores saved line layout (PARA_LINE_SEG)
//! into a DisplayList.
//!
//! Coordinate interpretation established by measurement (U1):
//! - `v_pos`: relative to the page body top; resets to zero on each page.
//! - Baseline y = body_top + v_pos + baseline_gap.
//! - `col_start`/`seg_width`: relative to the body area's left edge.
//! - Page boundary: a decreasing v_pos starts a new page (v1 heuristic).
//!
//! Incomplete-file handling, measured in real-world HWPX files:
//! - Tool-generated files may save one lineseg per paragraph with v_pos
//!   assuming one line. Wrap greedily at the segment width and use a flow cursor.
//!   Baseline = max(saved-position baseline, previous content's bottom).
//!   Complete files retain their saved positions because those are larger;
//!   incomplete files only have overlapping content moved down.
//! - Paragraphs without linesegs use fallback layout at the body width.

use std::borrow::Cow;
use std::collections::HashSet;

use hwp_model::{
    BorderFill, Caption, CaptionSide, CharShapeId, Control, Document, HwpChar, HwpUnit, PageDef,
    Paragraph, Section, Table,
};

use crate::display::{DisplayList, Fill, FillRule, Gradient, Item, PageList, PathCmd, Stroke};
use crate::error::RenderError;
use crate::fonts::FontStore;
use crate::footnote::{self, Note};
use crate::issues::{RenderIssueAccumulator, RenderIssueCode};
use crate::segment_map::{CarriedSegments, SegmentMap, SegmentRecorder};
use crate::shape::{CharCursor, InlineItem, shape_range_flow, shape_range_page};
use crate::tab::TabStop;

/// Work and memory budgets applied before certification layout begins.
pub const CERTIFICATION_MAX_PAGES: usize = 4_096;
pub const CERTIFICATION_MAX_DISPLAY_ITEMS: usize = 1_000_000;

#[derive(Debug, Clone, Copy)]
pub struct LayoutBudget {
    pub max_pages: usize,
    pub max_display_items: usize,
    pub max_paragraphs: usize,
    pub max_cells: usize,
    pub max_objects: usize,
    pub max_glyphs: usize,
    pub max_nesting_depth: usize,
    pub max_line_segments: usize,
    pub max_raw_records: usize,
    pub max_raw_bytes: u64,
    pub max_shape_points: usize,
    pub max_gradient_stops: usize,
    pub max_unique_image_bytes: u64,
    pub max_referenced_image_bytes: u64,
    pub max_estimated_work: u64,
}

impl LayoutBudget {
    pub const fn certification() -> Self {
        Self {
            max_pages: CERTIFICATION_MAX_PAGES,
            max_display_items: CERTIFICATION_MAX_DISPLAY_ITEMS,
            max_paragraphs: 20_000,
            max_cells: 100_000,
            max_objects: 20_000,
            max_glyphs: 5_000_000,
            max_nesting_depth: 64,
            max_line_segments: 1_000_000,
            max_raw_records: 200_000,
            max_raw_bytes: 64 * 1024 * 1024,
            max_shape_points: 1_000_000,
            max_gradient_stops: 100_000,
            max_unique_image_bytes: 128 * 1024 * 1024,
            max_referenced_image_bytes: 256 * 1024 * 1024,
            max_estimated_work: 10_000_000,
        }
    }
}

#[derive(Default)]
struct LayoutUsage {
    pages: usize,
    display_items: usize,
    paragraphs: usize,
    cells: usize,
    objects: usize,
    glyphs: usize,
    line_segments: usize,
    raw_records: usize,
    raw_bytes: u64,
    shape_points: usize,
    gradient_stops: usize,
    unique_image_bytes: u64,
    referenced_image_bytes: u64,
    estimated_work: u64,
    unique_images: HashSet<(usize, usize)>,
}

impl LayoutUsage {
    fn charge_usize(
        value: &mut usize,
        amount: usize,
        limit: usize,
        label: &str,
    ) -> Result<(), RenderError> {
        *value = value
            .checked_add(amount)
            .ok_or_else(|| budget_error(label))?;
        if *value > limit {
            return Err(budget_error(label));
        }
        Ok(())
    }

    fn charge_u64(
        value: &mut u64,
        amount: u64,
        limit: u64,
        label: &str,
    ) -> Result<(), RenderError> {
        *value = value
            .checked_add(amount)
            .ok_or_else(|| budget_error(label))?;
        if *value > limit {
            return Err(budget_error(label));
        }
        Ok(())
    }

    fn visit_paragraph(
        &mut self,
        doc: &Document,
        paragraph: &Paragraph,
        budget: &LayoutBudget,
        depth: usize,
    ) -> Result<(), RenderError> {
        if depth > budget.max_nesting_depth {
            return Err(budget_error("nesting_depth"));
        }
        Self::charge_usize(&mut self.paragraphs, 1, budget.max_paragraphs, "paragraphs")?;
        let glyphs = usize::try_from(paragraph.wchar_len()).map_err(|_| budget_error("glyphs"))?;
        Self::charge_usize(&mut self.glyphs, glyphs, budget.max_glyphs, "glyphs")?;
        Self::charge_u64(
            &mut self.estimated_work,
            u64::try_from(glyphs).map_err(|_| budget_error("estimated_work"))?,
            budget.max_estimated_work,
            "estimated_work",
        )?;
        if paragraph.header.break_type & 0x04 != 0 {
            Self::charge_usize(&mut self.pages, 1, budget.max_pages, "pages")?;
        }
        Self::charge_usize(
            &mut self.line_segments,
            paragraph.line_segs.len(),
            budget.max_line_segments,
            "line_segments",
        )?;
        Self::charge_u64(
            &mut self.estimated_work,
            u64::try_from(paragraph.line_segs.len()).map_err(|_| budget_error("estimated_work"))?,
            budget.max_estimated_work,
            "estimated_work",
        )?;
        let mut previous_v_pos = None;
        for segment in &paragraph.line_segs {
            if previous_v_pos.is_some_and(|previous| segment.v_pos < previous) {
                Self::charge_usize(&mut self.pages, 1, budget.max_pages, "pages")?;
            }
            previous_v_pos = Some(segment.v_pos);
        }
        for control in &paragraph.controls {
            Self::charge_usize(&mut self.objects, 1, budget.max_objects, "objects")?;
            Self::charge_u64(
                &mut self.estimated_work,
                8,
                budget.max_estimated_work,
                "estimated_work",
            )?;
            match control {
                Control::Picture(picture) => {
                    if let Some(bytes) = doc.resolve_bin(&picture.bin_ref) {
                        let bytes_len = u64::try_from(bytes.len())
                            .map_err(|_| budget_error("referenced_image_bytes"))?;
                        Self::charge_u64(
                            &mut self.referenced_image_bytes,
                            bytes_len,
                            budget.max_referenced_image_bytes,
                            "referenced_image_bytes",
                        )?;
                        let identity = (bytes.as_ptr() as usize, bytes.len());
                        if self.unique_images.insert(identity) {
                            Self::charge_u64(
                                &mut self.unique_image_bytes,
                                bytes_len,
                                budget.max_unique_image_bytes,
                                "unique_image_bytes",
                            )?;
                        }
                    }
                }
                Control::Table(table) => {
                    Self::charge_usize(
                        &mut self.cells,
                        table.cells.len(),
                        budget.max_cells,
                        "cells",
                    )?;
                    for cell in &table.cells {
                        for nested in &cell.paragraphs {
                            self.visit_paragraph(doc, nested, budget, depth + 1)?;
                        }
                    }
                }
                Control::Generic(generic) => {
                    self.visit_raw_records(&generic.raw_children, budget)?;
                    // Every structured shape can allocate a path even when it has no explicit
                    // point list (rect/ellipse synthesize their geometry). Count the shapes,
                    // not just their points, before any path construction.
                    Self::charge_usize(
                        &mut self.objects,
                        generic.gso_shapes.len(),
                        budget.max_objects,
                        "objects",
                    )?;
                    Self::charge_u64(
                        &mut self.estimated_work,
                        u64::try_from(generic.gso_shapes.len())
                            .map_err(|_| budget_error("estimated_work"))?
                            .saturating_mul(3),
                        budget.max_estimated_work,
                        "estimated_work",
                    )?;
                    for shape in &generic.gso_shapes {
                        Self::charge_usize(
                            &mut self.shape_points,
                            shape.points.len(),
                            budget.max_shape_points,
                            "shape_points",
                        )?;
                        if let Some(gradient) = &shape.fill_gradient {
                            Self::charge_usize(
                                &mut self.gradient_stops,
                                gradient.stops.len(),
                                budget.max_gradient_stops,
                                "gradient_stops",
                            )?;
                        }
                    }
                    for list in &generic.paragraph_lists {
                        for nested in &list.paragraphs {
                            self.visit_paragraph(doc, nested, budget, depth + 1)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn visit_raw_records(
        &mut self,
        records: &[hwp_model::OpaqueRecord],
        budget: &LayoutBudget,
    ) -> Result<(), RenderError> {
        let mut stack: Vec<(&hwp_model::OpaqueRecord, usize)> =
            records.iter().map(|record| (record, 1)).collect();
        while let Some((record, depth)) = stack.pop() {
            if depth > budget.max_nesting_depth {
                return Err(budget_error("raw_nesting_depth"));
            }
            Self::charge_usize(
                &mut self.raw_records,
                1,
                budget.max_raw_records,
                "raw_records",
            )?;
            Self::charge_u64(
                &mut self.raw_bytes,
                u64::try_from(record.data.len()).map_err(|_| budget_error("raw_bytes"))?,
                budget.max_raw_bytes,
                "raw_bytes",
            )?;
            Self::charge_u64(
                &mut self.estimated_work,
                1 + u64::try_from(record.data.len() / 8)
                    .map_err(|_| budget_error("estimated_work"))?,
                budget.max_estimated_work,
                "estimated_work",
            )?;
            stack.extend(record.children.iter().map(|child| (child, depth + 1)));
        }
        Ok(())
    }

    fn finish_estimate(&mut self, budget: &LayoutBudget) -> Result<(), RenderError> {
        let item_estimate = self
            .paragraphs
            .checked_mul(4)
            .and_then(|value| value.checked_add(self.cells.saturating_mul(8)))
            .and_then(|value| value.checked_add(self.objects.saturating_mul(8)))
            .and_then(|value| value.checked_add(self.glyphs))
            .ok_or_else(|| budget_error("display_items"))?;
        Self::charge_usize(
            &mut self.display_items,
            item_estimate,
            budget.max_display_items,
            "display_items",
        )?;
        Self::charge_u64(
            &mut self.estimated_work,
            u64::try_from(item_estimate).map_err(|_| budget_error("estimated_work"))?,
            budget.max_estimated_work,
            "estimated_work",
        )
    }
}

fn budget_error(label: &str) -> RenderError {
    RenderError::LayoutBudgetExceeded {
        resource: label.to_string(),
    }
}

fn preflight_layout_budget(doc: &Document, budget: &LayoutBudget) -> Result<(), RenderError> {
    let mut usage = LayoutUsage {
        pages: doc.sections.len(),
        ..LayoutUsage::default()
    };
    if usage.pages > budget.max_pages {
        return Err(budget_error("pages"));
    }
    for section in &doc.sections {
        for paragraph in &section.paragraphs {
            usage.visit_paragraph(doc, paragraph, budget, 0)?;
        }
    }
    usage.finish_estimate(budget)
}

/// Default tab interval (40pt = 4000 HWPUNIT).
pub(crate) const TAB_INTERVAL_PT: f32 = 40.0;

/// Approximate inter-column horizontal gap when no linked text-box candidate exists (pt).
const COL_GAP_PT: f32 = 14.0;

/// Minimum measured overflow reported for a row with a stored height (pt).
/// Avoid warnings on every table from rounding and residual advance errors (~0.1pt per line).
const CELL_CONTENT_OVERFLOW_EPSILON_PT: f32 = 1.0;

/// Pattern scale for tab-leader dashes, in pt.
///
/// `dash_pattern` scales its on/off run lengths by the stroke width, which is right for
/// border lines (a thicker border wants proportionally longer dashes) but wrong for a tab
/// leader: leader pitch is a typographic convention independent of how thin the mark is.
/// Passing the 0.5pt stroke width produced a 1.5pt pitch - dense enough to read as a solid
/// rule.
///
/// Measured against a Hancom-exported PDF of a dotted-leader table of contents (rasterised at
/// 300dpi, long leader runs of 135-139 marks): mark 1.20pt, gap 1.92pt, pitch 3.12pt. The
/// mark-to-gap ratio there is ~1:1.6, which `dash_pattern`'s `[1u, 2u]` dot style already
/// matches; only the scale was wrong. `u = 1.04` reproduces that 3.12pt pitch.
///
/// Note this still differs from Hancom structurally: Hancom draws leaders as repeated glyph
/// characters (a `TJ` run of the leader char), not as a stroked dash pattern. This constant
/// matches the resulting rhythm, not the mechanism.
const LEADER_DASH_SCALE: f32 = 1.04;

/// Overflow ratio that identifies a single-lineseg paragraph as an incomplete cache.
///
/// Genuine lines fill their segment width; residual advance differences from Hangul can cause
/// slight overflow (private 13-page measurement: two paragraphs, 0.72% and 1.52% over 463.3pt).
/// Rewrapping these adds lines and shifts pages (13 pages became 15). Actual stub caches
/// contain a whole paragraph on one line and overflow by tens to hundreds of percent.
/// Use a ratio rather than font size so large fonts in narrow cells receive no excessive allowance.
const CACHE_OVERFLOW_TOLERANCE: f32 = 1.05;

/// Partition text-box paragraphs into column ranges. A decreasing line v_pos indicates
/// Hangul flowed into a new column. Paragraphs without line layout stay in the current column.
pub(crate) fn split_columns(paras: &[&Paragraph]) -> Vec<std::ops::Range<usize>> {
    let mut cols = Vec::new();
    let mut start = 0usize;
    let mut prev: Option<i32> = None;
    for (i, p) in paras.iter().enumerate() {
        if let Some(v) = p.line_segs.first().map(|s| s.v_pos) {
            if prev.is_some_and(|pv| v < pv) {
                cols.push(start..i);
                start = i;
            }
            prev = Some(v);
        }
    }
    cols.push(start..paras.len());
    cols
}

/// Continuation-column positions of linked text boxes (pt). Collect floating GSO boxes
/// with equal width, height and vertical offset farther right, in horizontal order.
fn continuation_columns(para: &Paragraph, base: &crate::gso::GsoBox) -> Vec<(f32, f32)> {
    const TOL: i32 = 200; // 2pt tolerance.
    let mut v: Vec<(f32, f32)> = para
        .controls
        .iter()
        .filter_map(|c| match c {
            Control::Generic(g) if g.ctrl_id == *b"gso " => {
                let b = crate::gso::parse_gso_box(&g.data)?;
                let same = (b.width - base.width).abs() < TOL
                    && (b.height - base.height).abs() < TOL
                    && (b.vert_offset - base.vert_offset).abs() < TOL;
                (same && !b.treat_as_char() && b.horz_offset > base.horz_offset)
                    .then_some((b.horz_offset as f32 / 100.0, b.vert_offset as f32 / 100.0))
            }
            _ => None,
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.dedup();
    v
}

/// A4 fallback for malformed documents without PAGE_DEF.
fn default_page() -> PageDef {
    PageDef {
        width: HwpUnit(59528),
        height: HwpUnit(84186),
        margin_left: HwpUnit(8504),
        margin_right: HwpUnit(8504),
        margin_top: HwpUnit(5668),
        margin_bottom: HwpUnit(4252),
        margin_header: HwpUnit(4252),
        margin_footer: HwpUnit(4252),
        gutter: HwpUnit(0),
        attr: 0,
    }
}

/// Page border definition (14-byte PAGE_BORDER_FILL; layout established by gc23 measurements).
/// Attribute u32 (reference bit0, header bit1, footer bit2, fill area bits3-4), four u16 gaps
/// (left/right/top/bottom, HWPUNIT16), then border ID u16 (one-based BORDER_FILL reference).
struct PageBorderFill {
    /// Reference bit0: false = page/body, true = paper. Measured genuine default: paper.
    paper_relative: bool,
    /// Left/right/top/bottom gaps (HWPUNIT; genuine default 1417, approximately 5mm).
    gap: [u16; 4],
    /// One-based BORDER_FILL reference. By convention, 1 has no borders on any side.
    border_fill_id: u16,
}

/// Parse the original 14-byte PAGE_BORDER_FILL payload; return None if too short.
fn parse_page_border_fill(raw: &[u8]) -> Option<PageBorderFill> {
    if raw.len() < 14 {
        return None;
    }
    let attr = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    let g = |o: usize| u16::from_le_bytes([raw[o], raw[o + 1]]);
    Some(PageBorderFill {
        paper_relative: attr & 1 != 0,
        gap: [g(4), g(6), g(8), g(10)],
        border_fill_id: g(12),
    })
}

/// Find the section's BOTH PAGE_BORDER_FILL entry.
///
/// Consume `SectionDef.page_border_fills_raw` (task 1). Entries occur in BOTH/EVEN/ODD order,
/// so BOTH is the first. EVEN/ODD selection is out of scope without genuine samples.
fn section_page_border_fill(section: &Section) -> Option<PageBorderFill> {
    let sd = section.section_def()?;
    let raw = sd.page_border_fills_raw.first()?;
    parse_page_border_fill(raw)
}

/// Page-border rectangle in page coordinates (pt).
struct PageBorderRect {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    sides: [hwp_model::BorderLine; 4],
}

/// Resolves the page-border rectangle and its left, right, top, bottom styles.
///
/// Invalid IDs, including zero, and border fills with no visible sides produce
/// `None` so documents without page borders retain their previous output.
#[allow(clippy::too_many_arguments)]
fn build_page_border_rect(
    pbf: &PageBorderFill,
    border_fills: &[BorderFill],
    paper_w: f32,
    paper_h: f32,
    body_left: f32,
    body_top: f32,
    body_right: f32,
    body_bottom: f32,
) -> Option<PageBorderRect> {
    // IDs are one-based. Zero and out-of-range values suppress output.
    let bf = (pbf.border_fill_id as usize)
        .checked_sub(1)
        .and_then(|i| border_fills.get(i))?;
    if !bf.sides.iter().any(hwp_model::BorderLine::is_visible) {
        return None;
    }
    // Convert gaps from HWPUNIT to pt. Order: left, right, top, bottom.
    let (gl, gr, gt, gb) = (
        pbf.gap[0] as f32 / 100.0,
        pbf.gap[1] as f32 / 100.0,
        pbf.gap[2] as f32 / 100.0,
        pbf.gap[3] as f32 / 100.0,
    );
    let (x1, y1, x2, y2) = if pbf.paper_relative {
        // Paper-relative borders are inset from the paper edges.
        (gl, gt, paper_w - gr, paper_h - gb)
    } else {
        // Body-relative placement remains an approximation pending Hancom samples.
        (
            body_left - gl,
            body_top - gt,
            body_right + gr,
            body_bottom + gb,
        )
    };
    Some(PageBorderRect {
        x1,
        y1,
        x2,
        y2,
        sides: bf.sides,
    })
}

/// Prepends a resolved page border so it paints behind page content.
fn prepend_page_borders(
    page: &mut PageList,
    border: &PageBorderRect,
    warnings: &mut RenderIssueAccumulator,
) {
    let mut items = crate::border::border_rectangle_items(
        border.x1,
        border.y1,
        border.x2,
        border.y2,
        &border.sides,
        [true; 4],
    );
    if !warnings.charge_display_items(items.len()) {
        return;
    }
    items.append(&mut page.items);
    page.items = items;
}

/// A region can end lower on the left than on the right. Track its
/// lowest line (#780) and last occupied column (#881 F and H) separately.
struct SwitchExtent {
    page: usize,
    bottom: f32,
    last_column: usize,
}

fn extend_switch_extent(extent: &mut Vec<SwitchExtent>, page: usize, column: usize, bottom: f32) {
    match extent.last_mut() {
        Some(last) if last.page == page => {
            last.bottom = last.bottom.max(bottom);
            last.last_column = last.last_column.max(column);
        }
        _ => extent.push(SwitchExtent {
            page,
            bottom,
            last_column: column,
        }),
    }
}

/// The x of each divider between columns of one width: the midpoints of successive gaps.
fn equal_divider_xs(body_left: f32, col_width: f32, col_gap: f32, count: usize) -> Vec<f32> {
    // Right edge of column i plus half the gap gives the divider x position.
    (0..count)
        .map(|i| body_left + (col_width + col_gap) * (i + 1) as f32 - col_gap * 0.5)
        .collect()
}

/// Prepend a divider at each of the given x positions.
fn prepend_col_dividers(
    page: &mut PageList,
    divider: &hwp_model::BorderLine,
    xs: &[f32],
    body_top: f32,
    body_bottom: f32,
    warnings: &mut RenderIssueAccumulator,
) {
    let mut items: Vec<Item> = Vec::new();
    for &x in xs {
        items.extend(crate::border::border_line_items(
            x,
            body_top,
            x,
            body_bottom,
            divider,
        ));
    }
    if !warnings.charge_display_items(items.len()) {
        return;
    }
    items.append(&mut page.items);
    page.items = items;
}

#[derive(Clone)]
struct PageNumberState {
    logical: u32,
    placement: Option<crate::page_number::PageNumberPlacement>,
    char_shape: Option<CharShapeId>,
    hidden: bool,
}

impl PageNumberState {
    fn new(start: u16) -> Self {
        Self {
            logical: u32::from(start.max(1)),
            placement: None,
            char_shape: None,
            hidden: false,
        }
    }

    /// Page-level controls in a paragraph apply to the page containing that
    /// paragraph. `pgnp` remains active until another placement replaces it;
    /// `pghd` is reset after the current page is finalized.
    ///
    /// Hangul inserts these controls wherever the caret was, so they routinely sit
    /// in a nested paragraph list — a text box or a shape — rather than in the body
    /// flow; genuine corpus documents place `pgnp`/`nwno` inside a `subList`. Such a
    /// list is anchored to this paragraph and therefore lands on this page, so it is
    /// scanned here to a bounded depth.
    ///
    /// Table cells are deliberately **not** scanned. A table can split across pages,
    /// so a control in a later row belongs to a later page; applying it here would
    /// restart `nwno` or clear `pghd` on the wrong one. Honoring it correctly means
    /// scanning cell controls as their fragment is laid out, which no observed
    /// document needs yet.
    fn apply_controls(&mut self, para: &Paragraph, warnings: &mut RenderIssueAccumulator) {
        self.apply_controls_depth(para, 0, warnings);
    }

    fn apply_controls_depth(
        &mut self,
        para: &Paragraph,
        depth: u8,
        warnings: &mut RenderIssueAccumulator,
    ) {
        /// Nesting beyond this is a malformed document, not a page-control carrier.
        const MAX_NESTING: u8 = 8;
        for (control_index, control) in para.controls.iter().enumerate() {
            let Control::Generic(control) = control else {
                continue;
            };
            if depth < MAX_NESTING {
                for list in &control.paragraph_lists {
                    for nested in &list.paragraphs {
                        self.apply_controls_depth(nested, depth + 1, warnings);
                    }
                }
            }
            match &control.ctrl_id {
                b"pgnp" => match crate::page_number::parse_pgnp(&control.data) {
                    Some(placement) => {
                        self.placement = Some(placement);
                        self.char_shape = control_char_shape(para, control_index);
                    }
                    None => warnings.push_once(RenderIssueCode::PageControlPayloadOmitted, b"pgnp"),
                },
                b"pghd" => {
                    if control.data.len() < 4 {
                        warnings.push_once(RenderIssueCode::PageControlPayloadOmitted, b"pghd");
                    } else {
                        self.hidden |= crate::page_number::pghd_hides_page_number(&control.data);
                    }
                }
                b"nwno" => match crate::page_number::parse_nwno_page(&control.data) {
                    Some(number) => self.logical = number,
                    None if control.data.len() < 6 => {
                        warnings.push_once(RenderIssueCode::PageControlPayloadOmitted, b"nwno");
                    }
                    None => {} // Non-PAGE automatic-number restarts belong to their respective number renderers.
                },
                _ => {}
            }
        }
    }

    fn visible_number(&self) -> Option<u32> {
        (!self.hidden).then_some(self.logical)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        doc: &Document,
        store: &mut FontStore,
        page: &mut PageList,
        layers: &mut PageLayers,
        furniture: &Furniture<'_>,
        warnings: &mut RenderIssueAccumulator,
        rec: &mut SegmentRecorder,
    ) {
        furniture.render(
            doc,
            store,
            page,
            std::mem::take(&mut layers.fills),
            self.visible_number(),
            self.logical,
            warnings,
            rec,
        );
        if self.visible_number().is_some() {
            render_positioned_page_number(doc, store, page, furniture, self, warnings);
        }
        self.logical = self.logical.saturating_add(1);
        self.hidden = false;
    }
}

/// Returns the character shape active at an extended control's WCHAR position.
/// HWPX groups controls inside a run, while HWP5 links the matching CTRL_HEADER
/// through `ctrl_index`; both representations therefore resolve through the
/// paragraph's character-shape run table.
fn control_char_shape(para: &Paragraph, control_index: usize) -> Option<CharShapeId> {
    let mut pos = 0u32;
    for ch in &para.chars {
        if matches!(
            ch,
            HwpChar::ExtCtrl {
                ctrl_index: Some(index),
                ..
            } if *index as usize == control_index
        ) {
            return para
                .char_shape_runs
                .iter()
                .rev()
                .find(|(start, _)| *start <= pos)
                .map(|(_, id)| *id)
                .or_else(|| para.char_shape_runs.first().map(|(_, id)| *id));
        }
        pos = pos.saturating_add(ch.wchar_width());
    }
    para.char_shape_runs.first().map(|(_, id)| *id)
}

fn page_control_is_rendered(control: &Control) -> bool {
    let Control::Generic(control) = control else {
        return false;
    };
    match &control.ctrl_id {
        b"pgnp" => crate::page_number::parse_pgnp(&control.data).is_some(),
        b"pghd" => control.data.len() >= 4,
        b"nwno" => crate::page_number::parse_nwno_page(&control.data).is_some(),
        b"atno" => crate::page_number::is_page_atno(&control.data),
        _ => false,
    }
}

fn page_number_alignment(position: u8, logical: u32) -> i8 {
    let outside = matches!(position, 7 | 8);
    let inside = matches!(position, 9 | 10);
    if matches!(position, 1 | 4)
        || outside && logical.is_multiple_of(2)
        || inside && !logical.is_multiple_of(2)
    {
        -1
    } else if matches!(position, 3 | 6)
        || outside && !logical.is_multiple_of(2)
        || inside && logical.is_multiple_of(2)
    {
        1
    } else {
        0
    }
}

fn render_positioned_page_number(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    furniture: &Furniture<'_>,
    number: &PageNumberState,
    warnings: &mut RenderIssueAccumulator,
) {
    let Some(placement) = number.placement else {
        return;
    };
    if placement.position == 0 {
        return;
    }
    if placement.position > 10 {
        warnings.push_once(
            RenderIssueCode::PageNumberPositionOmitted,
            [placement.position],
        );
        return;
    }
    let text = crate::page_number::format_placement(number.logical, placement, warnings);
    let run = number
        .char_shape
        .and_then(|id| crate::shape::shape_plain_with_char_shape(store, doc, &text, id))
        .or_else(|| crate::shape::shape_plain(store, doc, &text, 10.0, 0, false));
    let Some(run) = run else {
        warnings.push_once(RenderIssueCode::PageNumberShapingOmitted, b"positioned");
        return;
    };
    let top = matches!(placement.position, 1..=3 | 7 | 9);
    let x = if page_number_alignment(placement.position, number.logical) < 0 {
        furniture.body_left
    } else if page_number_alignment(placement.position, number.logical) > 0 {
        furniture.body_left + furniture.body_width - run.width_pt
    } else {
        furniture.body_left + (furniture.body_width - run.width_pt) * 0.5
    }
    .clamp(0.0, (page.width_pt - run.width_pt).max(0.0));
    // The number belongs to the header/footer band, not to the paper margin:
    // the header band starts at margin_top and the footer band ends at
    // page_height - margin_bottom, matching `Furniture::render`. Inside the band
    // it hugs the outer edge — measured against the oracle for the footer
    // (text bottom on the bottom-margin line, within 0.3pt); the header follows
    // the same rule mirrored, which no oracle covers yet. Ascent/descent are
    // approximated from the run size rather than the face metrics.
    let y = if top {
        let margin = furniture.page_def.margin_top.to_pt() as f32;
        (margin + run.size_pt * 0.8).min(page.height_pt)
    } else {
        let margin = furniture.page_def.margin_bottom.to_pt() as f32;
        (page.height_pt - margin - run.size_pt * 0.2).max(run.size_pt)
    };
    push_run(page, x, y, run, &doc.header.border_fills, warnings);
}

/// [`layout_document_bounded`] that also records where each source segment landed, for a
/// caller that must locate segments in the SAME layout it certifies (original-form
/// certification, #419). The budget is checked exactly as the bounded path does; the
/// segment map is itself bounded by `segment_map::MAX_SEGMENT_ROWS` and reports truncation.
pub fn layout_document_with_segments_bounded(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    budget: &LayoutBudget,
) -> Result<(DisplayList, SegmentMap), RenderError> {
    if let Err(error) = preflight_layout_budget(doc, budget) {
        warnings.push(RenderIssueCode::LayoutBudgetExceeded, error.to_string());
        return Err(error);
    }
    warnings.set_display_item_limit(budget.max_display_items);
    warnings.set_page_limit(budget.max_pages);
    let (list, map) = layout_document_with_segments(doc, store, warnings);
    if warnings.display_item_budget_exceeded()
        || warnings.page_budget_exceeded()
        || list.pages.len() > budget.max_pages
    {
        return Err(budget_error("pages"));
    }
    Ok((list, map))
}

pub fn layout_document_bounded(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    budget: &LayoutBudget,
) -> Result<DisplayList, RenderError> {
    if let Err(error) = preflight_layout_budget(doc, budget) {
        warnings.push(RenderIssueCode::LayoutBudgetExceeded, error.to_string());
        return Err(error);
    }
    warnings.set_display_item_limit(budget.max_display_items);
    warnings.set_page_limit(budget.max_pages);
    let list = layout_document(doc, store, warnings);
    if warnings.display_item_budget_exceeded() || warnings.page_budget_exceeded() {
        return Err(budget_error(if warnings.page_budget_exceeded() {
            "pages"
        } else {
            "display_items"
        }));
    }
    let item_count = list.pages.iter().try_fold(0usize, |count, page| {
        count
            .checked_add(page.items.len())
            .ok_or_else(|| budget_error("display_items"))
    })?;
    if list.pages.len() > budget.max_pages || item_count > budget.max_display_items {
        let error = budget_error(if list.pages.len() > budget.max_pages {
            "pages"
        } else {
            "display_items"
        });
        warnings.push(RenderIssueCode::LayoutBudgetExceeded, error.to_string());
        return Err(error);
    }
    Ok(list)
}

pub fn layout_document(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> DisplayList {
    layout_document_inner(
        doc,
        store,
        warnings,
        &mut SegmentRecorder::disabled(),
        BodyPass::Draw,
    )
}

/// Lays the document out **and** records where each source segment landed, as the
/// per-(page, segment) rows of [`crate::segment_map`].
///
/// Separate from [`layout_document`] because recording is not free and an ordinary render has
/// no use for it: an untrusted document drives the segment count (T-05-04-01). The returned
/// boxes are read off the `DisplayList` before any backend transform, so PNG, SVG and PDF all
/// describe the same geometry (D-07).
pub fn layout_document_with_segments(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> (DisplayList, SegmentMap) {
    let mut rec = SegmentRecorder::new();
    let list = layout_document_inner(doc, store, warnings, &mut rec, BodyPass::Draw);
    (list, rec.finish())
}

/// Resolved first-line placement, relative to the page body.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BodyAnchor {
    pub v_pos: i32,
    /// Only the first line's own page move, never an earlier table continuation.
    pub starts_page: bool,
}

/// Body anchors collected by the prepass, with an explicit completion result.
///
/// A slot is `None` when the pass stopped before that paragraph was visited, so an
/// untouched entry can no longer be read as a legitimate page-top anchor (`v_pos == 0`,
/// `starts_page == false`). `completed` carries the other half of the answer: a budget stop
/// that refused a page *after* the last anchor was recorded leaves every slot filled, and a
/// floating-table continuation is exactly that case (#426).
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyAnchors {
    slots: Vec<Vec<Option<BodyAnchor>>>,
    completed: bool,
}

impl BodyAnchors {
    pub(crate) fn completed(&self) -> bool {
        self.completed
    }

    pub(crate) fn slot(&self, section_index: usize, para_index: usize) -> Option<BodyAnchor> {
        self.slots
            .get(section_index)?
            .get(para_index)
            .copied()
            .flatten()
    }

    /// Every paragraph of this section was visited with no budget stop, so its anchors may
    /// drive the fragment flow.
    pub(crate) fn section_complete(&self, section_index: usize) -> bool {
        self.completed()
            && self
                .slots
                .get(section_index)
                .is_some_and(|slots| slots.iter().all(Option::is_some))
    }
}

/// Obtain body anchors from the same flow that plans floating-table fragments.
/// The caller supplies cell caches and clears body caches before this measurement.
///
/// The prepass gets its own accumulator, so it neither spends the caller's page/display-item
/// budget nor returns the document's warnings a second time - the real layout pass reports those
/// once. Only the diagnostics that can invalidate an anchor are propagated: a page budget that
/// refused a transition. The prepass sets no display-item limit itself, so that flag can only be
/// set by a caller that injects one later; it still counts as an incomplete pass because it is
/// the same refusal signal [`layout_document_bounded`] reads.
pub(crate) fn synthesized_body_anchors(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> BodyAnchors {
    synthesized_body_anchors_with_limit(doc, store, warnings, None)
}

/// [`synthesized_body_anchors`] with an explicit page budget, so a caller can prove how the
/// prepass behaves when it stops early. Production paths pass no limit.
pub(crate) fn synthesized_body_anchors_with_page_limit(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    page_limit: usize,
) -> BodyAnchors {
    synthesized_body_anchors_with_limit(doc, store, warnings, Some(page_limit))
}

fn synthesized_body_anchors_with_limit(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    page_limit: Option<usize>,
) -> BodyAnchors {
    let mut slots: Vec<Vec<Option<BodyAnchor>>> = doc
        .sections
        .iter()
        .map(|section| vec![None; section.paragraphs.len()])
        .collect();
    let mut prepass = RenderIssueAccumulator::new();
    if let Some(limit) = page_limit {
        prepass.set_page_limit(limit);
    }
    layout_document_inner(
        doc,
        store,
        &mut prepass,
        &mut SegmentRecorder::disabled(),
        BodyPass::Anchors(&mut slots),
    );
    // Every early return inside the layout is a refused page transition (a body overflow, an
    // explicit break, a paragraph's own line pagination, a table continuation or the section
    // close), so these two flags cover all of them. The unvisited check covers a stop that
    // returned before a later paragraph, and the flags cover a stop after the last one.
    let stopped = prepass.page_budget_exceeded() || prepass.display_item_budget_exceeded();
    if prepass.page_budget_exceeded() {
        warnings.push_once(RenderIssueCode::LayoutBudgetExceeded, b"pages");
    }
    if prepass.display_item_budget_exceeded() {
        warnings.push_once(RenderIssueCode::LayoutBudgetExceeded, b"display_items");
    }
    let visited = slots
        .iter()
        .all(|section| section.iter().all(Option::is_some));
    BodyAnchors {
        slots,
        completed: visited && !stopped,
    }
}

fn layout_document_inner(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    pass: BodyPass<'_>,
) -> DisplayList {
    // Memoized cell heights are keyed by addresses inside `doc`; never let one
    // document's entries answer for another's, and do not keep them past the
    // borrow (#321).
    store.measured_cells.clear();
    store.switch_off.clear();
    // #730 (ruling 2026-12-03): a switched body whose floating table fails the body-bottom fit
    // keeps the fallback. Only a document with such a table pays for the extra pass, which lays
    // out with scratch diagnostics until no further section turns its switch off (each pass
    // turns off at least one, so it ends within the section count).
    if doc.sections.iter().any(switch_admits_a_table) {
        loop {
            let before = store.switch_off.len();
            // The scratch pass is bounded like the caller. A pass that runs out stopped
            // before its fit checks finished, so its verdict is not trusted: the exhaustion
            // goes to the caller, whose bounded entry point then fails.
            let mut scratch = warnings.scratch();
            layout_document_pages(
                doc,
                store,
                &mut scratch,
                &mut SegmentRecorder::disabled(),
                BodyPass::Draw,
            );
            store.measured_cells.clear();
            if warnings.absorb_budget(&scratch) {
                store.switch_off.clear();
                return DisplayList { pages: Vec::new() };
            }
            if store.switch_off.len() == before {
                break;
            }
        }
    }
    let list = layout_document_pages(doc, store, warnings, rec, pass);
    store.measured_cells.clear();
    store.switch_off.clear();
    list
}

/// Whether a section's measured switch admits a floating table in its switched body, the one
/// case whose fit the layout must check in an extra pass (#730).
fn switch_admits_a_table(section: &Section) -> bool {
    measured_two_column_switch(section).is_some_and(|(index, _)| {
        section.paragraphs[index..]
            .iter()
            .any(|para| para.controls.iter().any(|c| matches!(c, Control::Table(_))))
    })
}

/// B22 (#787), extended by the #881 Hangul re-saves A-K and newsletter.
/// The gap is measured from the lowest line bottom, including table lines.
const COLUMN_SWITCH_GAP: i32 = 1136;

/// Origin in HWPUNIT for a measured transition. The previous line bottom
/// excludes line spacing. Without a measured rule use the region extent,
/// which includes the taller column even when the last column is shorter.
pub(crate) fn region_origin(last_line_bottom: Option<i32>, extent: i32) -> i32 {
    last_line_bottom.map_or(extent, |bottom| bottom.saturating_add(COLUMN_SWITCH_GAP))
}

/// The column definition a body paragraph carries, if any.
pub(crate) fn body_column_definition(para: &Paragraph) -> Option<&hwp_model::ColumnDef> {
    para.controls.iter().find_map(|control| match control {
        Control::Generic(control) => control.column_def.as_ref(),
        _ => None,
    })
}

/// The paragraphs of a section with several columns anywhere, each with the width of its column
/// in HWPUNIT. `None` for a section that is one column throughout.
fn column_paragraphs(
    section: &Section,
) -> Option<impl Iterator<Item = (usize, &Paragraph, i32)> + '_> {
    let paras = &section.paragraphs;
    if !paras
        .iter()
        .any(|p| body_column_definition(p).is_some_and(|d| d.count > 1))
    {
        return None;
    }
    let body = section
        .section_def()
        .and_then(|d| d.page.as_ref())
        .map_or(42520, |p| p.body_width());
    let mut width = body;
    Some(paras.iter().enumerate().map(move |(i, para)| {
        if let Some(def) = body_column_definition(para) {
            let count = i32::from(def.count.max(1));
            width = body.saturating_sub(def.gap.saturating_mul(count - 1)) / count;
        }
        (i, para, width)
    }))
}

/// First paragraph whose controls prevent column flow. Compose uses this
/// same check to avoid silently rendering a multi-column section at full
/// width. Fields retain their display text. V2 attaches visuals after v1
/// validation, so check their dimensions against the current column too:
/// the flag is set for a visual that is only too wide. `limit` gives the widest visual a paragraph
/// takes, from its index and the width of its column in HWPUNIT.
pub fn unsupported_column_paragraph(
    section: &Section,
    limit: impl Fn(usize, i32) -> i32,
) -> Option<(usize, bool)> {
    column_paragraphs(section)?
        .find_map(|(i, para, width)| Some((i, column_paragraph_refusal(i, para, limit(i, width))?)))
}

/// Why one paragraph of a section with several columns is not supported, as in
/// [`unsupported_column_paragraph`]: `true` for a visual that is only wider than `limit`.
pub fn column_paragraph_refusal(index: usize, para: &Paragraph, limit: i32) -> Option<bool> {
    if let Some((width, _)) = crate::lineseg::column_visual(para) {
        return (width > limit).then_some(true);
    }
    let supported = para.controls.iter().all(|control| match control {
        Control::SectionDef(_) => true,
        Control::Generic(g) => {
            g.column_def.is_some()
                || (index == 0 && g.ctrl_id == *b"cold" && g.data.is_empty())
                || matches!(
                    &g.ctrl_id,
                    b"head" | b"foot" | b"pgnp" | b"nwno" | b"%hlk" | b"%clk"
                )
        }
        Control::Table(_) => {
            mid_page_switch_object(control)
                && crate::lineseg::inline_table_line_height(para).is_some()
                && para.line_segs.len() <= 1
        }
        Control::Picture(_) => false,
    });
    (!supported).then_some(false)
}

/// The #881 Hangul saves cover text, inline tables and standalone inline
/// visuals with either a complete saved body or no body cache. A partly
/// missing cache is not a new layout. B20/B22/B23 retain their own tests.
pub(crate) fn flowing_columns(section: &Section, body_width: f32) -> bool {
    let Some(first) = section.paragraphs.first() else {
        return false;
    };
    // An exact fit may exceed the column by 4 HWPUNIT: Hangul rounds the column of a saved file
    // down to 4, and a spec rounds the paper, the margins and the gaps on their own (at most 3).
    let limit = |_, width: i32| width.saturating_add(4);
    if body_column_definition(first).is_none()
        || unsupported_column_paragraph(section, limit).is_some()
    {
        return false;
    }
    let mut multi = false;
    for (i, para) in section.paragraphs.iter().enumerate() {
        if para.line_segs.is_empty() != first.line_segs.is_empty() {
            return false;
        }
        if let Some(def) = body_column_definition(para) {
            if !(1..=4).contains(&def.count)
                || def.direction != 0
                || def.kind != 0
                || def.count > 1
                    && (!def.same_width
                        || def.gap < 0
                        || def.gap as f32 / 100. * f32::from(def.count - 1) >= body_width)
            {
                return false;
            }
            if i > 0 && para.header.break_type & 4 != 0 {
                return false;
            }
            multi |= def.count > 1;
        }
    }
    multi
}

/// The offset and width in points of each column of a section whose columns state their own widths
/// (#935). `None`, so that the section renders as if its columns were equal, unless every condition
/// holds:
///
/// - the first paragraph holds the only column definition, a left-to-right newspaper one;
/// - every paragraph has saved lines, and each line fits the widest column and is narrower than the
///   body. A line saved across the whole body was not laid out for these columns, even when the
///   stored widths make one of them as wide as the body: `ahwp convert` writes such lines;
/// - no paragraph uses a keep rule;
/// - there is no control besides the section and column definitions and the headers and footers of
///   the first paragraph. Notes, page controls, fields and objects are not measured here.
fn placed_unequal_columns(
    doc: &Document,
    section: &Section,
    body_width: i32,
) -> Option<Vec<(f32, f32)>> {
    let pt = |hu: i32| hu as f32 / 100.0;
    let def = body_column_definition(section.paragraphs.first()?)?;
    if def.kind != 0 || def.direction != 0 || section_has_keeps(doc, section) {
        return None;
    }
    let columns: Vec<(f32, f32)> = def
        .placed_columns(body_width)?
        .iter()
        .map(|&(x, width)| (pt(x), pt(width)))
        .collect();
    let widest = columns.iter().fold(0.0_f32, |widest, c| widest.max(c.1));
    let mut definitions = 0;
    let simple = section.paragraphs.iter().enumerate().all(|(index, para)| {
        let geom = para_geometry(doc, para);
        !para.line_segs.is_empty()
            && para.line_segs.iter().all(|seg| {
                let edge = pt(seg.col_start) + pt(seg.seg_width) + geom.right;
                edge <= widest + 0.05 && edge < pt(body_width) - 0.05
            })
            && para.controls.iter().all(|control| match control {
                Control::SectionDef(_) => true,
                Control::Generic(g) if g.column_def.is_some() => {
                    definitions += 1;
                    definitions == 1
                }
                Control::Generic(g) => {
                    index == 0
                        && (matches!(&g.ctrl_id, b"head" | b"foot")
                            || g.ctrl_id == *b"cold" && g.data.is_empty())
                }
                _ => false,
            })
    });
    simple.then_some(columns)
}

/// The one measured switch (#710, #713): one column at the section start, then one equal-width,
/// left-to-right two-column definition at an explicit page break, or in mid-page where
/// `mid_page_switch_is_measured` admits it (#787), with no column break after it.
/// The switched body may hold pictures and, since #726 and #730, text boxes, shapes, equations
/// and floating tables that take the B20/B23 placement (`gso::b20_switch_object`, in a paragraph
/// that design row F2 does not drop, and whose text holds no unsized inline equation, which a
/// switched section does not measure). Since #789 a mid-page switched body may also hold the
/// `mid_page_switch_object` set, and `mid_page_switch_is_measured` narrows its pictures; every
/// other control keeps the fallback.
fn measured_two_column_switch(section: &Section) -> Option<(usize, f32)> {
    let mut definitions = section
        .paragraphs
        .iter()
        .enumerate()
        .filter_map(|(index, para)| body_column_definition(para).map(|def| (index, para, def)));
    let (0, _, first) = definitions.next()? else {
        return None;
    };
    let (index, para, second) = definitions.next()?;
    let mid_page = para.header.break_type & 0x04 == 0;
    if first.count != 1
        || second.count != 2
        || second.kind != 0
        || second.direction != 0
        || !second.same_width
        || second.gap < 0
        // A divider is its own COLDEF / colPr attribute and changes neither the gap nor the column
        // widths, so it leaves the B22 flow alone (#777). #780 paints it in a text-only switched
        // body, with the extent measured in Hancom (see `extend_switch_extent`).
        // #787 measured the switch in mid-page as well, and #789 the objects in its body; any
        // mid-page case their probes did not cover keeps the fallback
        // (`mid_page_switch_is_measured`).
        || (mid_page && !mid_page_switch_is_measured(section, index))
        || definitions.next().is_some()
        || section.paragraphs[index..].iter().any(|para| {
            para.header.break_type & 0x08 != 0 || {
                // #726 round 6 R6-1 and #730 probe L1: a floating text box, shape, equation or
                // table that takes the B20/B23 placement leaves the two-column flow as it is, in
                // either column. Design row F2 is a paragraph-wide decision, made once.
                let mut f2 = None;
                para.controls.iter().any(|control| {
                    !matches!(control, Control::Picture(_))
                        && !matches!(control, Control::Generic(g) if g.column_def.is_some())
                        // #789: treat-as-char tables and equations and footnotes are
                        // measured in a mid-page switched body only.
                        && !(mid_page && mid_page_switch_object(control))
                        && !(crate::gso::b20_switch_object(control)
                            // Inline equations are not measured in a switched section, so a box
                            // whose text holds an unsized one keeps the fallback, where they are.
                            && !holds_unsized_inline_equation(control)
                            && !*f2.get_or_insert_with(|| {
                                crate::gso::mixed_after_b20(
                                    para,
                                    crate::gso::Scope {
                                        switched_body: true,
                                        ..Default::default()
                                    },
                                    |_| false,
                                )
                            }))
                })
            }
        })
    {
        return None;
    }
    Some((index, second.gap as f32 / 100.0))
}

/// Whether a mid-page switch at paragraph `index` is the measured one (#787, B22): a switched
/// body of the controls #789 measured there (`switched_body_is_measured_mid_page`), a one-column
/// part above it that draws no object (an object ending below its host line would move the
/// region, unmeasured), and a paragraph before the switch with saved lines and no unsized inline
/// equation, so the region opens 1136 HU below a saved line.
fn mid_page_switch_is_measured(section: &Section, index: usize) -> bool {
    let draws_object = |control: &Control| match control {
        Control::Table(_) | Control::Picture(_) => true,
        Control::Generic(g) => {
            g.ctrl_id == *b"gso "
                || g.ctrl_id == *b"eqed"
                || g.equation.is_some()
                || g.chart.is_some()
                || g.container_box.is_some()
                || !g.gso_shapes.is_empty()
        }
        Control::SectionDef(_) => false,
    };
    let has_footnote = |paras: &[Paragraph]| {
        footnote::collect_notes(paras)
            .iter()
            .any(|note| note.kind == footnote::NoteKind::Foot)
    };
    switched_body_is_measured_mid_page(&section.paragraphs[index..])
        // A switched page sets its notes at the column width (#789), which a note anchored in
        // the one-column part above does not take; such a pair is unmeasured.
        && !(has_footnote(&section.paragraphs[..index]) && has_footnote(&section.paragraphs[index..]))
        && section.paragraphs[..index]
            .iter()
            .all(|para| !para.controls.iter().any(draws_object))
        && index
            .checked_sub(1)
            .and_then(|prev| section.paragraphs.get(prev))
            .is_some_and(|prev| {
                !prev.line_segs.is_empty() && !crate::shape::has_unsized_inline_equation(prev)
            })
}

/// Whether a control is one that only a mid-page switched body admits (#789, B22): a
/// treat-as-char table or equation, which rides its saved line (probes T1, E1 and D1: the line
/// grows by the object, the flow continues in column order, and an object that does not fit the
/// column bottom moves with its line to the next column top), or a footnote, whose note Hancom
/// sets under its anchor's column (`switched_footnotes_stay_left`).
fn mid_page_switch_object(control: &Control) -> bool {
    match control {
        Control::Table(t) => {
            // Cell text is laid out without equation measurement in a switched section, as in
            // a B20 object's text (`holds_unsized_inline_equation`).
            crate::gso::table_treat_as_char(t)
                && t.cells
                    .iter()
                    .all(|cell| footnote::collect_notes(&cell.paragraphs).is_empty())
                && !holds_unsized_inline_equation(control)
        }
        Control::Generic(g) if g.ctrl_id == *b"fn  " => true,
        // An HWP5 equation keeps its object-common header; an HWPX one, its placement.
        Control::Generic(g) => {
            g.ctrl_id == *b"eqed"
                && g.equation.as_ref().is_some_and(|eq| {
                    crate::gso::parse_gso_box(&g.data).map_or_else(
                        || eq.placement.as_ref().is_some_and(|p| p.treat_as_char),
                        |b| b.treat_as_char(),
                    )
                })
        }
        _ => false,
    }
}

/// Whether every control in a mid-page switched body is one the #789 probes measured there: the
/// column definition, treat-as-char pictures (P1), floating objects and pictures that take the
/// B20/B23 placement (T3, P3: no flow room), and the `mid_page_switch_object` set. A
/// top-and-bottom float (T2, D2, E2, P2, W1) moves the text below it, which the switched layout
/// does not model, so it keeps the fallback. Inline equations must be sized, as in every
/// switched section.
fn switched_body_is_measured_mid_page(body: &[Paragraph]) -> bool {
    let mut previous_v_pos: Option<i32> = None;
    body.iter().all(|para| {
        // A boundary at the first line too: notes and objects are queued before the body opens
        // the new page or column there.
        let first_is_boundary = para.line_segs.first().is_some_and(|seg| {
            seg.flags & 0x3 != 0 || previous_v_pos.is_some_and(|v_pos| seg.v_pos <= v_pos)
        });
        if let Some(last) = para.line_segs.last() {
            previous_v_pos = Some(last.v_pos);
        }
        // The probes measured inline objects and footnotes on Hancom's saved lines only; a
        // cacheless paragraph holding one (a `paper build` preview) keeps the fallback.
        let cached = !para.line_segs.is_empty();
        // A paragraph whose saved lines stay in one column: no page/column start flag and no
        // v_pos reset at or after its first line (the template's three-line footnote paragraph).
        let stays = cached
            && para
                .line_segs
                .windows(2)
                .all(|pair| pair[1].flags & 0x3 == 0 && pair[1].v_pos > pair[0].v_pos);
        // An inline object may open a column or page with its line (probe D1); a footnote or
        // B20/B23 object may not, since it is queued before the body opens the new one.
        let one_column = stays && !first_is_boundary;
        // Design row F2: a paragraph mixing a B20/B23 object with another laid-out object
        // keeps main's placement for all of them, which the switch does not measure.
        let inline = |c: &Control| {
            matches!(c, Control::Picture(pic) if pic.treat_as_char)
                || (mid_page_switch_object(c)
                    && !matches!(c, Control::Generic(g) if g.ctrl_id == *b"fn  "))
        };
        let b20 =
            |c: &Control| crate::gso::b20_switch_picture(c) || crate::gso::b20_switch_object(c);
        // The body lays out a paragraph's objects from its first line's top, so an inline
        // object anchored on a later saved line is unmeasured there and keeps the fallback.
        let first_line_end = para.line_segs.get(1).map_or(u32::MAX, |seg| seg.text_start);
        let mut at = 0u32;
        let anchored_late = para.chars.iter().any(|ch| {
            let late = at >= first_line_end
                && matches!(ch, HwpChar::ExtCtrl { ctrl_index: Some(i), .. }
                    if para.controls.get(*i as usize).is_some_and(inline));
            at += ch.wchar_width();
            late
        });
        // The probes held one inline object per paragraph; several on one line are unmeasured.
        !anchored_late
            && para.controls.iter().filter(|c| inline(c)).count() <= 1
            && !(para.controls.iter().any(b20) && para.controls.iter().any(inline))
            && !crate::shape::has_unsized_inline_equation(para)
            && para.controls.iter().all(|c| match c {
                Control::Generic(g) if g.column_def.is_some() => true,
                Control::Picture(pic) if pic.treat_as_char => stays,
                // Owner ruling 2026-12-09 (#789, narrow): footnotes and B20 objects only in a
                // paragraph with a saved line cache that crosses no page or column boundary.
                Control::Picture(_) => one_column && crate::gso::b20_switch_picture(c),
                Control::Generic(g) if g.ctrl_id == *b"fn  " => one_column,
                _ if mid_page_switch_object(c) => stays,
                // A B20 object's own footnotes are not placed by `switched_footnotes_stay_left`.
                _ => one_column && crate::gso::b20_switch_object(c) && !control_holds_notes(c),
            })
    }) && switched_footnotes_stay_left(body)
}

/// Whether a control's own text (table cells, text-box paragraphs) holds a footnote or endnote.
fn control_holds_notes(control: &Control) -> bool {
    match control {
        Control::Table(t) => t
            .cells
            .iter()
            .any(|cell| !footnote::collect_notes(&cell.paragraphs).is_empty()),
        Control::Generic(g) => g
            .paragraph_lists
            .iter()
            .any(|list| !footnote::collect_notes(&list.paragraphs).is_empty()),
        _ => false,
    }
}

/// Whether every footnote in a switched body is anchored on a saved line of a left column. The
/// journal template probes (v0, v3) put a footnote's note under its anchor's column; the body
/// renderer sets notes from the body left, which matches a left-column anchor only. Columns
/// follow the saved lines: a v_pos at or above the line before opens the next column (B22).
fn switched_footnotes_stay_left(body: &[Paragraph]) -> bool {
    let notes = footnote::collect_notes(body);
    // The columns are known from saved lines only, so a body with a footnote and a cacheless
    // paragraph (whose flow may open a column) keeps the fallback (#789, narrow).
    if notes
        .iter()
        .any(|note| note.kind == footnote::NoteKind::Foot)
        && body.iter().any(|para| para.line_segs.is_empty())
    {
        return false;
    }
    let mut column = 0usize;
    let mut previous: Option<i32> = None;
    body.iter().all(|para| {
        let anchors: Vec<u32> = footnote::para_notes(&notes, para)
            .into_iter()
            .filter(|(_, note)| note.kind == footnote::NoteKind::Foot)
            .map(|(offset, _)| offset)
            .collect();
        let mut line_columns = Vec::with_capacity(para.line_segs.len());
        for seg in &para.line_segs {
            // As the body layout decides it: the saved page/column start flags (bits 0/1)
            // first, else a v_pos at or above the line before.
            if seg.flags & 0x1 != 0 {
                column = (column / 2 + 1) * 2;
            } else if seg.flags & 0x2 != 0 || previous.is_some_and(|v_pos| seg.v_pos <= v_pos) {
                column += 1;
            }
            previous = Some(seg.v_pos);
            line_columns.push((seg.text_start, column));
        }
        anchors.iter().all(|&offset| {
            line_columns
                .iter()
                .rev()
                .find(|&&(start, _)| start <= offset)
                .is_some_and(|&(_, column)| column % 2 == 0)
        })
    })
}

/// Whether a switched body holds no control but its column definition: the one body measured
/// for a mid-page switch (#787) and for the switched divider (#780).
fn switched_body_is_text_only(body: &[Paragraph]) -> bool {
    body.iter().all(|para| {
        para.controls
            .iter()
            .all(|c| matches!(c, Control::Generic(g) if g.column_def.is_some()))
    })
}

/// Whether a control's own text, at any depth (text-box paragraphs, table cells), holds an
/// unsized inline equation. A switched section lays it out without equation measurement
/// (`measure_equations`), which gives such an equation no inline width (#726 review).
fn holds_unsized_inline_equation(control: &Control) -> bool {
    let paragraphs: Box<dyn Iterator<Item = &Paragraph>> = match control {
        Control::Generic(g) => Box::new(g.paragraph_lists.iter().flat_map(|l| l.paragraphs.iter())),
        Control::Table(t) => Box::new(t.cells.iter().flat_map(|c| c.paragraphs.iter())),
        _ => return false,
    };
    paragraphs.into_iter().any(|para| {
        crate::shape::has_unsized_inline_equation(para)
            || para.controls.iter().any(holds_unsized_inline_equation)
    })
}

fn section_allows_equations(section: &Section, col_count: usize) -> bool {
    col_count == 1
        && section
            .paragraphs
            .iter()
            .all(|para| para.header.break_type & 0x08 == 0)
}

// Both passes count visible list entries in source order, including those
// preceding the first keep group. An empty uncached paragraph consumes none.
fn body_marker(
    state: &mut crate::list::ListState,
    doc: &Document,
    para: &Paragraph,
) -> Option<String> {
    if para.line_segs.is_empty() && para.chars.is_empty() {
        None
    } else {
        state.marker_for_render(doc, para)
    }
}

/// Whether an uncached paragraph is laid out as an empty line.
///
/// A paragraph that holds only pictures in front of or behind the text is as tall as an empty one
/// (#880). Three kinds keep the text wrap. A listed one draws its marker there: it takes its number
/// as the same paragraph with a saved line cache does, while an empty uncached one takes none. One
/// whose line does not `fit` the rest of the page moves to the next one, which only the wrap does.
/// One with a picture that no anchor places starts it at the line: `fits` is false where the body
/// has no measured anchor, and `scope` names the pictures the anchor places.
fn lays_out_empty(
    para: &Paragraph,
    marker: Option<&str>,
    fits: bool,
    scope: crate::gso::Scope,
) -> bool {
    para.chars.is_empty()
        || (fits && marker.is_none() && crate::gso::only_floating_pictures(para, scope))
}

fn keep_flags(doc: &Document, para: &Paragraph) -> (bool, bool) {
    doc.header
        .para_shapes
        .get(usize::from(para.para_shape.0))
        .map_or((false, false), |shape| {
            (shape.keep_with_next(), shape.keep_lines())
        })
}

pub(crate) fn section_has_keeps(doc: &Document, section: &Section) -> bool {
    section
        .paragraphs
        .iter()
        .any(|p| keep_flags(doc, p) != (false, false))
}

/// Avoid loading fonts or making a second layout pass for ordinary documents.
pub fn has_body_keeps(doc: &Document) -> bool {
    doc.sections.iter().any(|s| section_has_keeps(doc, s))
}

/// Extra height of a B11 body line when the inline grid outgrows its block. Both ends use the same
/// origin.
fn inline_grid_growth(table: &Table, block_end: f32, grid_end: f32) -> f32 {
    inline_grid_spacing(table).map_or(0.0, |spacing| (grid_end + spacing - block_end).max(0.0))
}

/// The cell spacing in the line of a B11 table that outgrows its block. The grid is painted without
/// it, and cache synthesis counts it around every row (#987). `None` where the line does not grow:
/// the table-spans probe establishes the growth for uncaptioned tables with font-based line spacing
/// and no vertical outer margins.
fn inline_grid_spacing(table: &Table) -> Option<f32> {
    (table.caption.is_none()
        && table.placement.as_ref().is_some_and(|p| {
            p.treat_as_char && !p.affect_line_spacing && p.out_margins[2..] == [0, 0]
        }))
    .then(|| f32::from(table.cell_spacing) * (f32::from(table.rows) + 1.0) / 100.0)
}

/// The body frame at the start of a kept group. The column may be narrower
/// than the body used by table grids and their captions.
#[derive(Clone, Copy)]
struct BodyBand {
    paper: (f32, f32),
    body: (f32, f32, f32, f32),
    column: (f32, f32),
    switched: bool,
    band: usize,
}

impl BodyBand {
    fn anchor(self, geom: ParaGeom, top: f32) -> crate::gso::AnchorCtx {
        let (left, width) = self.column;
        crate::gso::AnchorCtx {
            frames: crate::gso::FloatFrames {
                paper: self.paper,
                body: self.body,
                column: self.column,
                para: (
                    left + geom.left,
                    top - geom.spacing_top,
                    (width - geom.left - geom.right).max(0.0),
                ),
            },
            nested: false,
            column_relations_only: self.switched && self.band.is_multiple_of(2),
            switched_body: self.switched,
            text_float: None,
        }
    }
}

fn admits_body_anchor(para: &Paragraph, switched: bool, col_count: usize) -> bool {
    switched
        || (col_count == 1
            && para.header.break_type & 0x08 == 0
            && para.controls.iter().all(|c| match c {
                Control::Generic(g) => g.column_def.as_ref().is_none_or(|d| d.count <= 1),
                _ => true,
            }))
}

/// A group includes a trailing paragraph's first line or its first legal
/// table fragment. Hard breaks and saved lines terminate the chain.
fn binds_next(doc: &Document, paras: &[Paragraph], index: usize) -> bool {
    let current = &paras[index];
    keep_flags(doc, current).0
        && current.line_segs.is_empty()
        && paras.get(index + 1).is_some_and(|next| {
            next.header.break_type & 0x0c == 0
                && next.line_segs.is_empty()
                && !doc
                    .header
                    .para_shapes
                    .get(next.para_shape.0 as usize)
                    .is_some_and(|s| s.page_break_before())
        })
}

/// A separate list cursor visits each source paragraph once. Measure a
/// group only when the body reaches it, with the current page's controls.
#[derive(Default)]
struct KeepLookahead {
    next: usize,
    list: crate::list::ListState,
    /// The paragraph after the group measured last.
    group_end: usize,
    /// Where that group ends, added up in the order of the body pass: both must round alike.
    bottom: f32,
}

impl KeepLookahead {
    #[allow(clippy::too_many_arguments)]
    fn measure(
        &mut self,
        doc: &Document,
        store: &mut FontStore,
        paras: &[Paragraph],
        start: usize,
        mut band: BodyBand,
        top: f32,
        mut col_count: usize,
        column_switch: Option<(usize, f32)>,
        mut anchors_allowed: bool,
        section_measures_equations: bool,
        tight_text: TightText,
        keep_clear: bool,
        notes: &[Note],
        page_numbers: &PageNumberState,
        warnings: &mut RenderIssueAccumulator,
    ) -> (f32, f32) {
        if start < self.next {
            return (0.0, 0.0);
        }
        let mut scratch = warnings.scratch();
        // ponytail: use the current page number and anchor frame, including
        // restarts and hiding. A change in digit count or float clearance
        // after a move would need another measurement at the destination.
        let mut numbers = page_numbers.clone();
        let place = tight_text.place;
        // The text above, the cursor and the lowest line: here, and on a page of its own.
        let mut tracks = [tight_text, TightText::default().at(place)].map(|text| (text, top, top));
        for (index, para) in paras.iter().enumerate().skip(start) {
            self.next = index + 1;
            let marker = body_marker(&mut self.list, doc, para);
            let continues = binds_next(doc, paras, index);
            let whole = continues || keep_flags(doc, para).1;
            if !para.line_segs.is_empty() || (index == start && !whole) {
                break;
            }
            if let Some((_, gap)) = column_switch.filter(|&(at, _)| at == index) {
                band.switched = true;
                band.column = (band.body.0, (band.body.2 - gap) / 2.0);
                band.band = 0;
                col_count = 2;
                for (text, ..) in &mut tracks {
                    *text = text.above_columns().at(place);
                }
            }
            anchors_allowed &= admits_body_anchor(para, band.switched, col_count);
            numbers.apply_controls(para, &mut scratch);
            let seen = without_hidden_number(para, &numbers);
            // The body pass has already put `top` clear of the text above the group.
            let leads = tab_leads(
                doc,
                store,
                &PageList {
                    width_pt: band.paper.0,
                    height_pt: band.paper.1,
                    items: Vec::new(),
                },
                para,
                band.column,
                marker.as_deref(),
                notes,
                &numbers,
                &mut scratch,
            );
            if index != start {
                for (text, top, _) in &mut tracks {
                    *top = text.next_top(doc, &seen, &leads, place, *top, keep_clear);
                }
            }
            let here = tracks[0].1;
            let (kept_end, next, tight_size) = kept_bottom(
                doc,
                store,
                para,
                band,
                tracks[0].1,
                whole,
                continues,
                marker.as_deref(),
                &numbers,
                notes,
                col_count == 1,
                section_measures_equations && !band.switched,
                anchors_allowed,
                keep_clear,
                &mut scratch,
            );
            self.group_end = index + 1;
            let size = largest_text_size(doc, &seen, &leads).map(|size| TextSize {
                drawn: tight_size,
                ..size
            });
            let shown = size.is_some() || needs_text_band(doc, &seen, keep_clear);
            let space_after = para_geometry(doc, para).spacing_bottom;
            let loose = is_loosely_spaced(doc, para);
            for (text, cursor, lowest) in &mut tracks {
                // The distance is exactly zero in the track of this page.
                let off = *cursor - here;
                let bottom = kept_end + off;
                *lowest = lowest.max(bottom);
                let band_end = if shown && (tight_size > 0.0 || next < kept_end) {
                    bottom
                } else {
                    0.0
                };
                text.add(place, band_end, space_after, size, loose);
                *cursor = next + off;
            }
            if !continues {
                break;
            }
        }
        warnings.absorb_budget(&scratch);
        self.bottom = tracks[0].2;
        (self.bottom - top, tracks[1].2 - top)
    }
}

/// Where a kept paragraph that starts at `start` ends, with the space after it when it `continues`,
/// and where the paragraph after it starts, which the line spacing decides
/// ([`next_paragraph_top`]). Use the same text lines and object cursor as the body pass. The
/// scratch page owns no output segments, live page breaks or tab write-back.
#[allow(clippy::too_many_arguments)]
fn kept_bottom(
    doc: &Document,
    store: &mut FontStore,
    para: &Paragraph,
    band: BodyBand,
    start: f32,
    whole: bool,
    continues: bool,
    marker: Option<&str>,
    numbers: &PageNumberState,
    notes: &[Note],
    single_column: bool,
    measure_equations: bool,
    anchors_allowed: bool,
    keep_clear: bool,
    warnings: &mut RenderIssueAccumulator,
) -> (f32, f32, f32) {
    let mut page = PageList {
        width_pt: band.paper.0,
        height_pt: band.paper.1,
        items: Vec::new(),
    };
    let geom = para_geometry(doc, para);
    let top = start + geom.spacing_top;
    let (_, _, width, height) = band.body;
    let inline_table = single_column
        .then(|| {
            inline_table_in_text(
                doc,
                store,
                &page,
                para,
                &para.line_segs,
                width,
                height,
                notes,
            )
        })
        .flatten();
    let after = if continues { geom.spacing_bottom } else { 0.0 };
    // A group that does not fit moves to a page where this line does.
    let empty = lays_out_empty(
        para,
        marker,
        anchors_allowed,
        band.anchor(geom, top).scope(),
    );
    let mut past_band = 0.0;
    let mut tight_size = 0.0;
    let text_end = if empty {
        top + crate::lineseg::paragraph_metrics(doc, para).advance as f32 / 100.0
    } else {
        let wrap = wrap_body(
            store,
            doc,
            &page,
            para,
            (band.column.0, top),
            band.column.1,
            marker,
            notes,
            numbers,
            measure_equations,
            inline_table.as_ref().map(InlineTable::shape),
            &crate::tab::tab_stops(doc, para),
            // ponytail: a keep group is measured without a picture above it, so it can be placed
            // at a page bottom that the picture's room no longer leaves it.
            None,
            warnings,
        );
        if whole {
            let bottom = wrap.last_y + wrap.max_size * 0.4 + wrap.extra;
            past_band = if keep_clear {
                let step = step_after(doc, para, wrap.line_advance, wrap.max_size);
                line_spacing_past_band(&wrap.lines, step, wrap.max_size)
            } else {
                saved_end(doc, store, para, &[], top, band.column.1, warnings) - bottom
            };
            past_band = past_band_or_none(past_band, keep_clear);
            if past_band < 0.0 {
                tight_size = wrap.max_size;
            }
            bottom + after
        } else {
            wrap.lines
                .first()
                .map_or(wrap.last_y + wrap.max_size * 0.4, |line| {
                    line.baseline + line.descent(wrap.max_size)
                })
        }
    };
    let mut growth = 0.0;
    let anchor = anchors_allowed.then(|| band.anchor(geom, top));
    let (mut bottom, _, _, _) = layout_para_objects(
        doc,
        store,
        &mut page,
        para,
        band.column.0,
        if para.chars.is_empty() { text_end } else { top },
        text_end,
        width,
        (0.0, 0.0),
        Some((&mut growth, None)),
        anchor.as_ref(),
        None,
        warnings,
        &mut SegmentRecorder::disabled(),
        measure_equations,
        notes,
        inline_table.as_ref().map(|table| table.index),
        if !band.switched && anchors_allowed {
            BandCarrier::Body
        } else {
            BandCarrier::Off
        },
        Some(height),
    );
    if let Some(advance) = crate::lineseg::inline_table_line_advance(doc, para) {
        // The space below the line counts only where the group goes on.
        let line = if continues {
            past_band = top + advance as f32 / 100.0 + growth + after - text_end;
            advance
        } else {
            crate::lineseg::inline_table_line_height(para).unwrap_or(advance)
        };
        bottom = bottom.max(top + line as f32 / 100.0 + growth + after);
    }
    let past_band = past_band_or_none(past_band, keep_clear);
    let seen = without_hidden_number(para, numbers);
    let next = next_paragraph_top(doc, &seen, text_end, bottom, past_band, keep_clear);
    (bottom, next, tight_size)
}

/// Use the live section flow for preflight, so earlier page transitions,
/// numbering controls and column switches apply before each keep check.
pub fn oversized_keep_group(doc: &Document, store: &mut FontStore) -> Option<(usize, usize)> {
    if !has_body_keeps(doc) {
        return None;
    }
    let mut overflow = None;
    layout_document_inner(
        doc,
        store,
        &mut RenderIssueAccumulator::new(),
        &mut SegmentRecorder::disabled(),
        BodyPass::CheckKeeps(&mut overflow),
    );
    overflow
}

enum BodyPass<'a> {
    Draw,
    Anchors(&'a mut [Vec<Option<BodyAnchor>>]),
    CheckKeeps(&'a mut Option<(usize, usize)>),
}

fn layout_document_pages(
    doc: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    pass: BodyPass<'_>,
) -> DisplayList {
    let (mut anchors, mut check) = match pass {
        BodyPass::Draw => (None, None),
        BodyPass::Anchors(slots) => (Some(slots), None),
        BodyPass::CheckKeeps(result) => (None, Some(result)),
    };
    let mut pages = Vec::new();
    let mut page_numbers = PageNumberState::new(doc.header.properties.start_numbers[0]);

    let body_keeps = has_body_keeps(doc);
    for (section_index, section) in doc.sections.iter().enumerate() {
        // Index of this section's first page; insert borders into all its pages when the section ends.
        let section_first_page = pages.len();
        let page_def = section
            .section_def()
            .and_then(|d| d.page)
            .unwrap_or_else(|| {
                warnings.push(RenderIssueCode::PageDefinitionFallback, b"a4");
                default_page()
            });
        // Landscape (PAGE_DEF attr bit0): rotate the paper 90 degrees by swapping width and height.
        // Previously, ignoring orientation rendered landscape files as portrait and clipped right columns.
        let (paper_w_hu, paper_h_hu) = page_def.paper();
        let (w, h) = (paper_w_hu as f32 / 100.0, paper_h_hu as f32 / 100.0);
        // The body box comes from the same margin sums the line cache paginates on
        // (`lineseg::body_box`), so a synthesized line the cache keeps inside its box is inside
        // the drawn body too (#423).
        let body_box = crate::lineseg::body_box(&page_def, paper_h_hu);
        let body_left = page_def.body_left() as f32 / 100.0;
        let body_top = body_box.top_hu as f32 / 100.0;
        let body_width = page_def.body_width() as f32 / 100.0;
        // Bottom of the body area, used as the overflow boundary.
        let body_bottom = h - body_box.bottom_hu as f32 / 100.0;

        // Resolve PAGE_BORDER_FILL BOTH once, then prepend it to every section page.
        let page_border = section_page_border_fill(section).and_then(|pbf| {
            build_page_border_rect(
                &pbf,
                &doc.header.border_fills,
                w,
                h,
                body_left,
                body_top,
                body_left + body_width,
                body_bottom,
            )
        });

        let mut page = PageList {
            width_pt: w,
            height_pt: h,
            items: Vec::new(),
        };
        let mut prev_v_pos = -1i32;
        // The bottom (top + saved line height) of the last saved line placed on the current page,
        // which places a mid-page switch's region (#787). `None` after a cacheless paragraph.
        let mut last_line_bottom: Option<f32> = None;
        let mut equation_flow = CachedEquationFlow::default();
        // Flow cursor: bottom y of content actually placed on this page, in page coordinates.
        let mut content_bottom = body_top;
        // The picture the text below keeps clear of (#989), while it is on the current page.
        let mut text_float: Option<WrapBox> = None;
        // The page on which a picture pushed the flow down, so that saved lines can leave it.
        let mut below_picture: Option<usize> = None;
        let mut skipped_controls = 0usize;
        let mut paras_on_page = 0usize;

        // The first cold control defines the initial geometry. Equal newspaper
        // regions may replace it at subsequent explicit boundaries (#881).
        // Hangul line_seg uses column-relative col_start=0 and seg_width=column width; derive x from the band.
        // Boundary detection prefers flags bit0/bit1. Without either flag,
        // each v_pos reset advances a band and every colCount-th band starts a page.
        let col_def = section.paragraphs.iter().find_map(body_column_definition);
        let mut col_count = col_def.map_or(1, |c| (c.count as usize).max(1));
        let section_measures_equations = section_allows_equations(section, col_count);
        // Rules B20 and B23 (#633): floating objects take the measured placement only while the
        // section is still one column (design row P19), or after #713's measured one-to-two
        // switch (`switched_columns`, phase B row Q8), where paragraphs in either column get an
        // anchor (`b20_anchor_at`, #730). The gate starts from the column count in force at the section
        // start and is re-read at every paragraph from the active layout state (#710), so from
        // the first other multi-column definition or column break on, paragraphs keep main.
        let mut b20_single_column = col_count == 1;
        let mut col_gap = col_def.map_or(0.0, |c| c.gap as f32 / 100.0);
        let mut col_width = if col_count > 1 {
            (body_width - col_gap * (col_count - 1) as f32) / col_count as f32
        } else {
            body_width
        };
        // Such a section is neither `flowing` nor a measured switch, so only its saved lines are
        // placed in columns.
        let unequal_columns = placed_unequal_columns(doc, section, page_def.body_width());
        let mut col_band = 0usize;
        // A previously measured switch, including a B23 fallback on a
        // later pass, keeps its exact saved-line geometry (#787, #789).
        let measured_switch = measured_two_column_switch(section);
        let flowing = measured_switch.is_none() && flowing_columns(section, body_width);
        // Layout works in page points, native caches in body HWPUNIT.
        // Share the offset calculation and convert only at this boundary.
        let origin = |bottom: Option<f32>, extent: f32| {
            let hu = |y: f32| ((y - body_top) * 100.).round() as i32;
            body_top + region_origin(bottom.map(hu), hu(extent)) as f32 / 100.
        };
        let column_switch = measured_switch
            .filter(|&(_, gap)| gap < body_width && !store.switch_off.contains(&section_index));
        store.switch_table_unfit = false;
        let mut switched_columns = flowing && col_count > 1;
        // Resolve segment bounds before prepending any divider items. Each
        // completed region retains its own geometry even on a shared page.
        let mut active_def = col_def;
        let mut dividers = Vec::new();
        // #780: per page of the switched body, the bottom of its lowest laid-out line in either
        // column, the measured extent of the switched divider.
        let mut switch_extent: Vec<SwitchExtent> = Vec::new();
        // #789: the pages whose bottom holds a footnote area. The switched divider on such a page
        // runs to the body bottom (journal template probes v0, v2 and v3 against v1).
        let mut note_pages: Vec<usize> = Vec::new();
        // #789: a mid-page switched body's footnotes sit under their (left) column, at its
        // width. A page-break switch keeps its notes at the body width (prior behavior).
        let switch_has_notes = column_switch.is_some_and(|(index, _)| {
            section.paragraphs[index].header.break_type & 0x04 == 0
                && footnote::collect_notes(&section.paragraphs[index..])
                    .iter()
                    .any(|note| note.kind == footnote::NoteKind::Foot)
        });
        let notes_width = |switched: bool, col_width: f32| {
            if switched && switch_has_notes {
                col_width
            } else {
                body_width
            }
        };
        // Region-relative saved positions on the first page of each column
        // definition (#787, #881). Later pages start at the body top.
        let mut switch_top: Option<(usize, f32)> = None;
        // The y that a saved line's v_pos counts from: the body top, or the region top on the
        // page of a mid-page switch (#787), whose saved lines are region-relative.
        let band_origin_on = |switch_top: Option<(usize, f32)>, page: usize| match switch_top {
            Some((first, top)) if first == page => top,
            _ => body_top,
        };
        // Flow state, not display items, proves that the current page/column has
        // been consumed. Empty lines and paragraphs must preserve explicit
        // blank pages and columns.
        let mut has_flow_in_current_band = false;

        // Collect every section header/footer with its odd/even/both target.
        // Page finalization selects the entry for the printed parity (GG-16).
        let mut header_ctrls = Vec::new();
        let mut footer_ctrls = Vec::new();
        for para in &section.paragraphs {
            for c in &para.controls {
                if let Control::Generic(g) = c {
                    match &g.ctrl_id {
                        b"head" => header_ctrls.push((g, head_foot_apply(g))),
                        b"foot" => footer_ctrls.push((g, head_foot_apply(g))),
                        _ => {}
                    }
                }
            }
        }
        let furniture = Furniture {
            measured: crate::lineseg::has_measured_body(section),
            header: header_ctrls,
            footer: footer_ctrls,
            page_def: &page_def,
            body_left,
            body_width,
        };

        // Number both kinds in anchor order. Endnotes form the section-closing block.
        let notes = footnote::collect_notes(&section.paragraphs);
        let mut page_notes: Vec<&Note> = Vec::new();
        let pending_endnotes: Vec<&Note> = notes
            .iter()
            .filter(|note| note.kind == footnote::NoteKind::End)
            .collect();
        // Rule B20 (#633): front and behind paint layers of the page being filled.
        let mut layers = PageLayers::default();
        // List numbering/bullet counters advance in document order within each section.
        let mut list_state = crate::list::ListState::default();

        let mut finish_region = |extent: &mut Vec<SwitchExtent>,
                                 def: Option<&hwp_model::ColumnDef>,
                                 top,
                                 width,
                                 gap,
                                 count| {
            if let Some(divider) = def.and_then(|c| c.divider).filter(|d| d.is_visible())
                && count > 1
            {
                for SwitchExtent {
                    page,
                    bottom,
                    last_column,
                } in extent.drain(..)
                {
                    // Hangul draws a divider after the last occupied column
                    // too, provided there is another column to its right.
                    let divider_count = (last_column + 1).min(count - 1);
                    dividers.push((
                        page,
                        divider,
                        band_origin_on(top, page),
                        bottom.min(body_bottom),
                        width,
                        gap,
                        divider_count,
                    ));
                }
            }
            extent.clear();
        };

        let kept = section_has_keeps(doc, section);
        let mut lookahead = KeepLookahead::default();
        // Saved lines start where the line spacing puts them, or below the band of a paragraph
        // with a floating object; only the drawing keeps all tight text clear of what follows it.
        let keep_clear = anchors.is_none();
        let mut tight_text = TightText::default();
        // Where the text band of the last paragraph ends, when the next one starts elsewhere.
        let mut text_end: Option<f32> = None;

        for (para_index, para) in section.paragraphs.iter().enumerate() {
            text_end = None;
            let place = (pages.len(), col_band);
            // The number as this paragraph's own controls leave it, which its text is drawn with.
            let mut numbers = Cow::Borrowed(&page_numbers);
            if (para.chars.iter()).any(|ch| matches!(ch, HwpChar::ExtCtrl { code: 18, .. })) {
                let scratch = &mut warnings.scratch();
                numbers.to_mut().apply_controls(para, scratch);
            }
            let seen = without_hidden_number(para, &numbers);
            let marker = body_marker(&mut list_state, doc, para);
            // Where the tabs go matters only below tight text.
            let leads = if content_bottom < tight_text.at(place).band_end {
                tab_leads(
                    doc,
                    store,
                    &page,
                    para,
                    (body_left, col_width),
                    marker.as_deref(),
                    &notes,
                    &numbers,
                    warnings,
                )
            } else {
                Vec::new()
            };
            content_bottom =
                tight_text.next_top(doc, &seen, &leads, place, content_bottom, keep_clear);
            skipped_controls += para
                .controls
                .iter()
                .filter(|c| {
                    let rendered = matches!(
                        c,
                        Control::SectionDef(_) | Control::Table(_) | Control::Picture(_)
                    ) || page_control_is_rendered(c)
                        // `bokm` (bookmark) is an invisible marker by design (#254): omitting
                        // it from the page is correct, so it must not count as an unsupported
                        // omission. `%hlk` (hyperlink) is already drawn and styled by the
                        // hyperlink range pass (shape.rs::hyperlink_ranges), so its field
                        // control is not an omission either.
                        || [
                            *b"cold", *b"head", *b"foot", *b"fn  ", *b"en  ", *b"bokm", *b"%hlk",
                        ]
                        .contains(&c.ctrl_id())
                        // Render text boxes and shapes (line/rectangle/ellipse/arc/polygon).
                        || matches!(c, Control::Generic(g)
                            if g.ctrl_id == *b"gso "
                                && (!g.paragraph_lists.is_empty()
                                    || crate::shape_draw::has_shape(&g.raw_children)))
                        // Structured HWPX shapes (rect/ellipse/...).
                        || matches!(c, Control::Generic(g) if !g.gso_shapes.is_empty())
                        // HWPX containers (hp:container): render child shapes and text.
                        || matches!(c, Control::Generic(g) if g.container_box.is_some())
                        // Equations (hp:equation).
                        || matches!(c, Control::Generic(g) if g.equation.is_some() || g.chart.is_some());
                    !rendered
                })
                .count();

            // The #881 newsletter re-save places the next region below
            // the lowest line of either column, excluding trailing spacing.
            if flowing
                && para_index > 0
                && let Some(def) = body_column_definition(para)
            {
                if let Some(SwitchExtent {
                    page: page_index,
                    bottom: lowest,
                    ..
                }) = switch_extent.last()
                    && *page_index == pages.len()
                {
                    last_line_bottom = Some(*lowest);
                }
                finish_region(
                    &mut switch_extent,
                    active_def,
                    switch_top,
                    col_width,
                    col_gap,
                    col_count,
                );
                content_bottom = origin(last_line_bottom, content_bottom);
                active_def = Some(def);
                col_band = 0;
                col_count = usize::from(def.count);
                col_gap = def.gap as f32 / 100.;
                col_width = (body_width - col_gap * (col_count - 1) as f32) / col_count as f32;
                switched_columns = col_count > 1;
                switch_top = Some((pages.len(), content_bottom));
                tight_text = tight_text.above_columns();
                content_bottom = tight_text.next_top(
                    doc,
                    &seen,
                    &[],
                    (pages.len(), col_band),
                    content_bottom,
                    keep_clear,
                );
                prev_v_pos = -1;
                equation_flow = CachedEquationFlow::default();
                has_flow_in_current_band = false;
            }
            // Hangul can save the first line after an explicit column break without a boundary
            // flag and no higher than the line before it, when that column holds one line. So
            // the break itself opens the next column, or the next page after the last column. A
            // saved page flag on that line still decides alone.
            let placed_break = unequal_columns.is_some()
                && para.header.break_type & 0x08 != 0
                && para
                    .line_segs
                    .first()
                    .is_some_and(|seg| seg.flags & 0x1 == 0);
            let column_break = (kept || flowing || placed_break)
                && has_flow_in_current_band
                && para.header.break_type & 0x08 != 0;
            let explicit_page =
                para.header.break_type & 0x04 != 0 || (column_break && col_count == 1);
            let switch_here = column_switch.filter(|&(index, _)| index == para_index);
            let band_at = |index: usize, switched: bool, column_width: f32, gap: f32| {
                let stride = if switched { column_width + gap } else { 0.0 };
                BodyBand {
                    paper: (w, h),
                    body: (body_left, body_top, body_width, body_bottom - body_top),
                    column: (
                        body_left + index as f32 * stride,
                        if switched { column_width } else { body_width },
                    ),
                    switched,
                    band: index,
                }
            };
            // The saved lines as the flow puts them, to test a picture against.
            let (saved_lines, saved_origin, saved_top) = if text_float.is_some() {
                let geom = para_geometry(doc, para);
                let origin = band_origin_on(switch_top, pages.len());
                let mut flow = equation_flow;
                let top = para.line_segs.first().map_or(content_bottom, |seg| {
                    flow.place(
                        seg,
                        seg.v_pos < prev_v_pos,
                        true,
                        origin + seg.v_pos as f32 / 100.0,
                        content_bottom,
                        geom.spacing_top,
                    )
                });
                let mut lines = para.line_segs.clone();
                if let [seg] = para.line_segs[..] {
                    // The body wraps a single saved line again when its text is too wide for it.
                    let mut drawn_lines = |slack: f32| {
                        let mut trial = warnings.scratch();
                        let wrap = wrap_body(
                            store,
                            doc,
                            &page,
                            para,
                            (
                                body_left + seg.col_start as f32 / 100.0 - geom.left,
                                content_bottom,
                            ),
                            seg.seg_width as f32 / 100.0 * slack + geom.left + geom.right,
                            marker.as_deref(),
                            &notes,
                            &page_numbers,
                            section_measures_equations && !switched_columns,
                            None,
                            &crate::tab::tab_stops(doc, para),
                            None,
                            &mut trial,
                        );
                        warnings.absorb_budget(&trial);
                        wrap.lines.len()
                    };
                    if drawn_lines(CACHE_OVERFLOW_TOLERANCE) > 1 {
                        let step = seg.line_height.saturating_add(seg.line_spacing.max(0));
                        lines.extend((1..drawn_lines(1.0) as i32).map(|n| hwp_model::LineSeg {
                            v_pos: seg.v_pos.saturating_add(n.saturating_mul(step)),
                            flags: seg.flags & !0x3,
                            ..seg
                        }));
                    }
                }
                (lines, (body_left, origin + flow.shift), top)
            } else {
                (Vec::new(), (0.0, 0.0), 0.0)
            };
            // Whether an object in the paragraph leaves the text its room: a picture or a drawing in
            // a layer, a picture without data, which is not drawn, or a table in a layer that fits
            // the page there (#989).
            let mut leaves_room = |index: usize, control: &Control| {
                let table = match control {
                    Control::Table(table) => table,
                    Control::Picture(pic) if doc.resolve_bin(&pic.bin_ref).is_none() => {
                        return true;
                    }
                    _ => return crate::gso::beside_flow(control),
                };
                let geom = para_geometry(doc, para);
                let line_top =
                    para.line_segs
                        .first()
                        .map_or(content_bottom + geom.spacing_top, |seg| {
                            band_origin_on(switch_top, pages.len())
                                + seg.v_pos as f32 / 100.0
                                + equation_flow.shift
                        });
                let anchor = band_at(0, false, col_width, col_gap).anchor(geom, line_top);
                b20_single_column
                    && admits_body_anchor(para, switched_columns, col_count)
                    && crate::gso::b23_table_candidate(para, index, anchor.scope())
                    && b23_table_origin(
                        doc, store, &page, para, index, table, body_width, &anchor, &notes,
                    )
                    .is_some()
            };
            // Only plain text without saved lines is laid around a picture. Saved lines that keep
            // clear of it stay where they are. Saved lines that ignore it, a paragraph with an
            // object of its own that takes room and one that changes the columns start below it.
            if let Some(placed) = text_float
                && (placed.page != pages.len()
                    || placed.covers(&saved_lines, saved_origin, saved_top)
                    || body_column_definition(para).is_some()
                    || para
                        .controls
                        .iter()
                        .enumerate()
                        .any(|(index, c)| crate::gso::is_laid_object(c) && !leaves_room(index, c)))
            {
                if placed.page == pages.len() {
                    content_bottom = content_bottom.max(placed.bottom);
                    below_picture = Some(pages.len());
                }
                text_float = None;
            }
            // #787 (B22, probes d and f-j): both columns open 1136 HWPUNIT
            // below the last saved line, independent of line and paragraph
            // spacing. Measure the first group from that same origin. A
            // mid-page switch is admitted only after a saved line.
            let region_top = if switch_here.is_some() && paras_on_page > 0 {
                origin(last_line_bottom, content_bottom)
            } else {
                content_bottom
            };
            let group_top = if switch_here.is_some() {
                tight_text.above_columns().next_top(
                    doc,
                    &seen,
                    &[],
                    (pages.len(), 0),
                    region_top,
                    keep_clear,
                )
            } else {
                region_top
            };
            // A fitting group moves once. If both columns on the switch page
            // are too short, skip the right column and use a full body.
            let visual = crate::lineseg::column_visual(para);
            // No page holds this picture or chart, whether its line is saved or placed here.
            // The space before counts, except above a line saved at the top of a page or column.
            let space_before = if para.line_segs.first().is_some_and(|line| line.v_pos == 0) {
                0
            } else {
                crate::lineseg::list_space_before(doc, para)
            };
            if let Some((_, height)) = visual
                && height.saturating_add(space_before) > body_box.height_hu
            {
                warnings.push_once(
                    RenderIssueCode::ParagraphLineContentOverflow,
                    format!(
                        "{}",
                        (height.saturating_add(space_before) - body_box.height_hu) / 100
                    ),
                );
            }
            let (needed, needed_alone) = if kept {
                lookahead.measure(
                    doc,
                    store,
                    &section.paragraphs,
                    para_index,
                    band_at(col_band, switched_columns, col_width, col_gap),
                    group_top,
                    col_count,
                    column_switch,
                    b20_single_column,
                    section_measures_equations,
                    tight_text.at((pages.len(), col_band)),
                    keep_clear,
                    &notes,
                    &page_numbers,
                    warnings,
                )
            } else {
                (0.0, 0.0)
            };
            // Only a kept group can be too tall for its keep rule, not a lone table or picture.
            if needed_alone > body_box.height_hu as f32 / 100.0 + 0.001
                && let Some(result) = check.as_deref_mut()
            {
                *result = Some((section_index, para_index));
                return DisplayList { pages };
            }
            // Measure the table once per anchor, for both saved and cacheless lines. A table
            // taller than the body has no height here and keeps the row split.
            let region_object = flowing
                .then(|| {
                    crate::lineseg::region_table_height(
                        doc,
                        para,
                        (body_width * 100.).round() as i32,
                        body_box.height_hu,
                        store,
                        warnings,
                    )
                })
                .flatten()
                .or_else(|| {
                    // In one column, only a cacheless picture or chart that fits an empty page
                    // moves (#994).
                    visual.map(|(_, height)| height).filter(|height| {
                        flowing || (para.line_segs.is_empty() && *height <= body_box.height_hu)
                    })
                })
                .map(|height| height as f32 / 100.);
            // The line of a cacheless inline table that outgrew its stored height (#969). Notes
            // in the section and a keep rule anywhere in the body leave it out (#997).
            let grown_line = (para.line_segs.is_empty() && notes.is_empty() && !body_keeps)
                .then(|| {
                    crate::lineseg::grown_inline_table_line(
                        doc,
                        para,
                        (body_width * 100.).round() as i32,
                        body_box.height_hu,
                        store,
                        &mut warnings.scratch(),
                    )
                })
                .flatten()
                .map(|height| height as f32 / 100.);
            let lone_inline_table = crate::lineseg::inline_table_anchor(para).is_some();
            // The lines of a kept group count in HWPUNIT like the line of an inline table: here,
            // and where the page breaks between them. Other text breaks as it is drawn.
            let in_units = lone_inline_table || para_index < lookahead.group_end;
            let (needed, needed_alone, group_bottom) = if para.line_segs.is_empty()
                && let Some(height) = region_object
                && let height = height + para_geometry(doc, para).spacing_top
                && height >= needed
            {
                (height, needed_alone.max(height), group_top + height)
            } else {
                (needed, needed_alone, lookahead.bottom)
            };
            let exceeds = if in_units {
                exceeds_in_units
            } else {
                |value, limit| value > limit
            };
            // Rule B11: a table that moves by itself starts at the top of its page or column,
            // without the space before its paragraph (#1001).
            let dropped = if crate::lineseg::is_inline_table_line(para)
                && para.line_segs.is_empty()
                && !column_break
                && !explicit_page
            {
                para_geometry(doc, para).spacing_top
            } else {
                0.0
            };
            let moving_group = (needed > 0.0
                && (has_flow_in_current_band || (flowing && content_bottom > body_top))
                && !explicit_page
                && needed_alone - dropped <= body_bottom - body_top + 0.001
                && exceeds(group_bottom, body_bottom))
            .then_some(needed_alone);
            let next_column_top = tight_text.next_top(
                doc,
                &seen,
                &leads,
                (pages.len(), col_band + 1),
                band_origin_on(switch_top, pages.len()),
                keep_clear,
            );
            let advance_column = (switched_columns || placed_break)
                && col_band + 1 < col_count
                && moving_group
                    .is_none_or(|needed| !exceeds(needed - dropped, body_bottom - next_column_top));
            let body_overflow = moving_group.is_some()
                || ((switched_columns || placed_break) && column_break && !explicit_page)
                || (content_bottom > body_bottom
                    && paras_on_page > 0
                    && (!switched_columns || (para.line_segs.is_empty() && !explicit_page)));
            let keep_starts_page = moving_group.is_some() && !advance_column;
            if body_overflow && advance_column {
                col_band += 1;
                content_bottom = next_column_top;
                prev_v_pos = -1;
                has_flow_in_current_band = false;
            } else if body_overflow {
                flush_layers(&mut page, &mut layers, rec);
                rec.content_end(&page);
                if !page_notes.is_empty() {
                    note_pages.push(pages.len());
                }
                render_page_notes(
                    doc,
                    store,
                    &mut page,
                    &page_notes,
                    body_left,
                    notes_width(switched_columns, col_width),
                    body_width,
                    body_bottom,
                    warnings,
                );
                page_notes.clear();
                page_numbers.finish(
                    doc,
                    store,
                    &mut page,
                    &mut layers,
                    &furniture,
                    warnings,
                    rec,
                );
                if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                    // The returned pages carry content whose provenance was recorded; publishing
                    // them without resolving would silently drop it. Still-open spans are
                    // dropped and `SegmentMap::truncated` says the set is incomplete.
                    rec.resolve(&pages);
                    return DisplayList { pages };
                }
                content_bottom = body_top;
                prev_v_pos = -1;
                equation_flow = CachedEquationFlow::default();
                paras_on_page = 0;
                col_band = 0;
                has_flow_in_current_band = false;
            }

            // Explicit page break (PARA_HEADER break_type bit2 / hp:p pageBreak).
            // Break after prior paragraphs even when they contain only text boxes and no display items.
            if explicit_page && paras_on_page > 0 {
                flush_layers(&mut page, &mut layers, rec);
                rec.content_end(&page);
                if !page_notes.is_empty() {
                    note_pages.push(pages.len());
                }
                render_page_notes(
                    doc,
                    store,
                    &mut page,
                    &page_notes,
                    body_left,
                    notes_width(switched_columns, col_width),
                    body_width,
                    body_bottom,
                    warnings,
                );
                page_notes.clear();
                page_numbers.finish(
                    doc,
                    store,
                    &mut page,
                    &mut layers,
                    &furniture,
                    warnings,
                    rec,
                );
                if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                    // The returned pages carry content whose provenance was recorded; publishing
                    // them without resolving would silently drop it. Still-open spans are
                    // dropped and `SegmentMap::truncated` says the set is incomplete.
                    rec.resolve(&pages);
                    return DisplayList { pages };
                }
                content_bottom = body_top;
                prev_v_pos = -1;
                equation_flow = CachedEquationFlow::default();
                paras_on_page = 0;
                col_band = 0;
                has_flow_in_current_band = false;
            }
            if let Some((_, gap)) = switch_here {
                if paras_on_page > 0 {
                    // #787: both columns open at the same B22 origin. The
                    // saved v_pos reset here does not advance a column.
                    switch_top = Some((pages.len(), region_top));
                    content_bottom = group_top;
                    prev_v_pos = -1;
                } else {
                    switch_top = Some((pages.len(), body_top));
                }
                tight_text = tight_text.above_columns();
                switched_columns = true;
                col_count = 2;
                col_gap = gap;
                col_width = (body_width - gap) / 2.0;
            }
            let inline_table = (col_count == 1)
                .then(|| {
                    inline_table_in_text(
                        doc,
                        store,
                        &page,
                        para,
                        &para.line_segs,
                        body_width,
                        body_bottom - body_top,
                        &notes,
                    )
                })
                .flatten();
            let inline_shape = inline_table.as_ref().map(InlineTable::shape);
            let measure_equations = section_measures_equations && !switched_columns;
            let body_column_stride = if switched_columns {
                col_width + col_gap
            } else {
                0.0
            };
            let cacheless_width = if switched_columns {
                col_width
            } else {
                body_width
            };
            let mut anchor_band = col_band;
            // Kept until the paragraph's first line has its page: the cacheless path below may
            // still find that the line opens the next one (#1001).
            let mut numbers_before = para.line_segs.is_empty().then(|| page_numbers.clone());
            page_numbers.apply_controls(para, warnings);
            paras_on_page += 1;
            // Opened after the page-break blocks above: note blocks and page numbers are
            // emitted while finalizing the *previous* page and must stay outside this span.
            rec.begin_paragraph(section_index, para_index, para, &page);

            // Collect directly anchored footnotes for this paragraph.
            // Held with the WCHAR offset of each anchor rather than queued straight onto the
            // page: the fallback band can break a page in the middle of this paragraph (#282),
            // and a footnote belongs to the page its marker landed on. The cached band never
            // breaks mid-paragraph, so it queues the whole set at once.
            let has_inline_equation =
                measure_equations && crate::shape::has_unsized_inline_equation(para);
            let mut para_foot_notes: Vec<_> = footnote::para_notes(&notes, para)
                .into_iter()
                .filter(|(_, note)| note.kind == footnote::NoteKind::Foot)
                .collect();
            if !para.line_segs.is_empty() && !has_inline_equation && !equation_flow.active {
                page_notes.extend(para_foot_notes.drain(..).map(|(_, note)| note));
            }
            let tabs = crate::tab::tab_stops(doc, para);
            // #540 G1 establishes plain-body section-start spacing. #570 separately confirms
            // omitted space-before for a paragraph-anchored floating table host.
            // `para_geometry` already halves serialized spacing to HWPUNIT for body anchors.
            let mut geom = para_geometry(doc, para);
            if anchors.is_some()
                && para_index == 0
                && crate::lineseg::hosts_floating_body_object(para)
            {
                // Keep that omission; other floating/unknown hosts are conservative exclusions.
                // Table-relative host-line placement and wrap mode are outside #570.
                geom.spacing_top = 0.0;
            }
            if body_overflow && dropped > 0.0 {
                geom.spacing_top = 0.0;
            }

            // Top of this paragraph's first line, used as its table anchor.
            let mut para_top: Option<f32> = None;
            // Rules B20 and B23 (#633): the anchor this paragraph's floating objects resolve against
            // (design section 3). Set once from the first placed line and dropped, never
            // re-pointed, when the paragraph crosses a page or column boundary. While the section
            // is one column it resolves against the body column (row P19). After #713's measured
            // one-to-two switch (`column_switch`, phase B row Q8) it resolves COLUMN and PARA
            // against the active column: the right one (round 4 G16-G18, round 1 p14, round 3 N4,
            // round 6 R6-2) or the left one (#730 probe L2: box x0 95.0 = column left 85.0 + 10).
            // Every other multi-column layout keeps main's placement (#710).
            b20_single_column &= admits_body_anchor(para, switched_columns, col_count);
            // Design row F2 is decided once for all objects in this paragraph.
            let single_column = b20_single_column;
            let b20_anchor_at = |line_top: f32, band: usize| {
                single_column.then(|| {
                    band_at(band, switched_columns, col_width, col_gap).anchor(geom, line_top)
                })
            };
            let mut b20_anchor: Option<crate::gso::AnchorCtx> = None;
            let mut b20_boundary = false;
            // The serialization pass keeps the lines it wrote before #989: no saved file shows
            // the ones beside a picture with offsets or margins.
            let hosts_float = anchors.is_none() && single_column && !switched_columns && !flowing;
            let mut host_float: Option<WrapBox> = None;
            // A page break before this paragraph leaves the picture of an earlier one behind.
            text_float = text_float.filter(|placed| placed.page == pages.len());

            // Paragraph background/border pass (border_fill). Split the background into per-page
            // fragments when a paragraph crosses a page or column boundary (GC-9). Fragment state:
            // - bg_slice_top: current fragment's top y, set when its page's first line is placed.
            // - bg_slice_insert: insertion point in the current page's items, behind text.
            // - bg_slice_col_x, bg_slice_col_width: current fragment's column offset and width.
            // - bg_first_slice: whether this is the first fragment, which receives the top border.
            // - bg_slice_bottom: the bottom of the current fragment's last placed text line.
            let mut bg_slice_top: Option<f32> = None;
            let mut bg_slice_bottom = body_top;
            let mut bg_slice_insert = page.items.len();
            let mut bg_slice_col_x = 0.0f32;
            let mut bg_slice_col_width = col_width;
            let mut bg_first_slice = true;

            if let Some(anchors) = anchors.as_deref_mut() {
                anchors[section_index][para_index] = Some(BodyAnchor {
                    v_pos: ((content_bottom + geom.spacing_top
                        - if flowing {
                            band_origin_on(switch_top, pages.len())
                        } else {
                            body_top
                        })
                        * 100.0)
                        .round() as i32,
                    starts_page: keep_starts_page,
                });
            }
            let measured_lines = if has_inline_equation {
                measure_cached_equation_lines(store, doc, para, &tabs)
            } else {
                Vec::new()
            };
            // A width overflow has no measured Hancom rule. Reflow only that paragraph
            // against its own line box; any new extent moves the following content.
            let equation_wraps = measured_lines.iter().any(|line| line.overflows);
            if para.line_segs.is_empty() || equation_wraps {
                last_line_bottom = None;
                // Cacheless body advance follows declared line spacing. Its fallback
                // baseline and paragraph-spacing placement remain distinct from cached layout.
                // Set when the greedy wrap itself crossed a page boundary (#282).
                let mut equation_extra = 0.0;
                let mut past_band = 0.0;
                let mut band_size = 0.0;
                let mut reflow_shift = None;
                let metrics = crate::lineseg::paragraph_metrics(doc, para);
                let mut bottom_at_page_top = body_top + metrics.advance as f32 / 100.0;
                let mut line_top = content_bottom + geom.spacing_top;
                let height = metrics.height as f32 / 100.0;
                if let Some(placed) = text_float
                    && overlaps((line_top, line_top + height), (placed.top, placed.bottom))
                    && placed
                        .beside(
                            (body_left, body_width),
                            body_width - geom.left - geom.right,
                            height,
                            height,
                            body_bottom,
                        )
                        .is_none()
                {
                    line_top = placed.bottom;
                }
                let fits = single_column && line_top + metrics.height as f32 / 100.0 <= body_bottom;
                let scope = band_at(col_band, switched_columns, col_width, col_gap)
                    .anchor(geom, line_top)
                    .scope();
                if lays_out_empty(para, marker.as_deref(), fits, scope) {
                    // Design row P14: the line top the flow gives this empty paragraph, before
                    // it advances past it.
                    b20_anchor = b20_anchor_at(line_top, col_band);
                    // The anchor recorded above already carries this paragraph's space-before, so
                    // the flow has to consume that position, not skip past it, and the paragraph
                    // then owns the one line synthesis writes for it (its own line advance) (#422).
                    // Space-after is left out on purpose: nothing here establishes that an empty
                    // paragraph's gap moves a following anchor, and the raw-vs-half spacing unit
                    // question belongs to #415.
                    if !para.chars.is_empty() {
                        // Its fill and borders cover the line and its spacing, as they do for
                        // text without a line cache.
                        bg_slice_top = Some(line_top);
                        bg_slice_bottom = line_top + metrics.height as f32 / 100.0;
                        bg_slice_col_x = (col_band % col_count) as f32 * (col_width + col_gap);
                    }
                    if flowing {
                        last_line_bottom = Some(line_top + metrics.height as f32 / 100.);
                    }
                    if switched_columns {
                        // An empty paragraph is a line too: it lowers the switched divider (#780).
                        extend_switch_extent(
                            &mut switch_extent,
                            pages.len(),
                            col_band,
                            line_top + metrics.height as f32 / 100.0,
                        );
                    }
                    content_bottom = line_top + metrics.advance as f32 / 100.0;
                } else {
                    // Paragraph indent, margins and space-before (fallback only; caches encode these in col_start).
                    let entry_band = col_band;
                    let top = if equation_wraps {
                        let saved_top = body_top + para.line_segs[0].v_pos as f32 / 100.0;
                        (saved_top + equation_flow.shift).max(
                            content_bottom
                                + if equation_flow.after_cacheless {
                                    geom.spacing_top
                                } else {
                                    0.0
                                },
                        )
                    } else {
                        content_bottom + geom.spacing_top
                    };
                    para_top = Some(top);
                    // An equation reflow re-wraps a saved cache: not a measured B20 anchor.
                    if !equation_wraps {
                        b20_anchor = b20_anchor_at(top, entry_band);
                    }
                    let column = (
                        body_left + entry_band as f32 * body_column_stride,
                        cacheless_width,
                    );
                    // A paragraph with nothing but its picture is as tall as an empty one.
                    let pictures_alone =
                        marker.is_none() && crate::gso::only_pictures(para, |_| true);
                    if hosts_float
                        && let Some(anchor) = b20_anchor
                        && let Some((anchor, placed)) = WrapBox::of(doc, para, anchor, pages.len())
                        && !exceeds_in_units(placed.picture_bottom, body_bottom)
                        && (placed.pushes || placed.room(column).is_some())
                    {
                        // Where Hangul puts a picture whose text crosses the page is not
                        // measured, so such a paragraph keeps its placement in the flow.
                        let mut trial = warnings.scratch();
                        let wrap = wrap_body(
                            store,
                            doc,
                            &page,
                            para,
                            (column.0, top),
                            column.1,
                            marker.as_deref(),
                            &notes,
                            &page_numbers,
                            measure_equations,
                            inline_shape,
                            &tabs,
                            Some((placed, body_bottom)),
                            &mut trial,
                        );
                        warnings.absorb_budget(&trial);
                        let down = wrap.push.map_or(0.0, |(_, down)| down);
                        if wrap.lines.last().is_some_and(|line| {
                            let line_end = if pictures_alone {
                                top + height
                            } else {
                                line.baseline + line.descent(wrap.max_size)
                            };
                            !exceeds_in_units(line_end + down, body_bottom)
                        }) {
                            b20_anchor = Some(anchor);
                            host_float = Some(placed);
                        }
                    }
                    let WrappedBody {
                        scratch,
                        marker_items,
                        lines,
                        max_size,
                        last_y,
                        box_bottom,
                        extra,
                        line_advance,
                        push,
                        ..
                    } = wrap_body(
                        store,
                        doc,
                        &page,
                        para,
                        (column.0, top),
                        column.1,
                        marker.as_deref(),
                        &notes,
                        &page_numbers,
                        measure_equations,
                        inline_shape,
                        &tabs,
                        host_float
                            .or(text_float)
                            .filter(|_| !equation_wraps)
                            .map(|placed| (placed, body_bottom)),
                        warnings,
                    );
                    let descent = max_size * 0.4;
                    let total_items = scratch.items.len();
                    // A line taller than the body box itself cannot be rescued by any break.
                    // It is still drawn, so this is a geometry deviation rather than lost
                    // content - the same contract `TableCellContentOverflow` carries.
                    let tallest_line = lines
                        .iter()
                        .map(|line| line.ascent(max_size) + line.descent(max_size))
                        .fold(line_advance, f32::max);
                    if tallest_line > body_bottom - body_top {
                        warnings.push_once(
                            RenderIssueCode::ParagraphLineContentOverflow,
                            format!("{:.0}", tallest_line - (body_bottom - body_top)),
                        );
                    }
                    // Per line: where its items start in `scratch`, how far down it moves, and
                    // - when it opens a new page - the paragraph WCHAR offset the new page
                    // starts at, which decides how this paragraph's footnotes split. A line
                    // only breaks when the page it would leave behind carries something:
                    // otherwise the break pushes an empty page. That holds for the
                    // paragraph's own first line too, so a fallback paragraph starting within
                    // a descent of the body bottom moves down rather than drawing into the
                    // margin.
                    let mut plan: Vec<(usize, f32, usize, Option<u32>)> =
                        Vec::with_capacity(lines.len());
                    let mut dy = 0.0f32;
                    let mut band = entry_band;
                    let mut lines_in_band = 0usize;
                    let mut band_has_content = has_flow_in_current_band
                        || (flowing && top > body_top && paras_on_page > 1);
                    let mut region_top = if flowing {
                        band_origin_on(switch_top, pages.len())
                    } else {
                        body_top
                    };
                    for (i, line) in lines.iter().enumerate() {
                        let start_item = line.start;
                        let mut opens_page = None;
                        // Below the picture, unless an earlier line already left its page.
                        if let Some((_, down)) = push.filter(|&(at, _)| at == i && dy == 0.0) {
                            dy = down;
                        }
                        let line_end = if pictures_alone && host_float.is_some() {
                            top + dy + height
                        } else {
                            line.baseline + dy + line.descent(max_size)
                        };
                        // The empty line of an inline table can end where the table does. Lines
                        // around a picture are compared as `wrap_body` compares them.
                        let overflows = if host_float.or(text_float).is_some() {
                            exceeds_in_units(line_end, body_bottom)
                        } else {
                            exceeds(line_end, body_bottom)
                        };
                        if (lines_in_band > 0 || band_has_content) && overflows {
                            // The top of the next column, clear of the tight text above the region
                            // unless a line of this paragraph has already opened a page.
                            let next_column =
                                if plan.iter().all(|&(_, _, _, opens)| opens.is_none()) {
                                    tight_text.next_top(
                                        doc,
                                        &seen,
                                        &leads,
                                        (pages.len(), band + 1),
                                        region_top,
                                        keep_clear,
                                    )
                                } else {
                                    region_top
                                };
                            if switched_columns
                                && band + 1 < col_count
                                && (!flowing
                                    || next_column + line.ascent(max_size) + line.descent(max_size)
                                        <= body_bottom)
                            {
                                band += 1;
                                region_top = next_column;
                            } else {
                                band = 0;
                                region_top = body_top;
                                // Only a page break partitions the paragraph's footnotes.
                                opens_page = Some(if i == 0 {
                                    0
                                } else {
                                    line.source_start.unwrap_or(u32::MAX)
                                });
                            }
                            dy = region_top + line.ascent(max_size) - line.baseline;
                            lines_in_band = 0;
                            band_has_content = false;
                        }
                        lines_in_band += 1;
                        plan.push((start_item, dy, band, opens_page));
                    }
                    // Pagination may move the first line away from the entry cursor.
                    // Record its resolved top and only the break this line opened;
                    // a preceding table continuation already advanced the page.
                    if let (
                        Some(anchors),
                        Some(&(_, first_dy, _, first_opens_page)),
                        Some(first_line),
                    ) = (anchors.as_deref_mut(), plan.first(), lines.first())
                    {
                        anchors[section_index][para_index] = Some(BodyAnchor {
                            v_pos: ((first_line.baseline + first_dy
                                - first_line.ascent(max_size)
                                - if flowing && first_opens_page.is_none() {
                                    band_origin_on(switch_top, pages.len())
                                } else {
                                    body_top
                                })
                                * 100.0)
                                .round() as i32,
                            starts_page: keep_starts_page || first_opens_page.is_some(),
                        });
                    }
                    let para_split = plan.iter().any(|&(_, _, _, opens)| opens.is_some());
                    let mut src = scratch.items.into_iter();
                    let mut page_budget_spent = false;
                    let mut grid_bottom = 0.0f32;
                    bg_slice_bottom = body_top;
                    for (i, &(start_item, dy, band, opens_page)) in plan.iter().enumerate() {
                        let line = &lines[i];
                        let end = plan.get(i + 1).map_or(total_items, |next| next.0);
                        if (opens_page.is_some() || band != col_band)
                            && let Some(top) = bg_slice_top.take()
                        {
                            // Finish the fragment while its page and column still own the items.
                            let inserted = draw_para_bg_slice(
                                doc,
                                &mut page,
                                para,
                                body_left + bg_slice_col_x + geom.left,
                                (cacheless_width - geom.left - geom.right).max(1.0),
                                bg_slice_insert,
                                top,
                                bg_slice_bottom,
                                bg_first_slice,
                                false,
                                warnings,
                            );
                            rec.items_inserted(bg_slice_insert, inserted);
                            layers.bg_inserted(bg_slice_insert, inserted);
                            bg_first_slice = false;
                        }
                        if band != col_band && opens_page.is_none() {
                            rec.next_column(&page);
                            if i == 0 {
                                // An object without a B20 anchor follows the first line.
                                rec.anchor_here();
                            }
                        }
                        if let Some(cut) = opens_page {
                            // Only the notes whose marker stayed on this page. The rest wait
                            // for the page their marker moved to.
                            let split = para_foot_notes
                                .iter()
                                .position(|&(at, _)| at >= cut)
                                .unwrap_or(para_foot_notes.len());
                            page_notes.extend(para_foot_notes.drain(..split).map(|(_, note)| note));
                            flush_layers(&mut page, &mut layers, rec);
                            rec.content_end(&page);
                            if !page_notes.is_empty() {
                                note_pages.push(pages.len());
                            }
                            render_page_notes(
                                doc,
                                store,
                                &mut page,
                                &page_notes,
                                body_left,
                                notes_width(switched_columns, col_width),
                                body_width,
                                body_bottom,
                                warnings,
                            );
                            page_notes.clear();
                            // The page before a paragraph's first line keeps its own number.
                            let numbers_before = numbers_before.take().filter(|_| i == 0);
                            let controls_move = numbers_before.is_some();
                            if let Some(before) = numbers_before {
                                page_numbers = before;
                            }
                            page_numbers.finish(
                                doc,
                                store,
                                &mut page,
                                &mut layers,
                                &furniture,
                                warnings,
                                rec,
                            );
                            if controls_move {
                                page_numbers.apply_controls(para, warnings);
                            }
                            if !push_page_checked(
                                &mut pages,
                                &mut page,
                                Some((w, h)),
                                warnings,
                                rec,
                            ) {
                                page_budget_spent = true;
                                break;
                            }
                            if i == 0 {
                                // No part of the paragraph is on the page before, even when it
                                // paints nothing.
                                rec.line_moved(rec.current_owner(), page.items.len(), &page);
                            }
                            grid_bottom = 0.0;
                            prev_v_pos = -1;
                            // The continuation is real flow on the new page: a later explicit
                            // break must not be suppressed as "nothing on this page yet".
                            paras_on_page = 1;
                        }
                        let dx = (band as f32 - entry_band as f32) * body_column_stride;
                        col_band = band;
                        if bg_slice_top.is_none() {
                            bg_slice_top = Some(line.baseline + dy - line.ascent(max_size));
                            bg_slice_insert = page.items.len();
                            bg_slice_col_x = band as f32 * body_column_stride;
                        }
                        for (n, item) in src
                            .by_ref()
                            .take(end.saturating_sub(start_item))
                            .enumerate()
                        {
                            page.items.push(if dx == 0.0 && dy == 0.0 {
                                item
                            } else {
                                translate_item(item, dx, dy)
                            });
                            if i == 0 && n + 1 == marker_items {
                                rec.marker_drawn(&page);
                            }
                        }
                        if let (Some(table), Some(x)) = (&inline_table, line.table_x) {
                            grid_bottom = draw_inline_table(
                                doc,
                                store,
                                &mut page,
                                table,
                                x,
                                line.baseline + dy - line.ascent(max_size),
                                warnings,
                                rec,
                                measure_equations,
                            );
                        }
                        bg_slice_bottom =
                            (line.baseline + dy + line.descent(max_size)).max(grid_bottom);
                        if switched_columns {
                            extend_switch_extent(
                                &mut switch_extent,
                                pages.len(),
                                col_band,
                                if flowing {
                                    (line.box_bottom(max_size) + dy).max(grid_bottom)
                                } else {
                                    line.baseline + dy + line.descent(max_size)
                                },
                            );
                        }
                    }
                    if page_budget_spent {
                        // The returned pages carry content whose provenance was recorded;
                        // publishing them without resolving would silently drop it.
                        rec.resolve(&pages);
                        return DisplayList { pages };
                    }
                    let last_dy = plan.last().map_or(0.0, |&(_, dy, _, _)| dy);
                    if let (Some(first), Some(&(_, first_dy, band, _))) =
                        (lines.first(), plan.first())
                    {
                        anchor_band = band;
                        if switched_columns {
                            para_top = Some(first.baseline + first_dy - first.ascent(max_size));
                        }
                        // The objects of a paragraph go with its text below an earlier picture.
                        if host_float.is_none() && push.is_some_and(|(at, _)| at == 0) {
                            para_top = Some(top + first_dy);
                            b20_anchor = b20_anchor.and(b20_anchor_at(top + first_dy, band));
                        }
                    }
                    let text_bottom = (last_y + last_dy + descent + extra).max(grid_bottom);
                    if flowing {
                        last_line_bottom = Some((box_bottom + last_dy).max(grid_bottom));
                    }
                    // Saved lines advance by the line spacing (design doc 07, G1 body spacing
                    // evidence; #1005), but the text band is 1.6 times the text size. A reflowed
                    // saved paragraph keeps it, and so does a drawn last line with an object that
                    // leaves the band.
                    if para.line_segs.is_empty() {
                        past_band = if keep_clear {
                            let step = step_after(doc, para, line_advance, max_size);
                            line_spacing_past_band(&lines, step, max_size)
                        } else {
                            // The first line since the last page or column break inside the
                            // paragraph.
                            let open = plan.last().map_or(0, |&(_, last_dy, last_band, _)| {
                                plan.iter()
                                    .rposition(|&(_, dy, band, _)| {
                                        (dy, band) != (last_dy, last_band)
                                    })
                                    .map_or(0, |before| before + 1)
                            });
                            let top = lines.get(open).map_or(top, |line| {
                                line.baseline + last_dy - line.ascent(max_size)
                            });
                            let before = &lines[..open.min(lines.len())];
                            saved_end(doc, store, para, before, top, col_width, warnings)
                                - text_bottom
                        };
                        band_size = max_size;
                    }
                    content_bottom = text_bottom + geom.spacing_bottom;
                    if pictures_alone && host_float.is_some() {
                        content_bottom = top + last_dy + metrics.advance as f32 / 100.0;
                        // That is the whole step.
                        past_band = 0.0;
                        bg_slice_bottom = top + last_dy + height;
                    }
                    // The same sum from the top of a page, for the line of a table that moves there:
                    // the difference of two positions on the page before is rounded.
                    let ascent = lines.last().map_or(0.0, |line| line.ascent(max_size));
                    bottom_at_page_top = body_top + ascent + descent + extra + geom.spacing_bottom;
                    if para_split && crate::lineseg::is_inline_table_line(para) {
                        content_bottom = bottom_at_page_top;
                    }
                    equation_extra = extra;
                    if equation_wraps {
                        let saved = para.line_segs.last().expect("reflow has saved lines");
                        let saved_bottom =
                            body_top + saved.v_pos.saturating_add(saved.line_height) as f32 / 100.0;
                        let displacement = text_bottom - saved_bottom;
                        reflow_shift = Some(if para_split {
                            displacement
                        } else {
                            equation_flow.shift.max(displacement)
                        });
                    }
                    if para_split {
                        // The paragraph's remaining rows and any anchored object belong to the
                        // page it ended on, not to the one it started on.
                        para_top = Some(body_top);
                        anchor_band = col_band;
                        rec.anchor_here();
                        // Design row P16: a crossing paragraph keeps main's object placement.
                        b20_anchor = None;
                    }
                }
                // Whatever the band did not hand to an earlier page belongs to the page the
                // paragraph ended on.
                page_notes.extend(para_foot_notes.drain(..).map(|(_, note)| note));
                // #723: an attached table that splits finishes this page through `break_page`,
                // which closes the open text fragment there first.
                let mut split_ctx = TableSplitCtx {
                    pages: &mut pages,
                    page_numbers: &mut page_numbers,
                    furniture: &furniture,
                    page_notes: &mut page_notes,
                    body_top,
                    body_bottom,
                    body_left,
                    body_width,
                    notes_width: notes_width(switched_columns, col_width),
                    note_pages: &mut note_pages,
                    page_dims: (w, h),
                    prev_v_pos: &mut prev_v_pos,
                    paras_on_page: &mut paras_on_page,
                    col_band: &mut col_band,
                    has_flow: &mut has_flow_in_current_band,
                    layers: &mut layers,
                    bg_slice: bg_slice_top.map(|top| PendingBgSlice {
                        para,
                        left: body_left + bg_slice_col_x + geom.left,
                        width: (cacheless_width - geom.left - geom.right).max(1.0),
                        insert: bg_slice_insert,
                        top,
                        bottom: bg_slice_bottom,
                        first: bg_first_slice,
                        moves_with_table: crate::lineseg::is_inline_table_line(para),
                        line_end: page.items.len(),
                        numbers_before: numbers_before.take(),
                        owner: rec.current_owner(),
                    }),
                    line_moved: false,
                    detached: false,
                    cut_bottoms: Vec::new(),
                };
                store.switched_top_para =
                    switched_columns.then_some(std::ptr::from_ref(para) as usize);
                let text_owner = (col_count > 1)
                    .then(|| rec.objects_in_columns(para, &page))
                    .flatten();
                let mut grid_growth = 0.0;
                let band_end = content_bottom;
                let (objects_bottom, objects_split, objects_moved_whole, row_growth) =
                    layout_para_objects(
                        doc,
                        store,
                        &mut page,
                        para,
                        body_left + anchor_band as f32 * body_column_stride,
                        para_top.unwrap_or(content_bottom),
                        content_bottom,
                        if flowing { col_width } else { body_width },
                        (0.0, 0.0), // Top-level: a non-anchored shape's stored x/y is already page-absolute.
                        Some((&mut grid_growth, grown_line)),
                        b20_anchor.as_ref(),
                        Some(&mut split_ctx),
                        warnings,
                        rec,
                        measure_equations,
                        &notes,
                        inline_table.as_ref().map(|table| table.index),
                        // A band the B25 rule applies to: the body, and only while the body is
                        // one column here. A switched two-column body steps `x` by the column,
                        // and any other multi-column body keeps main's object placement, so both
                        // fail closed - the band to fill there is the column, not the body the
                        // probes measured.
                        if !switched_columns && single_column {
                            BandCarrier::Body
                        } else {
                            BandCarrier::Off
                        },
                        None,
                    );
                store.switched_top_para = None;
                // `break_page` took the open fragment and drew it on the page it finished. If
                // that break then failed (an exhausted page budget), no new page opened and the
                // final-page slice below would draw on the same page a second time.
                // #1001: a paragraph's one line that moved with its table took its fragment along,
                // which is still the first one.
                let line_moved = split_ctx.line_moved;
                let bg_closed_by_split =
                    bg_slice_top.is_some() && split_ctx.bg_slice.is_none() && !line_moved;
                if bg_closed_by_split && !objects_split {
                    bg_slice_top = None;
                }
                if b20_anchor.is_some() && host_float.is_some() {
                    text_float = host_float;
                }
                // On the new page the line still takes the height of its empty text line.
                let band_end = if line_moved {
                    bottom_at_page_top
                } else {
                    band_end
                };
                content_bottom = if line_moved {
                    objects_bottom.max(bottom_at_page_top)
                } else {
                    objects_bottom
                };
                equation_flow.shift += row_growth;
                equation_flow.active |= row_growth > 0.0;
                // Rule B11 (#644), cacheless reading: a table-only inline anchor occupies one line as
                // tall as the object block or the grown grid (#884). Line spacing and
                // space-after follow that height exactly once. At a page bottom the
                // anchor moves whole to the next page, either as its one (empty) text line
                // (`para_split`, which already set `para_top` to the new body top) or as a table
                // moved by `layout_table`; the line then starts at the new body top.
                let line_top = if objects_split {
                    objects_moved_whole.then_some(body_top)
                } else {
                    para_top
                };
                let mut line_floor = f32::MIN;
                let mut table_line = false;
                if flowing && let (Some(top), Some((_, height))) = (line_top, visual) {
                    let metrics = crate::lineseg::paragraph_metrics(doc, para);
                    let bottom = top + height.max(metrics.height) as f32 / 100.;
                    last_line_bottom = Some(bottom);
                    if switched_columns {
                        extend_switch_extent(&mut switch_extent, pages.len(), col_band, bottom);
                    }
                    line_floor = bottom
                        + (metrics.advance - metrics.height).max(0) as f32 / 100.
                        + geom.spacing_bottom;
                    content_bottom = content_bottom.max(line_floor);
                }
                if let Some(top) = line_top
                    && let Some(advance) = crate::lineseg::inline_table_line_advance(doc, para)
                {
                    if flowing
                        && let Some(height) = region_object.or_else(|| {
                            crate::lineseg::inline_table_line_height(para)
                                .map(|h| h as f32 / 100. + grid_growth)
                        })
                    {
                        last_line_bottom = Some(top + height);
                    }
                    let line_end = top + advance as f32 / 100.0 + grid_growth;
                    content_bottom = content_bottom.max(line_end + geom.spacing_bottom);
                    // That line decides where the next paragraph starts even when the text band is
                    // lower.
                    past_band = line_end + geom.spacing_bottom - band_end;
                    table_line = true;
                    // The anchor's one line is the table (B11): when the table moved whole, the
                    // line moved with it, so the prepass slot records the new page top too.
                    if objects_split
                        && objects_moved_whole
                        && let Some(anchors) = anchors.as_deref_mut()
                    {
                        anchors[section_index][para_index] = Some(BodyAnchor {
                            v_pos: 0,
                            starts_page: true,
                        });
                    }
                }
                // Close the last text slice, or retain the final-page approximation when an
                // attached table split after all text was placed. The fragment that was open
                // when the table split was closed on its own page by `break_page` (#723).
                if let Some(top) = bg_slice_top {
                    let (slice_insert, slice_top, slice_first, slice_col_x) = if objects_split {
                        // A line that moved keeps the column its table is drawn in.
                        let col_x = if line_moved {
                            bg_slice_col_x
                        } else {
                            col_band as f32 * body_column_stride
                        };
                        (0, body_top, bg_first_slice && line_moved, col_x)
                    } else {
                        (bg_slice_insert, top, bg_first_slice, bg_slice_col_x)
                    };
                    let before = page.items.len();
                    let inserted = draw_para_bg_slice(
                        doc,
                        &mut page,
                        para,
                        body_left + slice_col_x + geom.left,
                        (cacheless_width - geom.left - geom.right).max(1.0),
                        slice_insert,
                        slice_top,
                        content_bottom,
                        slice_first,
                        true,
                        warnings,
                    );
                    let owner = if objects_split {
                        rec.current_owner()
                    } else {
                        text_owner
                    };
                    rec.items_inserted_for(owner, slice_insert, inserted);
                    rec.items_attached(
                        owner,
                        before + inserted,
                        page.items.len() - before - inserted,
                    );
                    layers.bg_inserted(slice_insert, inserted);
                }
                // The objects and the shading above keep the text band; only the next paragraph
                // moves (#1005).
                let past_band = past_band_or_none(past_band, keep_clear);
                let seen = without_hidden_number(para, &page_numbers);
                let spaced = (past_band != 0.0 || !keep_clear) && (!objects_split || line_moved);
                let next_top = if spaced {
                    next_paragraph_top(doc, &seen, band_end, content_bottom, past_band, keep_clear)
                        .max(line_floor)
                } else {
                    content_bottom
                };
                // Text that the next paragraph can run into, also through a change of columns. A
                // loose line spacing leaves its text band alone, as 160 percent does.
                // The line of a table is never tight: its spacing starts below the table.
                let tight = spaced && !table_line && (past_band < 0.0 || next_top < content_bottom);
                // Nothing in the section asks for the text size of its last paragraph, nor for that
                // of one that is not set tight after others that are not.
                let leads = if para_index + 1 < section.paragraphs.len()
                    && (tight || tight_text.size.drawn > 0.0)
                {
                    tab_leads(
                        doc,
                        store,
                        &page,
                        para,
                        (body_left, col_width),
                        marker.as_deref(),
                        &notes,
                        &page_numbers,
                        warnings,
                    )
                } else {
                    Vec::new()
                };
                let size = largest_text_size(doc, &seen, &leads);
                // A blank line covers nothing and hides nothing.
                let shown = size.is_some() || needs_text_band(doc, &seen, keep_clear);
                tight_text.add(
                    (pages.len(), col_band),
                    if tight && shown { content_bottom } else { 0.0 },
                    geom.spacing_bottom,
                    size.map(|size| TextSize {
                        drawn: if past_band < 0.0 { band_size } else { 0.0 },
                        ..size
                    }),
                    tight && is_loosely_spaced(doc, para),
                );
                if spaced {
                    text_end = Some(content_bottom);
                    content_bottom = next_top;
                }
                if let Some(shift) = reflow_shift {
                    equation_flow.shift = shift + row_growth;
                    equation_flow.active = true;
                    if let Some(last) = para.line_segs.last() {
                        // The reflow cursor already includes the paragraph's space-after.
                        equation_flow.finish_line(last, 0.0);
                        prev_v_pos = last.v_pos;
                    }
                } else if has_inline_equation && equation_extra > 0.0 {
                    equation_flow.shift += equation_extra;
                    equation_flow.active = true;
                }
                equation_flow.after_cacheless = true;
                if flowing && switched_columns {
                    extend_switch_extent(
                        &mut switch_extent,
                        pages.len(),
                        col_band,
                        last_line_bottom.unwrap_or(content_bottom),
                    );
                }
                rec.end_segment(&page);
                has_flow_in_current_band = true;
                continue;
            }

            let last_content = last_content_seg(para);
            let marks = footnote::para_marks(&notes, para);
            let links = crate::shape::hyperlink_ranges(para);
            let mut cursor = CharCursor::default();
            // The top of the saved part before, which a part beside it shares (#989).
            let mut part_top = 0.0f32;
            for (i, seg) in para.line_segs.iter().enumerate() {
                // Bits0/1 declare authoritative page/column starts in saved
                // and synthesized caches. Without either boundary flag, use
                // the v_pos-reset heuristic.
                let measured = measured_lines.get(i).copied().unwrap_or_default();
                let suppress_reset = equation_flow.active && seg.flags & 0x3 == 0;
                // A one-column return can fit just one line on the first
                // page. A second zero then starts a page without a flag. The cache
                // decided that with the line and paragraph spacing, so do not measure
                // the fit again. The same holds for a picture or chart that does not fit below
                // the only line of a page (#994), and for the line of a lone inline table
                // (#987), unless the paragraph before it advances nothing. A line lower than
                // the table is not that line: some writers save one text line at 0 for every
                // paragraph.
                let return_wrap = (flowing
                    || visual.is_some()
                    || (crate::lineseg::inline_table_line_height(para)
                        .is_some_and(|height| seg.line_height >= height)
                        && follows_an_advance(doc, section, para_index)))
                    && col_count == 1
                    && seg.v_pos == 0;
                let (saved_boundary, saved_page_break) = if seg.flags & 0x3 != 0 {
                    (true, seg.flags & 0x1 != 0)
                } else if (seg.v_pos < prev_v_pos
                    // #787 probe g: in a switched body a line saved at the v_pos of the line
                    // before it opens the next column (both column tops sit at v_pos 150 when
                    // each starts with its paragraph's space-before).
                    || ((switched_columns || return_wrap) && seg.v_pos == prev_v_pos))
                    && !suppress_reset
                {
                    let band = col_band + 1;
                    (true, col_count == 1 || band.is_multiple_of(col_count))
                } else {
                    (false, false)
                };
                // Hangul saves a line that runs on both sides of a picture as two at one
                // position, the second starting right of the first (#989).
                let beside = !saved_boundary
                    && i.checked_sub(1).is_some_and(|previous| {
                        let previous = &para.line_segs[previous];
                        seg.v_pos == previous.v_pos
                            && seg.col_start
                                >= previous.col_start.saturating_add(previous.seg_width.max(1))
                    });
                let ascent = measured.ascent(seg);
                let height = measured.height(seg);
                let band_origin = band_origin_on(switch_top, pages.len());
                let stored_top = band_origin + seg.v_pos as f32 / 100.0;
                let flow_top = equation_flow.place(
                    seg,
                    seg.v_pos < prev_v_pos,
                    i == 0,
                    stored_top,
                    content_bottom,
                    geom.spacing_top,
                );
                let shifted_top = if beside {
                    part_top
                } else {
                    (stored_top + equation_flow.shift).max(flow_top)
                };
                let overflow = !saved_boundary
                    && ((equation_flow.active || measured.grows)
                        && shifted_top + height > body_bottom
                        || below_picture == Some(pages.len())
                            && shifted_top > stored_top + 0.02
                            && exceeds_in_units(shifted_top + height, body_bottom));
                let is_boundary = saved_boundary || overflow;
                let page_break = saved_page_break || overflow;
                if is_boundary {
                    // Design rows P16-P17: any page or column boundary in the paragraph, even
                    // before its first line, leaves its objects at main's placement.
                    b20_boundary = true;
                    b20_anchor = None;
                }
                if saved_boundary {
                    equation_flow = CachedEquationFlow::default();
                } else if overflow {
                    equation_flow.active = true;
                    equation_flow.shift = band_origin - stored_top;
                }
                if is_boundary
                    && (has_flow_in_current_band
                        || (flowing && saved_page_break && paras_on_page > 1))
                {
                    // Finish the current page/column background slice before
                    // crossing the boundary (GC-9), without drawing its lower edge.
                    if let Some(top) = bg_slice_top {
                        let inserted = draw_para_bg_slice(
                            doc,
                            &mut page,
                            para,
                            body_left + bg_slice_col_x + geom.left,
                            (bg_slice_col_width - geom.left - geom.right).max(1.0),
                            bg_slice_insert,
                            top,
                            content_bottom,
                            bg_first_slice,
                            false,
                            warnings,
                        );
                        rec.items_inserted(bg_slice_insert, inserted);
                        layers.bg_inserted(bg_slice_insert, inserted);
                        bg_first_slice = false;
                    }
                    if col_count > 1 && !page_break && i > 0 {
                        rec.next_column(&page);
                    }
                    if page_break {
                        // A page starts in band zero, and no row on it belongs to a band of the
                        // page before. `anchor_band` stays: the next drawn line sets it, and
                        // without one the objects keep the offset they had.
                        col_band = 0;
                        rec.anchor_here();
                        flush_layers(&mut page, &mut layers, rec);
                        rec.content_end(&page);
                        if !page_notes.is_empty() {
                            note_pages.push(pages.len());
                        }
                        render_page_notes(
                            doc,
                            store,
                            &mut page,
                            &page_notes,
                            body_left,
                            notes_width(switched_columns, col_width),
                            body_width,
                            body_bottom,
                            warnings,
                        );
                        page_notes.clear();
                        page_numbers.finish(
                            doc,
                            store,
                            &mut page,
                            &mut layers,
                            &furniture,
                            warnings,
                            rec,
                        );
                        if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                            // The returned pages carry content whose provenance was recorded; publishing
                            // them without resolving would silently drop it. Still-open spans are
                            // dropped and `SegmentMap::truncated` says the set is incomplete.
                            rec.resolve(&pages);
                            return DisplayList { pages };
                        }
                        // The cached line consumes the fresh page, whether a saved boundary
                        // or equation overflow moved it there.
                        paras_on_page = 1;
                        // Re-anchor attached objects to the new page's flow
                        // position instead of the paragraph's stale first-page y.
                        para_top = None;
                    } else {
                        // A column boundary advances within the current page.
                        col_band += 1;
                    }
                    content_bottom = band_origin_on(switch_top, pages.len());
                    // The next line establishes the new slice top and insertion
                    // point on the current page.
                    bg_slice_top = None;
                    bg_slice_insert = page.items.len();
                }
                // A page boundary above moves the origin to the new page's body top.
                let band_origin = band_origin_on(switch_top, pages.len());
                prev_v_pos = seg.v_pos;
                has_flow_in_current_band = true;

                let baseline_y = if overflow {
                    band_origin + ascent
                } else if equation_flow.active || measured.grows {
                    // A saved boundary starts over at the top of its own band: what was placed
                    // above it does not move its first line.
                    let top = if saved_boundary {
                        (band_origin + seg.v_pos as f32 / 100.0).max(content_bottom)
                    } else {
                        shifted_top
                    };
                    top + ascent
                } else {
                    // Keep the old arithmetic for unaffected documents, including saturation.
                    let stored_baseline =
                        band_origin + seg.v_pos.saturating_add(seg.baseline_gap) as f32 / 100.0;
                    // Below 100% line spacing the next saved line starts above the bottom of the
                    // previous one (#994). Such an overlap is not content to clear.
                    let overlap = i.checked_sub(1).map_or(0, |previous| {
                        let previous = &para.line_segs[previous];
                        let advance = seg.v_pos.saturating_sub(previous.v_pos);
                        if advance > 0 || beside {
                            advance.saturating_sub(previous.line_height).min(0)
                        } else {
                            0
                        }
                    });
                    stored_baseline.max(content_bottom + overlap as f32 / 100.0 + ascent)
                };
                // A retained anchor can be shorter than its grown rows. Keep
                // its saved geometry for drawing, but clear the full table.
                let extent = region_object.map_or(height, |h| height.max(h));
                part_top = baseline_y - ascent;
                last_line_bottom = Some(baseline_y - ascent + extent);
                // Every saved line, drawn or empty, lowers the switched divider (#780).
                if switched_columns {
                    extend_switch_extent(
                        &mut switch_extent,
                        pages.len(),
                        col_band,
                        baseline_y - ascent + extent,
                    );
                }

                let line_start = seg.text_start;
                let line_end = para
                    .line_segs
                    .get(i + 1)
                    .map_or_else(|| para.wchar_len(), |next| next.text_start);
                if line_end <= line_start {
                    continue;
                }
                let note_end = para_foot_notes.partition_point(|&(offset, _)| offset < line_end);
                page_notes.extend(para_foot_notes.drain(..note_end).map(|(_, note)| note));

                let mut items = shape_range_flow(
                    store,
                    doc,
                    para,
                    (line_start, line_end),
                    &mut cursor,
                    &marks,
                    page_numbers.visible_number(),
                    has_inline_equation,
                    inline_shape,
                    warnings,
                );
                // The next saved line already accounts for a terminal hard break. Advancing here as
                // well would push every following line below its saved position (#994), past the
                // page bottom, or lower the next region of a section with columns.
                if i + 1 < para.line_segs.len()
                    && matches!(items.last(), Some(InlineItem::LineBreak(_)))
                {
                    items.pop();
                }
                crate::shape::apply_link_style(&mut items, &links);

                // Alignment uses width after subtracting indent, so compute it below after resolving indent.
                let seg_width_pt = seg.seg_width as f32 / 100.0;
                let align = doc
                    .header
                    .para_shapes
                    .get(para.para_shape.0 as usize)
                    .map_or(0, |ps| ps.alignment());
                // #898 measures a tab stop from the column edge in the paragraph's first line of
                // a left-aligned or justified paragraph only.
                let column_edge = doc
                    .header
                    .para_shapes
                    .get(para.para_shape.0 as usize)
                    .is_some_and(|ps| crate::tab::column_edge_paragraph(ps, align));

                let baseline_gap_pt = ascent;
                let line_height_pt = height;
                fit_cached_equations(&mut items, ascent, height - ascent);
                equation_flow.active |= measured.grows;
                if measured.grows {
                    equation_flow.shift += height - seg.line_height as f32 / 100.0;
                }
                equation_flow.finish_line(seg, geom.spacing_bottom);

                let line_advance = if measured.grows {
                    height + (seg.line_spacing as f32 / 100.0).max(0.0)
                } else {
                    seg.line_height
                        .saturating_add(seg.line_spacing)
                        .max(seg.line_height) as f32
                        / 100.0
                };

                // Current column's x offset (col_start is column-relative and zero). Zero for a single column.
                let (col_x, line_col_width) = match &unequal_columns {
                    Some(columns) => columns[col_band % col_count],
                    None => (
                        (col_band % col_count) as f32 * (col_width + col_gap),
                        col_width,
                    ),
                };
                let box_x = body_left + col_x + seg.col_start as f32 / 100.0;
                // Start the background fragment at its page/column's first line top (GC-9).
                if bg_slice_top.is_none() {
                    bg_slice_top = Some(baseline_y - baseline_gap_pt);
                    bg_slice_col_x = col_x;
                    bg_slice_col_width = line_col_width;
                }

                let mut marker_advance = 0.0;
                if i == 0 || (switched_columns && para_top.is_none()) {
                    anchor_band = col_band;
                    para_top = Some(baseline_y - baseline_gap_pt);
                    if i == 0 && !b20_boundary {
                        let line_top = baseline_y - baseline_gap_pt;
                        b20_anchor = b20_anchor_at(line_top, col_band);
                        if hosts_float
                            && let Some((anchor, placed)) = saved_float(
                                |top| {
                                    let anchor = b20_anchor_at(top + geom.spacing_top, col_band)?;
                                    WrapBox::of(doc, para, anchor, pages.len())
                                },
                                (line_top, line_top + seg.line_height as f32 / 100.0),
                                (box_x, box_x + seg.seg_width as f32 / 100.0),
                                (line_top - geom.spacing_top).max(body_top),
                                |height| {
                                    saved_push(doc, &section.paragraphs[..=para_index], height)
                                },
                                content_bottom,
                            )
                            && !exceeds_in_units(placed.picture_bottom, body_bottom)
                        {
                            b20_anchor = Some(anchor);
                            host_float = Some(placed);
                        }
                    }
                }
                if i == 0
                    && let Some(m) = &marker
                {
                    let size = own_size(doc, para, &items);
                    marker_advance = render_list_marker(
                        &mut page,
                        store,
                        doc,
                        m,
                        (box_x, baseline_y, size),
                        warnings,
                    );
                    rec.marker_drawn(&page);
                }
                // col_start contains only the left margin; apply first-line/hanging indent here.
                let (first_indent, rest_indent) = line_indents(&geom, marker_advance);
                let indent = if i == 0 { first_indent } else { rest_indent };
                // A tab stop is measured from the column's left edge, and this line starts
                // `col_start` plus its own indent past that edge (#898) - on the paragraph's
                // first line only, every later line keeping the line-start origin. The measured
                // line is `Some` even when that sum is zero: it can start on the edge.
                let tab_inset =
                    (i == 0 && column_edge).then(|| seg.col_start as f32 / 100.0 + indent);
                let natural_width =
                    cached_line_width(&mut items, &tabs, i + 1 < para.line_segs.len(), tab_inset);
                // Align and wrap within the post-indent width so the right edge does not move.
                let text_width = (seg_width_pt - indent).max(1.0);
                let shift = align_line(
                    &mut items,
                    align,
                    text_width,
                    natural_width,
                    i == last_content,
                );
                let x = box_x + indent + shift;
                // A single-lineseg paragraph whose text substantially exceeds segment width has an
                // incomplete cache and wraps at segment width. Trust complete linesegs.
                // (`CACHE_OVERFLOW_TOLERANCE`).
                let wrap_width = if para.line_segs.len() == 1
                    && natural_width > text_width * CACHE_OVERFLOW_TOLERANCE
                {
                    text_width.max(10.0)
                } else {
                    f32::INFINITY
                };
                let mut lines = Vec::new();
                if let Some(capture) = &mut warnings.tab_placements {
                    capture.begin_range(para, line_start);
                }
                let last_y = place_wrapped(
                    &mut page,
                    items,
                    x,
                    (i == 0 && column_edge).then_some(body_left + col_x),
                    baseline_y,
                    wrap_width,
                    line_advance,
                    false,
                    &tabs,
                    0.0, // The line offset is already included in x.
                    &doc.header.border_fills,
                    inline_shape.map(|_| &mut lines),
                    warnings,
                    None,
                );
                if let Some(capture) = &mut warnings.tab_placements {
                    capture.end_range();
                }
                let line_bottom = last_y + (line_height_pt - baseline_gap_pt).max(0.0);
                content_bottom = if beside {
                    content_bottom.max(line_bottom)
                } else {
                    line_bottom
                };
                if let Some(table) = &inline_table {
                    for line in &lines {
                        if let Some(x) = line.table_x {
                            let bottom = draw_inline_table(
                                doc,
                                store,
                                &mut page,
                                table,
                                x,
                                line.baseline - baseline_gap_pt,
                                warnings,
                                rec,
                                measure_equations,
                            );
                            content_bottom = content_bottom.max(bottom);
                        }
                    }
                }
            }

            page_notes.extend(para_foot_notes.drain(..).map(|(_, note)| note));
            store.switched_top_para = switched_columns.then_some(std::ptr::from_ref(para) as usize);
            let text_owner = (col_count > 1)
                .then(|| rec.objects_in_columns(para, &page))
                .flatten();
            let (objects_bottom, objects_split, _, row_growth) = layout_para_objects(
                doc,
                store,
                &mut page,
                para,
                body_left + anchor_band as f32 * body_column_stride,
                para_top.unwrap_or(content_bottom),
                content_bottom,
                if flowing { col_width } else { body_width },
                (0.0, 0.0), // Top-level: a non-anchored shape's stored x/y is already page-absolute.
                None,
                b20_anchor.as_ref(),
                Some(&mut TableSplitCtx {
                    pages: &mut pages,
                    page_numbers: &mut page_numbers,
                    furniture: &furniture,
                    page_notes: &mut page_notes,
                    body_top,
                    body_bottom,
                    body_left,
                    body_width,
                    notes_width: notes_width(switched_columns, col_width),
                    note_pages: &mut note_pages,
                    page_dims: (w, h),
                    prev_v_pos: &mut prev_v_pos,
                    paras_on_page: &mut paras_on_page,
                    col_band: &mut col_band,
                    has_flow: &mut has_flow_in_current_band,
                    layers: &mut layers,
                    // A cached paragraph's fragments are outside #723's scope.
                    bg_slice: None,
                    line_moved: false,
                    detached: false,
                    cut_bottoms: Vec::new(),
                }),
                warnings,
                rec,
                measure_equations,
                &notes,
                inline_table.as_ref().map(|table| table.index),
                // Same band as the cached call above: the body, and only while the body is one
                // column here. A switched two-column body steps `x` by the column, and any other
                // multi-column body keeps main's object placement.
                if !switched_columns && single_column {
                    BandCarrier::Body
                } else {
                    BandCarrier::Off
                },
                None,
            );
            store.switched_top_para = None;
            if b20_anchor.is_some() && host_float.is_some() {
                text_float = host_float;
            }
            content_bottom = objects_bottom;
            equation_flow.shift += row_growth;
            equation_flow.active |= row_growth > 0.0;
            // Final or only background fragment: bottom border on; top border only on the first fragment.
            if let Some(top) = bg_slice_top {
                let (slice_insert, slice_top, slice_first) = if objects_split {
                    (0, body_top, false)
                } else {
                    (bg_slice_insert, top, bg_first_slice)
                };
                let before = page.items.len();
                let inserted = draw_para_bg_slice(
                    doc,
                    &mut page,
                    para,
                    body_left + bg_slice_col_x + geom.left,
                    (bg_slice_col_width - geom.left - geom.right).max(1.0),
                    slice_insert,
                    slice_top,
                    content_bottom,
                    slice_first,
                    true,
                    warnings,
                );
                let owner = if objects_split {
                    rec.current_owner()
                } else {
                    text_owner
                };
                rec.items_inserted_for(owner, slice_insert, inserted);
                rec.items_attached(
                    owner,
                    before + inserted,
                    page.items.len() - before - inserted,
                );
                layers.bg_inserted(slice_insert, inserted);
            }
            rec.end_segment(&page);
        }
        if skipped_controls > 0 {
            warnings.push(
                RenderIssueCode::UnsupportedControlOmitted,
                skipped_controls.to_le_bytes(),
            );
        }
        // Rule B20: the section's last body page closes its layers before its notes.
        flush_layers(&mut page, &mut layers, rec);
        let final_footnote_height = page_notes_reservation_height(
            doc,
            store,
            &page,
            &page_notes,
            body_left,
            notes_width(switched_columns, col_width),
        );
        if !page_notes.is_empty() {
            note_pages.push(pages.len());
        }
        render_page_notes(
            doc,
            store,
            &mut page,
            &page_notes,
            body_left,
            notes_width(switched_columns, col_width),
            body_width,
            body_bottom,
            warnings,
        );
        page_notes.clear();
        // No paragraph follows the last one: what comes next stays below its text band.
        content_bottom =
            tight_text.clear_of((pages.len(), col_band), text_end.unwrap_or(content_bottom));
        // Endnotes form a section-closing flow. Partition them by measured
        // note height, preserving last-page footnote space and opening as many
        // continuation pages as required.
        if !pending_endnotes.is_empty() {
            if let Some(placed) = text_float.filter(|placed| placed.page == pages.len()) {
                content_bottom = content_bottom.max(placed.bottom);
            }
            let heights: Vec<f32> = pending_endnotes
                .iter()
                .map(|note| measure_note_height(doc, store, &page, note, body_left, body_width))
                .collect();
            let mut next = 0usize;
            let mut page_limit = (body_bottom - final_footnote_height).max(body_top);
            while next < pending_endnotes.len() {
                let available = (page_limit - content_bottom).max(0.0);
                let mut used = 5.0; // separator gap
                let mut end = next;
                while end < pending_endnotes.len() && used + heights[end] <= available + 0.01 {
                    used += heights[end];
                    end += 1;
                }

                if end == next
                    && (content_bottom > body_top + 0.01 || page_limit < body_bottom - 0.01)
                {
                    rec.content_end(&page);
                    page_numbers.finish(
                        doc,
                        store,
                        &mut page,
                        &mut layers,
                        &furniture,
                        warnings,
                        rec,
                    );
                    if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                        // The returned pages carry content whose provenance was recorded; publishing
                        // them without resolving would silently drop it. Still-open spans are
                        // dropped and `SegmentMap::truncated` says the set is incomplete.
                        rec.resolve(&pages);
                        return DisplayList { pages };
                    }
                    // #738 D1: the continuation lands on the immediate next page, even when
                    // the first endnote did not fit on the last body page.
                    flush_layers(&mut page, &mut layers, rec);
                    content_bottom = body_top;
                    page_limit = body_bottom;
                    continue;
                }

                // A single note may itself exceed the body height. Consume it
                // to guarantee progress; the renderer will clip that legacy
                // unsupported case instead of looping indefinitely.
                if end == next {
                    used += heights[end];
                    end += 1;
                }
                let block_bottom = (content_bottom + used).min(page_limit);
                render_page_notes(
                    doc,
                    store,
                    &mut page,
                    &pending_endnotes[next..end],
                    body_left,
                    body_width,
                    body_width,
                    block_bottom,
                    warnings,
                );
                content_bottom = (content_bottom + used).min(page_limit);
                next = end;
                if next < pending_endnotes.len() {
                    rec.content_end(&page);
                    page_numbers.finish(
                        doc,
                        store,
                        &mut page,
                        &mut layers,
                        &furniture,
                        warnings,
                        rec,
                    );
                    if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                        // The returned pages carry content whose provenance was recorded; publishing
                        // them without resolving would silently drop it. Still-open spans are
                        // dropped and `SegmentMap::truncated` says the set is incomplete.
                        rec.resolve(&pages);
                        return DisplayList { pages };
                    }
                    // #738 D1: a crossing table's continuation, queued for the page after the
                    // last body page, lands on this endnote page, the immediate next one.
                    flush_layers(&mut page, &mut layers, rec);
                    content_bottom = body_top;
                    page_limit = body_bottom;
                }
            }
        }
        // #738 D1: a crossing table's continuation that no later body page took gets a page of
        // its own, as Hancom adds one (probe X3, X4, X6, X7, X8).
        if !layers.front.is_empty() || !layers.behind.is_empty() {
            rec.content_end(&page);
            page_numbers.finish(
                doc,
                store,
                &mut page,
                &mut layers,
                &furniture,
                warnings,
                rec,
            );
            if !push_page_checked(&mut pages, &mut page, Some((w, h)), warnings, rec) {
                rec.resolve(&pages);
                return DisplayList { pages };
            }
            flush_layers(&mut page, &mut layers, rec);
        }
        rec.content_end(&page);
        page_numbers.finish(
            doc,
            store,
            &mut page,
            &mut layers,
            &furniture,
            warnings,
            rec,
        );
        if !push_page_checked(&mut pages, &mut page, None, warnings, rec) {
            // The returned pages carry content whose provenance was recorded; publishing
            // them without resolving would silently drop it. Still-open spans are
            // dropped and `SegmentMap::truncated` says the set is incomplete.
            rec.resolve(&pages);
            return DisplayList { pages };
        }

        // Turn this section's spans into rows **before** any furniture is prepended: the
        // prepends splice onto the front of `page.items` and would shift every recorded index.
        rec.resolve(&pages);
        if std::mem::take(&mut store.switch_table_unfit)
            && column_switch.is_some()
            && switched_columns
        {
            store.switch_off.push(section_index);
        }

        // Prepend the page border to every page in this section.
        if let Some(border) = &page_border {
            for p in &mut pages[section_first_page..] {
                prepend_page_borders(p, border, warnings);
            }
        }

        if flowing && switch_top.is_some() {
            finish_region(
                &mut switch_extent,
                active_def,
                switch_top,
                col_width,
                col_gap,
                col_count,
            );
            for (index, divider, top, bottom, width, gap, divider_count) in dividers {
                if let Some(p) = pages.get_mut(index)
                    && bottom > top
                {
                    prepend_col_dividers(
                        p,
                        &divider,
                        &equal_divider_xs(body_left, width, gap, divider_count),
                        top,
                        bottom,
                        warnings,
                    );
                }
            }
            continue;
        }

        // #780: the measured switch paints its divider on every page of the switched body, at the
        // gap midpoint, from the body top (the region top on a mid-page switch's page, #787) to
        // the bottom of the lowest line in either column (B22). A page-break switch paints it over
        // a text-only switched body only; a mid-page switch admits only the bodies #787 and #789
        // measured, the journal template's objects among them (#780 probe c).
        if switched_columns
            && let Some((index, _)) = column_switch
            && let Some(divider) =
                body_column_definition(&section.paragraphs[index]).and_then(|c| c.divider)
            && divider.is_visible()
            && (switched_body_is_text_only(&section.paragraphs[index..])
                || section.paragraphs[index].header.break_type & 0x04 == 0)
        {
            for &SwitchExtent {
                page: page_index,
                bottom,
                ..
            } in &switch_extent
            {
                // Only a switched body's own footnote was measured (#789 v0-v2); a note from the
                // one-column part keeps the #780/#787 extent.
                let bottom = if switch_has_notes && note_pages.contains(&page_index) {
                    body_bottom
                } else {
                    bottom.min(body_bottom)
                };
                let top = band_origin_on(switch_top, page_index);
                if let Some(p) = pages.get_mut(page_index)
                    && bottom > top
                {
                    prepend_col_dividers(
                        p,
                        &divider,
                        &equal_divider_xs(body_left, col_width, col_gap, 1),
                        top,
                        bottom,
                        warnings,
                    );
                }
            }
        }

        // GG-17 prepends dividers to every page of a multi-column section.
        // Body height remains an approximation until Hancom samples establish
        // the exact per-page column extent.
        if (!switched_columns || flowing)
            && col_count > 1
            && let Some(divider) = col_def.and_then(|c| c.divider)
            && divider.is_visible()
        {
            let xs = match &unequal_columns {
                Some(columns) => columns
                    .windows(2)
                    .map(|pair| body_left + (pair[0].0 + pair[0].1 + pair[1].0) * 0.5)
                    .collect(),
                None => equal_divider_xs(body_left, col_width, col_gap, col_count - 1),
            };
            for p in &mut pages[section_first_page..] {
                prepend_col_dividers(p, &divider, &xs, body_top, body_bottom, warnings);
            }
        }
    }

    DisplayList { pages }
}

/// The B20 paint layers of the page being filled (rule B20, #633; design rows Z1-Z5).
///
/// A B20 object's items wait here instead of in `page.items`, and [`flush_layers`] places them
/// when the page's body content ends: BEHIND_TEXT pictures before every paragraph background
/// fill on the page (#992), IN_FRONT_OF_TEXT items after every body item and before notes and
/// furniture. From the first behind object on that draws a continued table or a caption, the
/// behind layer stays above the fills. Each kind keeps document order. The
/// display budget is charged when the items are created, as on main, so an exhausted budget stops
/// at the same object.
#[derive(Default)]
struct PageLayers {
    front: Vec<LayerEntry>,
    behind: Vec<LayerEntry>,
    /// Indices of the paragraph background fills `draw_para_bg_slice` inserted on this page,
    /// ascending and kept current under later inserts.
    bg_fills: Vec<usize>,
    /// Entries for the next page (#738 D1): a switched-body crossing table's continuation. Each
    /// [`flush_layers`] moves them into the layers of the page that follows.
    carry: Vec<(crate::gso::Layer, LayerEntry)>,
    /// Where the background fills above this page's behind items stand (empty, after those items,
    /// when any of them is above the fills). The pictures of the header and footer go before the
    /// range, and after it from the first one on that draws a caption.
    fills: std::ops::Range<usize>,
}

/// One B20 object's items and the segment span (paragraph) that owns them.
struct LayerEntry {
    items: Vec<Item>,
    /// A [`crate::gso::Layer::Flow`] object: ahead of the other entries of `front`.
    flow: bool,
    owner: Option<usize>,
    /// A crossing table's cell and paragraph spans are placed with this entry.
    carried: CarriedSegments,
    /// Draws a crossing table's continuation or a caption: Hangul's order of these against the
    /// background fills is not measured.
    unmeasured: bool,
}

impl LayerEntry {
    /// Attributes the entry placed at `at` on the page being filled.
    fn attach(&mut self, rec: &mut SegmentRecorder, at: usize, count: usize) {
        rec.items_attached(self.owner, at, count);
        rec.attach_carried(std::mem::take(&mut self.carried), at, count);
    }
}

impl PageLayers {
    fn push(
        &mut self,
        layer: crate::gso::Layer,
        items: Vec<Item>,
        owner: Option<usize>,
        unmeasured: bool,
    ) {
        let entry = LayerEntry {
            items,
            flow: layer == crate::gso::Layer::Flow,
            owner,
            carried: CarriedSegments::default(),
            unmeasured,
        };
        self.insert(layer, entry);
    }

    fn insert(&mut self, layer: crate::gso::Layer, entry: LayerEntry) {
        match layer {
            crate::gso::Layer::Front => self.front.push(entry),
            crate::gso::Layer::Behind => self.behind.push(entry),
            crate::gso::Layer::Flow => {
                let at = self.front.partition_point(|e| e.flow);
                self.front.insert(at, entry);
            }
        }
    }

    /// A paragraph background slice inserted `count` items (its fill) at `at` on this page.
    /// Runs for every background slice of every page, B20 or not, so it touches only the
    /// fills at or after `at` (none in the common append case), keeping the list sorted.
    fn bg_inserted(&mut self, at: usize, count: usize) {
        if count == 0 {
            return;
        }
        let p = self.bg_fills.partition_point(|&i| i < at);
        for index in &mut self.bg_fills[p..] {
            *index += count;
        }
        self.bg_fills.splice(p..p, at..at + count);
    }
}

/// Closes the page's B20 layers (rule B20, #633). Called at every page finalization site
/// before `rec.content_end` and the notes; with nothing queued it changes nothing, so a page
/// without B20 objects is finalized exactly as on main.
fn flush_layers(page: &mut PageList, layers: &mut PageLayers, rec: &mut SegmentRecorder) {
    let carry = std::mem::take(&mut layers.carry);
    flush_page_layers(page, layers, rec);
    for (layer, entry) in carry {
        layers.insert(layer, entry);
    }
}

fn flush_page_layers(page: &mut PageList, layers: &mut PageLayers, rec: &mut SegmentRecorder) {
    let mut bg_fills = std::mem::take(&mut layers.bg_fills);
    if layers.front.is_empty() && layers.behind.is_empty() {
        return;
    }
    // Design row Z3: a behind picture paints after the page border and before every paragraph
    // background on the page, as in Hangul (#992). Page borders and column dividers are prepended
    // after layout, so they stay below. A behind layer exists, so the page's background fills
    // move, in their order, before its first body item (each still attributed to the segment that
    // held it): a shape in front of the text that an earlier paragraph drew stays above them.
    // Hangul's order of a continued behind table or a caption against the fills is not measured,
    // so the first behind object that draws one stays above the fills, as before #992, and the
    // behind objects after it stay above that object. A continued table opens its page.
    // A page without a behind object keeps its order.
    // The page is rebuilt once and the recorder remapped in one pass, so the flush stays
    // linear in the page however many fills and behind objects it holds.
    if !layers.behind.is_empty() {
        // `bg_inserted` keeps the list sorted and distinct; this only drops stale indices.
        debug_assert!(bg_fills.windows(2).all(|w| w[0] < w[1]));
        let len = page.items.len();
        bg_fills.retain(|&i| i < len);
        let owners = rec.owners_at(&bg_fills, len);
        let behind = std::mem::take(&mut layers.behind);
        let below = behind.iter().take_while(|e| !e.unmeasured).count();
        let count = |entries: &[LayerEntry]| entries.iter().map(|e| e.items.len()).sum::<usize>();
        let (fills_at, inserted) = (count(&behind[..below]), count(&behind));
        let mut is_fill = vec![false; len];
        for &i in &bg_fills {
            is_fill[i] = true;
        }
        let old = std::mem::take(&mut page.items);
        let mut fills = Vec::with_capacity(bg_fills.len());
        let mut rest = Vec::with_capacity(len - bg_fills.len());
        for (index, item) in old.into_iter().enumerate() {
            if is_fill[index] {
                fills.push(item);
            } else {
                rest.push(item);
            }
        }
        rec.page_head_reordered(&bg_fills, inserted);
        // Each moved fill stays with the segment that held it; runs of one owner attach once.
        let mut start = 0;
        for end in 1..=owners.len() {
            if end == owners.len() || owners[end] != owners[start] {
                rec.items_attached(owners[start], fills_at + start, end - start);
                start = end;
            }
        }
        let mut head = Vec::with_capacity(fills.len() + inserted + rest.len());
        let split = below < behind.len();
        for (index, mut entry) in behind.into_iter().enumerate() {
            if index == below {
                head.append(&mut fills);
            }
            let at = head.len();
            let count = entry.items.len();
            head.append(&mut entry.items);
            entry.attach(rec, at, count);
        }
        head.append(&mut fills);
        layers.fills = if split { head.len() } else { fills_at }..head.len();
        head.extend(rest);
        page.items = head;
    }
    // Body content ends here: front items and everything after them are outside the open
    // spans' ranges, and each front object is attributed to its own paragraph instead.
    rec.content_end(page);
    for mut entry in layers.front.drain(..) {
        let at = page.items.len();
        let count = entry.items.len();
        entry.attach(rec, at, count);
        page.items.append(&mut entry.items);
    }
}

fn push_page_checked(
    pages: &mut Vec<PageList>,
    page: &mut PageList,
    next_dimensions: Option<(f32, f32)>,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
) -> bool {
    if !warnings.charge_page() {
        return false;
    }
    // The one place a page is pushed, and so the one place the recorder's page ordinal moves.
    rec.page_pushed();
    let next = next_dimensions.map_or(
        PageList {
            width_pt: 0.0,
            height_pt: 0.0,
            items: Vec::new(),
        },
        |(width_pt, height_pt)| PageList {
            width_pt,
            height_pt,
            items: Vec::new(),
        },
    );
    pages.push(std::mem::replace(page, next));
    true
}

/// Page-transition state used while splitting a body-flow table.
///
/// Nested tables inside cells or text boxes receive `None`. The current page
/// stays with the caller and is passed to `break_page` to avoid aliasing it.
struct TableSplitCtx<'a, 's: 'a> {
    pages: &'a mut Vec<PageList>,
    page_numbers: &'a mut PageNumberState,
    furniture: &'a Furniture<'s>,
    page_notes: &'a mut Vec<&'s Note<'s>>,
    body_top: f32,
    body_bottom: f32,
    body_left: f32,
    body_width: f32,
    /// The width the page's notes take: a mid-page switched body's column width when it holds
    /// a footnote (#789), else `body_width`.
    notes_width: f32,
    /// The pages whose bottom holds a footnote area (#789, the switched divider's extent).
    note_pages: &'a mut Vec<usize>,
    page_dims: (f32, f32),
    prev_v_pos: &'a mut i32,
    paras_on_page: &'a mut usize,
    col_band: &'a mut usize,
    has_flow: &'a mut bool,
    /// Rule B20 (#633): the paint layers of the page being filled, closed at every page break.
    layers: &'a mut PageLayers,
    /// The anchoring cacheless paragraph's open background fragment (#723). The first page
    /// break closes it on the page it finishes, down to the table content drawn there, as a
    /// text page split closes its fragment (#715); the paragraph's final page keeps the
    /// caller's approximation. It carries its own column x and width, and `break_page` always
    /// ends a page, never a column. `None` elsewhere.
    bg_slice: Option<PendingBgSlice<'a>>,
    /// `break_page` took a paragraph's one line to the page it opened, with its table (#1001).
    line_moved: bool,
    /// A scratch context (#738): `break_page` only moves the finished scratch page to `pages`
    /// and opens an empty one, with no layers, notes, numbering or flow state, so a switched-body
    /// crossing table can be cut into pieces that the caller places itself.
    detached: bool,
    /// The detached context's record of where the table content drawn on each finished
    /// scratch page ends (`break_page`'s `drawn_bottom`): the fragment planner's own cut,
    /// independent of the table's fill or border decoration (#738 D2).
    cut_bottoms: Vec<f32>,
}

/// An open paragraph background fragment handed to [`TableSplitCtx::break_page`]: the
/// arguments `draw_para_bg_slice` takes for a fragment that is neither the last one nor
/// finished by the text loop (#723).
struct PendingBgSlice<'a> {
    para: &'a Paragraph,
    left: f32,
    width: f32,
    /// Insertion point behind the fragment's text on its page.
    insert: usize,
    top: f32,
    /// The bottom of the fragment's last placed text line; `break_page` extends it to the
    /// table content drawn on the page.
    bottom: f32,
    /// Whether this is the paragraph's first fragment, which takes the top border.
    first: bool,
    /// A paragraph whose one line is its inline table, which never splits. When the table leaves
    /// the page, the line moves with it and the page keeps no fragment (#1001).
    moves_with_table: bool,
    /// The end of the fragment's own items on its page, before any object of the paragraph.
    line_end: usize,
    /// The page numbering before the paragraph's own controls, while its first line is on the
    /// page the controls were applied to.
    numbers_before: Option<PageNumberState>,
    /// The paragraph's segment span. The fragment is drawn while a table's span is open, so its
    /// appended border paths are attached to the paragraph, not left inside the table's range.
    owner: Option<usize>,
}

impl TableSplitCtx<'_, '_> {
    /// Runs the normal page-finalization sequence and opens a fresh page.
    /// Returns false if the page budget prevents the transition. `drawn_bottom` is the bottom
    /// of the table content drawn on the page being finished (`NEG_INFINITY` for none), which
    /// the paragraph's open background fragment extends to.
    fn break_page(
        &mut self,
        doc: &Document,
        store: &mut FontStore,
        page: &mut PageList,
        drawn_bottom: f32,
        warnings: &mut RenderIssueAccumulator,
        rec: &mut SegmentRecorder,
    ) -> bool {
        if self.detached {
            self.cut_bottoms.push(drawn_bottom);
            rec.page_pushed();
            let next = PageList {
                width_pt: page.width_pt,
                height_pt: page.height_pt,
                items: Vec::new(),
            };
            self.pages.push(std::mem::replace(page, next));
            return true;
        }
        // #723: close the paragraph's open background fragment on the page being finished,
        // before its layers flush, with the same registration as the text loop's split (#715).
        // #1001: the one line of a paragraph that is its inline table moves with the table, and
        // takes its items (the list marker) and its page number controls along.
        let (slice, mut moved) = match self.bg_slice.take() {
            Some(slice) if slice.moves_with_table && drawn_bottom == f32::NEG_INFINITY => {
                (None, Some(slice))
            }
            slice => (slice, None),
        };
        let line_items = match &moved {
            // Nothing of the table is on the page, so the line's items are its last ones.
            Some(line) if line.line_end == page.items.len() => page.items.split_off(line.insert),
            _ => Vec::new(),
        };
        if let Some(slice) = slice {
            let before = page.items.len();
            let inserted = draw_para_bg_slice(
                doc,
                page,
                slice.para,
                slice.left,
                slice.width,
                slice.insert,
                slice.top,
                // Like the paragraph's single-page and final-page slices, which reach its
                // attached objects through the content bottom (no Hancom measurement of a
                // mid-split page decides otherwise).
                slice.bottom.max(drawn_bottom),
                slice.first,
                false,
                warnings,
            );
            // The fill belongs to the paragraph even when its insertion point is also the open
            // table's first item (the fragment's lines painted nothing).
            rec.items_inserted_for(slice.owner, slice.insert, inserted);
            self.layers.bg_inserted(slice.insert, inserted);
            // The border paths are appended after the open table's own items. Attached to the
            // paragraph, they are a hole in the table's range (`SegmentRecorder::resolve`).
            let appended = page.items.len() - before - inserted;
            rec.items_attached(slice.owner, before + inserted, appended);
        }
        flush_layers(page, self.layers, rec);
        rec.content_end(page);
        if !self.page_notes.is_empty() {
            self.note_pages.push(self.pages.len());
        }
        render_page_notes(
            doc,
            store,
            page,
            self.page_notes,
            self.body_left,
            self.notes_width,
            self.body_width,
            self.body_bottom,
            warnings,
        );
        self.page_notes.clear();
        let numbers_before = moved.as_mut().and_then(|line| line.numbers_before.take());
        let controls_move = numbers_before.is_some();
        if let Some(before) = numbers_before {
            *self.page_numbers = before;
        }
        self.page_numbers
            .finish(doc, store, page, self.layers, self.furniture, warnings, rec);
        let opened = push_page_checked(self.pages, page, Some(self.page_dims), warnings, rec);
        if let Some(line) = moved {
            if controls_move {
                self.page_numbers.apply_controls(line.para, warnings);
            }
            // The line opens the new page, as it does when it starts there by itself: under the
            // table. Without a new page (the page budget is spent) it stays where it was.
            let dy = if opened {
                self.body_top - line.top
            } else {
                0.0
            };
            let at = page.items.len();
            let items = line_items.into_iter();
            page.items
                .extend(items.map(|item| translate_item(item, 0.0, dy)));
            rec.items_attached(line.owner, at, page.items.len() - at);
            if opened {
                rec.line_moved(line.owner, at, page);
                self.line_moved = true;
            }
        }
        if !opened {
            return false;
        }
        *self.prev_v_pos = -1;
        *self.paras_on_page = 0;
        *self.col_band = 0;
        *self.has_flow = false;
        true
    }

    /// Mark the continuation fragment as real flow on the new page. A later
    /// explicit or cached page break must not be suppressed merely because
    /// the page was opened by a table continuation.
    fn mark_flow(&mut self) {
        *self.paras_on_page = (*self.paras_on_page).max(1);
        *self.has_flow = true;
    }
}

/// One cached page-sized run of a cell.  The selections retain paragraph
/// boundaries, while `first_v_pos` translates Hancom's page-relative cache to
/// the fragment's page-space origin.
#[derive(Debug, Clone)]
struct CellFragmentGroup {
    selections: Vec<BoxParaSelection>,
    first_v_pos: i32,
    height: f32,
    has_content: bool,
}

#[derive(Debug, Clone)]
struct CellSplitPlan {
    groups: Vec<CellFragmentGroup>,
}

impl CellSplitPlan {
    fn is_usable(&self) -> bool {
        // Trailing blank groups carry declared row-height remainder only, so
        // they need no cached text.  Every fragment up to the last content
        // run must own cached geometry — a split required for text can never
        // be satisfied by a blank page.
        let Some(last_content) = self.groups.iter().rposition(|group| group.has_content) else {
            return false;
        };
        self.groups.len() > 1
            && self.groups[..=last_content]
                .iter()
                .all(|group| group.has_content)
    }
}

struct CellRenderLines {
    lines: Vec<Vec<hwp_model::LineSeg>>,
    space_before: Vec<i32>,
}

struct CellFragmentCapacity {
    current: f32,
    fresh_first: f32,
    following: f32,
    final_group: Option<f32>,
}

/// Build Regime-A cell fragments from the line layout saved by Hancom.
///
/// A CELL table is only safely splittable at a cached line boundary. Explicit
/// cached page starts (`flags & 1`) are preserved as hard page breaks.  A
/// vertical-position reset without that flag is a soft boundary: Hancom also
/// restarts `v_pos` for reasons other than a page break, so the run after the
/// reset is packed into the page capacity left by the previous fragment
/// whenever a complete cached line still fits there.  Otherwise a boundary is
/// selected immediately before the first cached line that would exceed the
/// remaining page capacity. A paragraph without line segments is not guessed
/// into a page: callers must surface an incomplete render when that paragraph
/// is part of a required split.
///
/// `fragment_margin_v` is the vertical cell margin each emitted fragment
/// spends on the page; it keeps the simulated capacity in step with the
/// emitter's greedy fragment packing.
fn cached_cell_split_plan(
    cell: &hwp_model::Cell,
    render_lines: Option<&CellRenderLines>,
    measured_content_h: f32,
    capacity: CellFragmentCapacity,
    fragment_margin_v: f32,
) -> Option<CellSplitPlan> {
    let lines_for = |index: usize| {
        render_lines.map_or_else(
            || cell.paragraphs[index].line_segs.as_slice(),
            |projection| projection.lines[index].as_slice(),
        )
    };
    let para_count = cell.paragraphs.len();
    let mut first_v = vec![0i32];
    let mut max_end = vec![0i32];
    let mut has_content = vec![false];
    let mut boundaries = HashSet::new();
    let mut current = 0usize;
    let mut previous_v = None;
    let mut saw_line = false;
    let mut current_capacity = capacity.current.max(0.0);
    let following_capacity = capacity.following.max(1.0);
    let last_line = capacity.final_group.and_then(|_| {
        cell.paragraphs
            .iter()
            .enumerate()
            .rev()
            .find_map(|(para_index, para)| {
                let wchar_len = para.wchar_len();
                lines_for(para_index)
                    .iter()
                    .rposition(|seg| seg.text_start < wchar_len)
                    .map(|seg_index| (para_index, seg_index))
            })
    });
    // Simulated content-space capacity left on the current page.  Closing a
    // fragment spends its height plus one vertical cell margin.
    let mut capacity_left = current_capacity;

    for (para_index, para) in cell.paragraphs.iter().enumerate() {
        let lines = lines_for(para_index);
        if lines.is_empty() {
            // Empty paragraphs are harmless; text without cached geometry is
            // not, because it could cross the required split.
            if !para.chars.is_empty() {
                return None;
            }
            continue;
        }
        let wchar_len = para.wchar_len();
        if lines
            .iter()
            .any(|seg| seg.text_start > wchar_len || seg.line_height <= 0 || seg.v_pos < 0)
        {
            return None;
        }

        for (seg_index, seg) in lines.iter().enumerate() {
            let line_end = lines
                .get(seg_index + 1)
                .map_or(wchar_len, |next| next.text_start);
            if line_end <= seg.text_start {
                // A trailing empty cache record is legal.  It carries no
                // visible content and therefore cannot define a split.
                continue;
            }
            let end = seg
                .v_pos
                .saturating_add(seg.line_height.max(seg.text_height));
            let run_origin =
                seg.v_pos - render_lines.map_or(0, |lines| lines.space_before[para_index]);
            if !saw_line && (end - run_origin) as f32 / 100.0 > current_capacity + 0.5 {
                // No complete cached line fits in the current-page sliver.
                // Size the first group for the fresh-page capacity; the
                // emitter will move it before drawing.
                current_capacity = capacity.fresh_first.max(1.0);
                capacity_left = current_capacity;
            }
            let explicit_boundary = saw_line && seg.flags & 0x1 != 0;
            let reset_boundary = saw_line
                && !explicit_boundary
                && previous_v.is_some_and(|previous| seg.v_pos < previous);
            let group_capacity = if last_line == Some((para_index, seg_index)) {
                capacity
                    .final_group
                    .unwrap_or(current_capacity)
                    .min(current_capacity)
            } else {
                current_capacity
            };
            let capacity_boundary = saw_line
                && !explicit_boundary
                && !reset_boundary
                && has_content[current]
                && (end - first_v[current]) as f32 / 100.0 > group_capacity + 0.5;
            if explicit_boundary || reset_boundary || capacity_boundary {
                // `closed_height` is content-only and both capacities were
                // passed in already excluding one vertical margin per
                // fragment, so charging `fragment_margin_v` exactly once per
                // closed fragment is correct — not a double subtraction.
                // The emitter draws each fragment as content + mt + mb, and
                // every fragment after the first must reserve its own margin
                // out of what remains on the simulated page.
                let closed_height = (max_end[current] - first_v[current]).max(0) as f32 / 100.0;
                capacity_left = (capacity_left - closed_height - fragment_margin_v).max(0.0);
                if explicit_boundary || capacity_boundary {
                    // A hard page break or a filled page starts the next
                    // fragment on a fresh page.
                    capacity_left = following_capacity;
                    current_capacity = following_capacity;
                } else {
                    // Soft reset: keep the following run on the current page
                    // when its first complete cached line fits the remaining
                    // capacity.  A fragment that may be moved by the emitter
                    // is never sized beyond a fresh page.
                    let soft = capacity_left.min(following_capacity);
                    if (end - seg.v_pos) as f32 / 100.0 > soft + 0.5 {
                        capacity_left = following_capacity;
                        current_capacity = following_capacity;
                    } else {
                        current_capacity = soft;
                    }
                }
                boundaries.insert((para_index, seg_index));
                current += 1;
                first_v.push(seg.v_pos);
                max_end.push(seg.v_pos);
                has_content.push(false);
            }
            if !has_content[current] {
                first_v[current] = run_origin;
            }
            max_end[current] = max_end[current].max(end);
            has_content[current] = true;
            previous_v = Some(seg.v_pos);
            saw_line = true;
        }
    }

    // Rebuild the per-group paragraph ranges in a second, deterministic pass.
    // Keeping the validation pass separate makes malformed cache handling
    // explicit and reuses the exact explicit/capacity decisions above.
    if !saw_line || !has_content.iter().all(|value| *value) {
        return None;
    }
    let group_count = has_content.len();
    let mut groups = (0..group_count)
        .map(|index| CellFragmentGroup {
            selections: vec![BoxParaSelection::Empty; para_count],
            first_v_pos: first_v[index],
            height: ((max_end[index] - first_v[index]).max(1) as f32) / 100.0,
            has_content: true,
        })
        .collect::<Vec<_>>();
    current = 0;
    for (para_index, para) in cell.paragraphs.iter().enumerate() {
        let lines = lines_for(para_index);
        if lines.is_empty() {
            // A control-only paragraph has no line boundary of its own. It is
            // attached to the current cached group so nested tables/images
            // are emitted once without inventing a page split. A paragraph
            // containing text would need a cached range and was rejected in
            // the validation pass above.
            if !para.controls.is_empty() {
                groups[current].selections[para_index] = BoxParaSelection::All;
            }
            continue;
        }
        let wchar_len = para.wchar_len();
        for (seg_index, seg) in lines.iter().enumerate() {
            let line_end = lines
                .get(seg_index + 1)
                .map_or(wchar_len, |next| next.text_start);
            if line_end <= seg.text_start {
                continue;
            }
            if boundaries.contains(&(para_index, seg_index)) {
                current += 1;
            }
            match &mut groups[current].selections[para_index] {
                BoxParaSelection::Empty => {
                    groups[current].selections[para_index] =
                        BoxParaSelection::Segments(seg_index..seg_index + 1);
                }
                BoxParaSelection::Segments(range) => range.end = seg_index + 1,
                BoxParaSelection::All => return None,
            }
        }
    }

    // A measured nested object or a cache tail can add a small amount beyond
    // the line geometry. Keep object overflow on the fragment that owns the
    // object; otherwise keep ordinary cache drift on the final fragment rather
    // than manufacturing another page boundary that is not in the source.
    let cached_height: f32 = groups.iter().map(|group| group.height).sum();
    if measured_content_h > cached_height
        && let Some(target) = groups
            .iter()
            .position(|group| {
                group
                    .selections
                    .iter()
                    .enumerate()
                    .any(|(para_index, selection)| {
                        !cell.paragraphs[para_index].controls.is_empty()
                            && match selection {
                                BoxParaSelection::All => true,
                                BoxParaSelection::Segments(range) => range.start == 0,
                                BoxParaSelection::Empty => false,
                            }
                    })
            })
            .or_else(|| groups.len().checked_sub(1))
            .and_then(|index| groups.get_mut(index))
    {
        target.height += measured_content_h - cached_height;
    }
    Some(CellSplitPlan { groups })
}

/// Page furniture (headers and footers), drawn whenever a page is finalized.
/// Header/footer entries retain their apply target and are selected by printed
/// page parity (GG-16).
struct Furniture<'a> {
    measured: bool,
    header: Vec<(&'a hwp_model::GenericControl, u8)>,
    footer: Vec<(&'a hwp_model::GenericControl, u8)>,
    page_def: &'a PageDef,
    body_left: f32,
    body_width: f32,
}

/// Header/footer apply target in `data[0..4]` LE u32 bits 0-1:
/// 0=both, 1=even, 2=odd. Missing or short data defaults to both.
fn head_foot_apply(g: &hwp_model::GenericControl) -> u8 {
    g.data.get(0..4).map_or(0, |b| {
        (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0x3) as u8
    })
}

const PAGE_NOTE_SEPARATOR_GAP: f32 = 5.0;

/// Selects an exact parity entry, then a BOTH fallback. A parity-specific
/// header must not leak onto the opposite page when no fallback exists.
fn select_furniture<'a>(
    entries: &[(&'a hwp_model::GenericControl, u8)],
    printed: u32,
) -> Option<&'a hwp_model::GenericControl> {
    let want = if printed % 2 == 1 { 2 } else { 1 };
    entries
        .iter()
        .find(|e| e.1 == want)
        .or_else(|| entries.iter().find(|e| e.1 == 0))
        .map(|e| e.0)
}

impl Furniture<'_> {
    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        doc: &Document,
        store: &mut FontStore,
        page: &mut PageList,
        fills: std::ops::Range<usize>,
        page_number: Option<u32>,
        printed: u32,
        warnings: &mut RenderIssueAccumulator,
        rec: &mut SegmentRecorder,
    ) {
        let header_height = self.page_def.margin_header.to_pt() as f32;
        let footer_height = self.page_def.margin_footer.to_pt() as f32;
        let header_top = self.page_def.margin_top.to_pt() as f32;
        let footer_top =
            page.height_pt - self.page_def.margin_bottom.to_pt() as f32 - footer_height;
        let boxes = [
            (false, &self.header, header_top, header_height),
            (true, &self.footer, footer_top, footer_height),
        ]
        .map(|(in_footer, entries, top, height)| {
            (in_footer, select_furniture(entries, printed), top, height)
        });
        let lists = boxes.iter().flat_map(|&(in_footer, control, top, height)| {
            let area = (self.body_left, top, self.body_width, height);
            control
                .into_iter()
                .flat_map(|control| &control.paragraph_lists)
                .map(move |list| (in_footer, &list.paragraphs, area))
        });
        self.render_pictures(doc, store, page, fills, lists.clone(), warnings, rec);
        for (_, paragraphs, (left, top, width, _)) in lists {
            layout_box_paragraphs(
                doc,
                store,
                page,
                paragraphs,
                left,
                top,
                width,
                warnings,
                BoxTextKind::Furniture {
                    measured: self.measured,
                },
                page_number,
            );
        }
    }

    /// Draws the floating pictures of the page's header and footer, given with their boxes. Hangul
    /// paints them above the body's behind-text pictures, below the paragraph backgrounds (`fills`,
    /// the page's items of those above such a picture) and below all text, IN_FRONT_OF_TEXT
    /// included. The footer's go above the header's, and `z_order` counts only within one of the
    /// two (#880). A caption's order against the backgrounds is not measured, so when one draws
    /// the pictures stay above `fills`, as before #992.
    #[allow(clippy::too_many_arguments)]
    fn render_pictures<'p>(
        &self,
        doc: &Document,
        store: &mut FontStore,
        page: &mut PageList,
        fills: std::ops::Range<usize>,
        lists: impl Iterator<Item = (bool, &'p Vec<Paragraph>, (f32, f32, f32, f32))>,
        warnings: &mut RenderIssueAccumulator,
        rec: &mut SegmentRecorder,
    ) {
        let paper = (page.width_pt, page.height_pt);
        let mut pictures: Vec<_> = lists
            .flat_map(|(in_footer, paragraphs, area)| {
                paragraphs
                    .iter()
                    .flat_map(|para| &para.controls)
                    .filter_map(move |control| {
                        let (pic, bytes, plan) = furniture_picture(doc, control, paper, area)?;
                        Some((in_footer, pic, bytes, plan))
                    })
            })
            .collect();
        if pictures.is_empty() {
            return;
        }
        pictures.sort_by_key(|(in_footer, pic, _, plan)| {
            (
                *in_footer,
                plan.layer == crate::gso::Layer::Front,
                pic.z_order,
            )
        });
        let mut below = PageList {
            width_pt: page.width_pt,
            height_pt: page.height_pt,
            items: Vec::new(),
        };
        // The first picture that draws a caption, and those after it, stay above the fills.
        let mut split = None;
        for (_, pic, bytes, plan) in pictures {
            let start = below.items.len();
            match place_b20_picture(
                doc, store, &mut below, pic, bytes, &plan, None, warnings, rec,
            ) {
                Some(true) => split = split.or(Some(start)),
                Some(false) => {}
                None => break,
            }
        }
        let above = below.items.split_off(split.unwrap_or(below.items.len()));
        // The later place first, so that the earlier one keeps its index.
        for (at, items) in [(fills.end, above), (fills.start, below.items)] {
            rec.furniture_inserted(at, items.len());
            page.items.splice(at..at, items);
        }
    }
}

/// A header's or footer's picture that is placed in its box instead of the text, with its image
/// data and plan.
fn furniture_picture<'a>(
    doc: &'a Document,
    control: &'a Control,
    paper: (f32, f32),
    area: (f32, f32, f32, f32),
) -> Option<(&'a hwp_model::Picture, &'a [u8], crate::gso::B20Plan)> {
    let Control::Picture(pic) = control else {
        return None;
    };
    let plan = crate::gso::furniture_plan(control, paper, area)?;
    Some((pic, doc.resolve_bin(&pic.bin_ref)?, plan))
}

fn measure_note_height(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    note: &Note,
    body_left: f32,
    body_width: f32,
) -> f32 {
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    let mut scratch_warnings = RenderIssueAccumulator::new();
    render_one_note(
        doc,
        store,
        &mut scratch,
        note,
        body_left,
        body_width,
        0.0,
        &mut scratch_warnings,
    ) + 3.0
}

fn page_notes_reservation_height(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    notes: &[&Note],
    body_left: f32,
    body_width: f32,
) -> f32 {
    if notes.is_empty() {
        return 0.0;
    }
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    let mut scratch_warnings = RenderIssueAccumulator::new();
    let mut height = 0.0f32;
    for note in notes {
        height = render_one_note(
            doc,
            store,
            &mut scratch,
            note,
            body_left,
            body_width,
            height,
            &mut scratch_warnings,
        );
        height += 3.0;
    }
    height + PAGE_NOTE_SEPARATOR_GAP
}

fn combined_page_note_reserve(earlier: f32, own: f32) -> f32 {
    let shared_separator = if earlier > 0.0 && own > 0.0 {
        PAGE_NOTE_SEPARATOR_GAP
    } else {
        0.0
    };
    earlier + own - shared_separator
}

/// The current page also carries earlier notes. If the first fragment moves, only its own
/// notes follow it to the fresh page.
fn table_first_fragment_bottoms(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    ctx: &TableSplitCtx<'_, '_>,
    first_page_notes: &[&Note],
    minimum_fragment_height: f32,
) -> (f32, f32) {
    let reserve = |store: &mut FontStore, notes: &[&Note]| {
        page_notes_reservation_height(doc, store, page, notes, ctx.body_left, ctx.notes_width)
    };
    let table_reserve = reserve(store, first_page_notes);
    // Do not make the fragment unplaceable on a fresh page. When the notes and
    // its minimum geometry cannot coexist, retain the table's prior geometry.
    let table_reserve = if table_reserve + minimum_fragment_height > ctx.body_bottom - ctx.body_top
    {
        0.0
    } else {
        table_reserve
    };
    let earlier_reserve = reserve(store, ctx.page_notes);
    (
        (ctx.body_bottom - combined_page_note_reserve(earlier_reserve, table_reserve))
            .max(ctx.body_top),
        (ctx.body_bottom - table_reserve).max(ctx.body_top),
    )
}

/// Draw the footnote/endnote area at the page bottom (separator, numbers and content). The notes
/// take `body_width` (a switched body's column width, #789); the separator keeps its length from
/// `separator_base`, the page's body width.
/// Move the block up so its bottom meets body_bottom.
#[allow(clippy::too_many_arguments)]
fn render_page_notes(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    notes: &[&Note],
    body_left: f32,
    body_width: f32,
    separator_base: f32,
    body_bottom: f32,
    warnings: &mut RenderIssueAccumulator,
) {
    if notes.is_empty() {
        return;
    }
    // 1) Stack notes from y=0 on a scratch page to measure total height.
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    let mut y = 0.0f32;
    // Object footnotes join the page after body notes at the same anchor paragraph.
    let mut ordered = notes.to_vec();
    ordered.sort_by_key(|note| note.number);
    for note in ordered {
        y = render_one_note(
            doc,
            store,
            &mut scratch,
            note,
            body_left,
            body_width,
            y,
            warnings,
        );
        y += 3.0; // Gap between notes.
    }
    // 2) Move up so the block bottom meets body_bottom; retain any overlap with body content.
    let top = (body_bottom - y).max(0.0);
    let sep_gap = PAGE_NOTE_SEPARATOR_GAP;
    if !warnings.charge_display_items(1) {
        return;
    }
    page.items.push(Item::Path {
        commands: vec![
            PathCmd::MoveTo(body_left, top - sep_gap),
            PathCmd::LineTo(body_left + separator_base * 0.34, top - sep_gap),
        ],
        fill: None,
        stroke: Some(Stroke::solid(0x0000_0000, 0.5)),
        rule: FillRule::NonZero,
    });
    // 3) Translate scratch items down by top and append them to the real page.
    for item in scratch.items.drain(..) {
        page.items.push(translate_item(item, 0.0, top));
    }
}

/// Draw one note (number marker and content paragraphs) at (x, y), returning its bottom y.
#[allow(clippy::too_many_arguments)]
fn render_one_note(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    note: &Note,
    x: f32,
    width: f32,
    y: f32,
    warnings: &mut RenderIssueAccumulator,
) -> f32 {
    // Rule B19 (#672): Hancom starts note text at the column left with the full column width
    // and draws no marker of its own. The number a reader sees is the note's own autoNum, laid
    // out inline by the paragraph shaper; a note without one shows no number (probe notes-a).
    // The value printed is the same computed `note.number` the body marker prints, in the
    // autoNum's own shape and decorations, so the two never disagree (a stored atno number can
    // be stale after a merge, for example).
    let mut bottom = y;
    for list in &note.content.paragraph_lists {
        let paragraphs = with_note_number(&list.paragraphs, note.number);
        bottom = layout_box_paragraphs(
            doc,
            store,
            page,
            &paragraphs,
            x,
            bottom,
            width,
            warnings,
            BoxTextKind::Other,
            None,
        );
    }
    bottom
}

/// A copy of a note's paragraphs whose own note numbers (atno kind 1 or 2) carry `number`.
fn with_note_number(paras: &[hwp_model::Paragraph], number: u32) -> Vec<hwp_model::Paragraph> {
    let mut paras = paras.to_vec();
    let value = u16::try_from(number).unwrap_or(u16::MAX).to_le_bytes();
    for para in &mut paras {
        for control in &mut para.controls {
            if let hwp_model::Control::Generic(g) = control
                && g.ctrl_id == *b"atno"
                && g.data.len() >= 6
                && matches!(g.data[0] & 0x0f, 1 | 2)
            {
                g.data[4..6].copy_from_slice(&value);
            }
        }
    }
    paras
}

/// A list marker (bullet/number) and the width it takes before the text, its gap included.
fn list_marker(
    store: &mut FontStore,
    doc: &Document,
    marker: &str,
    size: f32,
) -> Option<(crate::shape::ShapedRun, f32)> {
    let run = crate::shape::shape_plain(store, doc, marker, size, 0, false)?;
    let advance = run.width_pt + size * 0.3;
    Some((run, advance))
}

/// Draw a list marker (bullet/number) hanging left of the text start.
fn render_list_marker(
    page: &mut PageList,
    store: &mut FontStore,
    doc: &Document,
    marker: &str,
    placement: (f32, f32, f32),
    warnings: &mut RenderIssueAccumulator,
) -> f32 {
    let (box_left, baseline, size) = placement;
    let Some((run, advance)) = list_marker(store, doc, marker, size) else {
        return 0.0;
    };
    push_run(
        page,
        box_left,
        baseline,
        run,
        &doc.header.border_fills,
        warnings,
    );
    advance
}

/// Text offsets (first line, following lines) from the left edge of the line box.
///
/// Ground truth: a genuine Hangul `line_seg` stores only the paragraph's left
/// margin in `horzpos` — never the first-line indent, not even for a hanging
/// indent. The hanging space belongs to the list marker and lives *inside* the
/// text area, so the marker sits at the box edge, the first line clears it, and
/// every following line is indented by the hanging width. A positive indent
/// (positive indent) applies to the first line only.
fn line_indents(geom: &ParaGeom, marker_advance: f32) -> (f32, f32) {
    let hang = (-geom.first_indent).max(0.0);
    let first = if marker_advance > 0.0 {
        marker_advance.max(hang)
    } else {
        geom.first_indent.max(0.0)
    };
    (first, hang)
}

/// Converts a `BorderFill` background into a display item (GG-7).
/// Gradients and hatches require `Item::Path`; solid fills retain `Item::Rect`.
fn bg_fill_item(bf: &BorderFill, x: f32, y: f32, w: f32, h: f32) -> Option<Item> {
    if let Some(g) = bf.visible_gradient() {
        return Some(Item::Path {
            commands: rect_path_cmds(x, y, w, h),
            fill: Some(Fill::Gradient(Gradient {
                radial: g.radial,
                angle_deg: g.angle_deg,
                stops: g.stops.clone(),
            })),
            stroke: None,
            rule: FillRule::NonZero,
        });
    }
    if let Some((fg, style, bg)) = bf.visible_hatch() {
        return Some(Item::Path {
            commands: rect_path_cmds(x, y, w, h),
            fill: Some(Fill::Hatch {
                fg,
                bg,
                style: style as u32,
            }),
            stroke: None,
            rule: FillRule::NonZero,
        });
    }
    bf.visible_bg().map(|fill| Item::Rect { x, y, w, h, fill })
}

/// Axis-aligned rectangle path for background fills.
fn rect_path_cmds(x: f32, y: f32, w: f32, h: f32) -> Vec<PathCmd> {
    vec![
        PathCmd::MoveTo(x, y),
        PathCmd::LineTo(x + w, y),
        PathCmd::LineTo(x + w, y + h),
        PathCmd::LineTo(x, y + h),
        PathCmd::Close,
    ]
}

/// Copy an Item translated by (dx, dy).
fn translate_item(mut item: Item, dx: f32, dy: f32) -> Item {
    translate_item_in_place(&mut item, dx, dy);
    item
}

fn translate_item_in_place(item: &mut Item, dx: f32, dy: f32) {
    match item {
        Item::EquationSource { .. } => {}
        Item::Glyphs { x, y, .. } | Item::Rect { x, y, .. } | Item::Image { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        Item::Path { commands, .. } => {
            for command in commands {
                *command = translate_cmd(*command, dx, dy);
            }
        }
    }
}

/// Translate a PathCmd by (dx, dy).
fn translate_cmd(c: PathCmd, dx: f32, dy: f32) -> PathCmd {
    match c {
        PathCmd::MoveTo(x, y) => PathCmd::MoveTo(x + dx, y + dy),
        PathCmd::LineTo(x, y) => PathCmd::LineTo(x + dx, y + dy),
        PathCmd::CubicTo(a, b, c, d, e, f) => {
            PathCmd::CubicTo(a + dx, b + dy, c + dx, d + dy, e + dx, f + dy)
        }
        PathCmd::Close => PathCmd::Close,
    }
}

/// Caption layout width in points: explicit width for vertical captions, or
/// the object width otherwise (table 72).
fn caption_wrap_pt(caption: &Caption, obj_width: f32) -> f32 {
    caption
        .width
        .map_or(obj_width, |w| (w as f32 / 100.0).max(4.0))
}

struct CaptionPrelude {
    items: Vec<Item>,
    height: f32,
    gap: f32,
}

struct CaptionBlock<'a> {
    caption: &'a Caption,
    items: Vec<Item>,
    height: f32,
    wrap: f32,
}

fn prepare_caption_block<'a>(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    caption: Option<&'a Caption>,
    object_width: f32,
    warnings: &mut RenderIssueAccumulator,
) -> Option<CaptionBlock<'a>> {
    caption.map(|caption| {
        let wrap = caption_wrap_pt(caption, object_width);
        let (items, height) = layout_caption_items(doc, store, page, caption, wrap, warnings);
        CaptionBlock {
            caption,
            items,
            height,
            wrap,
        }
    })
}

fn inline_top_caption_offset(block: Option<&CaptionBlock<'_>>) -> f32 {
    block
        .filter(|block| block.caption.side == CaptionSide::Top)
        .map_or(0.0, |block| block.height + block.caption.gap as f32 / 100.0)
}

fn place_caption_block(
    page: &mut PageList,
    block: CaptionBlock<'_>,
    object: (f32, f32, f32, f32),
) -> f32 {
    let object_bottom = object.1 + object.3;
    let side = block.caption.side;
    let height = block.height;
    let bottom = place_caption_items(page, block.items, height, block.caption, object, block.wrap);
    match side {
        CaptionSide::Bottom => bottom.unwrap_or(object_bottom),
        CaptionSide::Left | CaptionSide::Right => object_bottom.max(object.1 + height),
        CaptionSide::Top => object_bottom,
    }
}

/// Lays caption paragraphs onto a scratch page and returns items plus height.
/// The caller translates them according to the caption side (GB-13).
fn layout_caption_items(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    caption: &Caption,
    wrap_width: f32,
    warnings: &mut RenderIssueAccumulator,
) -> (Vec<Item>, f32) {
    if caption.paragraphs.is_empty() {
        return (Vec::new(), 0.0);
    }
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    let bottom = layout_box_paragraphs(
        doc,
        store,
        &mut scratch,
        &caption.paragraphs,
        0.0,
        0.0,
        wrap_width.max(4.0),
        warnings,
        BoxTextKind::Other,
        None,
    );
    (scratch.items, bottom)
}

/// Places a caption beside the object rectangle with its configured gap.
/// Returns the caption bottom for bottom captions so body flow can advance.
fn place_caption_items(
    page: &mut PageList,
    items: Vec<Item>,
    height: f32,
    caption: &Caption,
    obj: (f32, f32, f32, f32),
    wrap: f32,
) -> Option<f32> {
    if items.is_empty() {
        return None;
    }
    let gap = caption.gap as f32 / 100.0;
    let (ox, oy, ow, oh) = obj;
    let (dx, dy) = match caption.side {
        CaptionSide::Bottom => (ox, oy + oh + gap),
        CaptionSide::Top => (ox, oy - gap - height),
        CaptionSide::Left => ((ox - gap - wrap).max(0.0), oy),
        CaptionSide::Right => (ox + ow + gap, oy),
    };
    for item in items {
        page.items.push(translate_item(item, dx, dy));
    }
    (caption.side == CaptionSide::Bottom).then_some(oy + oh + gap + height)
}

/// Grid-origin shift (left, top) in pt for a floating table (rules B14 #655, B16 #659).
///
/// Established for a top-level body floating table anchored to the paragraph vertically and to
/// the column or the paragraph horizontally, aligned top and left, with non-negative offsets.
/// Hancom draws the grid at the anchor plus its offsets plus one left and one top outer margin;
/// a paragraph-relative table also moves right by the anchor paragraph's left margin (not its
/// first-line indent). Hancom PDFs of a Hancom-authored 3x3 table (`corpus/hancom-repro/
/// issue-655/probe`, `issue-659/probe`): column-relative grid left 87.90 = body 85.08 + 2.83
/// margin; paragraph-relative with a 2834 HU left margin and 1417 HU indent 116.25 (+28.35);
/// offsets 1417/2834 HU add +14.20/+28.35 pt in both relations; right/bottom margins never move
/// the grid. Other relations, other alignments, negative offsets and nested lists (cells, text
/// boxes; `top_level` false) are unmeasured and keep (0, 0). The caller lays the table out at the
/// shifted origin so pagination and the following flow clear the grid: the flow advances by the
/// vertical offset plus the top margin, a no-overlap lower bound (Hancom's exact flow after the
/// table is unestablished: it moved the probe's MARKER 4.80 pt up for a 1417 HU offset). It keeps
/// the anchor origin when the shifted grid would cross the paper's right edge.
/// Fields: the HWPX placement, or the HWP5 object-common payload (HWP 5.0 §4.3.9 table 69:
/// attr @0, vertical offset @4, horizontal offset @8, outer margins left/right/top/bottom @24).
/// `para_left_pt` is the anchor paragraph's left margin in pt. An inline (treat-as-char) table
/// takes `inline_table_left_margin` instead (rule B18, #670), in every list.
fn floating_table_margin_shift(table: &Table, top_level: bool, para_left_pt: f32) -> (f32, f32) {
    if let Some(left) = inline_table_left_margin(table) {
        return (left, 0.0);
    }
    if !top_level {
        return (0.0, 0.0);
    }
    // (attr ok, horizontal relation, vertical offset, horizontal offset, left margin, top margin)
    let (attr_ok, horz_rel, vo, ho, left, top) = if let Some(p) = &table.placement {
        (
            !p.treat_as_char && p.vert_rel_to == 2 && p.vert_align == 0 && p.horz_align == 0,
            u32::from(p.horz_rel_to),
            p.vert_offset,
            p.horz_offset,
            p.out_margins[0],
            p.out_margins[2],
        )
    } else {
        let d = &table.common_data;
        let i32_at = |o: usize| {
            d.get(o..o + 4)
                .map(|b| i32::from_le_bytes(b.try_into().unwrap()))
        };
        let u16_at = |o: usize| {
            d.get(o..o + 2)
                .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
        };
        let (Some(attr), Some(vo), Some(ho), Some(left), Some(top)) =
            (i32_at(0), i32_at(4), i32_at(8), u16_at(24), u16_at(28))
        else {
            return (0.0, 0.0);
        };
        let attr = attr as u32;
        (
            attr & 1 == 0 && (attr >> 3) & 3 == 2 && (attr >> 5) & 7 == 0 && (attr >> 10) & 7 == 0,
            (attr >> 8) & 3,
            vo,
            ho,
            left,
            top,
        )
    };
    // 2 = COLUMN, 3 = PARA; offsets measured only when non-negative.
    if !attr_ok || !(horz_rel == 2 || horz_rel == 3) || vo < 0 || ho < 0 {
        return (0.0, 0.0);
    }
    let para = if horz_rel == 3 {
        para_left_pt.max(0.0)
    } else {
        0.0
    };
    (
        para + ho as f32 / 100.0 + f32::from(left) / 100.0,
        vo as f32 / 100.0 + f32::from(top) / 100.0,
    )
}

/// Left outer margin in pt of an inline (treat-as-char) table, or `None` for a floating one
/// (rule B18, #670).
///
/// Hancom starts an inline table's grid one left outer margin in from the pen position, in the
/// body and in nested lists alike, and ignores the horizontal offset. Hancom PDF of
/// `corpus/hancom-repro/issue-670/inline-table-margins.hwpx` (6 cases, cell margin 5.10 pt): a
/// 283 HU margin puts the cell text at 93.00 (85.08 + 2.83 + 5.10), a 1417 HU margin at 104.40
/// (+14.17), the same with a 1417 HU horizontal offset unchanged, and inside a table cell and a
/// text box the grid sits 14.17 pt after the preceding text. Top and bottom margins are already
/// in the anchor line (B11), so the vertical shift stays 0. Hancom keeps the shift and the stored
/// width past the paper and column edges (`inline-table-wide.hwpx` rows G/H), so neither the B16
/// paper guard nor the column clamp applies.
/// HWP5: object-common attr bit 0 and
/// the left outer margin @24 (HWP 5.0 §4.3.9 table 69).
fn inline_table_left_margin(table: &Table) -> Option<f32> {
    inline_table_left_margin_hu(table).map(|left| f32::from(left) / 100.0)
}

fn inline_table_left_margin_hu(table: &Table) -> Option<u16> {
    let left = if let Some(p) = &table.placement {
        if !p.treat_as_char {
            return None;
        }
        p.out_margins[0]
    } else {
        let d = &table.common_data;
        let attr = u32::from_le_bytes(d.get(0..4)?.try_into().ok()?);
        if attr & 1 == 0 {
            return None;
        }
        u16::from_le_bytes(d.get(24..26)?.try_into().ok()?)
    };
    Some(left)
}

fn inline_table_right_margin_hu(table: &Table) -> Option<u16> {
    if let Some(p) = &table.placement {
        Some(p.out_margins[1])
    } else {
        Some(u16::from_le_bytes(
            table.common_data.get(26..28)?.try_into().ok()?,
        ))
    }
}

/// Which carrier of an inline table's anchor paragraph a caller measured a band for (rule B25,
/// #890). The body column and a table cell were both probed; a caller that passes `Off` keeps the
/// previous position.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BandCarrier {
    /// No measured band: a text box, note, caption or container, and any column of a multi-column
    /// body.
    Off,
    /// A header or footer: no measured band either, and [`Furniture::render_pictures`] has already
    /// drawn its floating pictures.
    Furniture,
    /// The one-column body column the probes measured.
    Body,
    /// A table cell, whose probes carried no paragraph margin of their own.
    Cell,
}

/// Alignment shift the anchor paragraph puts on an inline (treat-as-char) table's grid (rule B25,
/// #890).
///
/// Hancom aligns the grid over the band the paragraph leaves - the container's width less the
/// anchor's left and right margins and the table's own outer margins - with left, justify and
/// distribute at the band's start, centre at half of what the grid leaves over and right at all of
/// it. Measured on Hancom 12.30.0 (6589) over two probes this CLI composed (local files, never
/// committed): an 80 mm grid in the 170 mm body reads 19.9/65.0/110.0 mm with no outer margin and
/// 30.0/65.0/100.0 with 10 mm on each side, justify and distribute read like left, and a 10 mm
/// paragraph left margin narrows the band from the left (band 30..190 mm: left 30.0, centre 70.0,
/// right 110.0); a 60 mm grid in a 170 mm cell with a 5 mm padding reads 24.9/75.0/125.1 mm.
///
/// Fail-closed: every shape no probe reached keeps the previous position - a text box or any other
/// carrier than the body and a cell (the caller passes [`BandCarrier::Off`]), a column of a
/// multi-column body, switched or plain (the band there is the column, not the body the probes
/// measured), an anchor paragraph that carries anything beside its table other than the invisible
/// markers a save leaves there and the HWP5 paragraph break (text, whitespace on either side of
/// the table, a second table, a picture, an equation, a drawing), a table carrying a caption (no
/// probe table had one, and a side caption is drawn beside the object rectangle, outside the grid
/// the band aligns), a paragraph right margin, a left margin together with outer margins (both
/// band terms unmeasured in one paragraph), a negative left margin (the paragraph's own text
/// geometry clamps it to zero, so what it does to the band is unmeasured), a left margin in a cell
/// (the cell probes carried none of their own, and body readings do not establish a nested rule),
/// an outer margin on a table inside a cell (the nested probes carried none either, and the left
/// one's measured shift is added by `margin_dx` whatever this returns),
/// a first-line indent, a grid as wide as the band, and "divide" alignment.
fn inline_table_band_shift(
    doc: &Document,
    para: &Paragraph,
    table: &Table,
    avail_width: f32,
    grid_width: f32,
    carrier: BandCarrier,
) -> f32 {
    if matches!(carrier, BandCarrier::Off | BandCarrier::Furniture) {
        return 0.0;
    }
    // A caption is laid out beside the object rectangle (`place_caption_items`), so a side caption
    // on a right-aligned grid could hang past the band's end; no probe table carried one.
    if table.caption.is_some() {
        return 0.0;
    }
    // The probes held the table alone in its anchor paragraph, with no text beside it and no
    // second object: what a save leaves there besides the table is the invisible markers (a column
    // definition, a section definition, a bookmark) and, in HWP5, the paragraph break `PARA_TEXT`
    // ends every paragraph with (HWPX's `<hp:t>` stores none). Text, whitespace, a second table, a
    // picture, an equation or a drawing combines flows no probe did, and `inline_table_in_text`
    // places the mixed shapes it accepts itself (#674), so the ones it declines keep the previous
    // position here too. Whitespace counts as text on either side: before the table it advances
    // Hancom's pen, and after it nothing says a centred or right-aligned line ignores it.
    let marker = |ctrl_id: [u8; 4]| matches!(&ctrl_id, b"cold" | b"secd" | b"bokm");
    let is_this_table =
        |control: &Control| matches!(control, Control::Table(one) if std::ptr::eq(one, table));
    let alone_in_controls = para.controls.iter().all(|control| match control {
        Control::Table(_) => is_this_table(control),
        Control::SectionDef(_) => true,
        Control::Generic(generic) => marker(generic.ctrl_id),
        Control::Picture(_) => false,
    });
    let alone_in_chars = para.chars.iter().enumerate().all(|(index, ch)| {
        let last = index + 1 == para.chars.len();
        match ch {
            HwpChar::CharCtrl(hwp_model::ctrl_char::PARA_BREAK) => last,
            HwpChar::ExtCtrl { ctrl_id, .. } if marker(*ctrl_id) => true,
            HwpChar::ExtCtrl { ctrl_index, .. } => ctrl_index
                .and_then(|index| para.controls.get(index as usize))
                .is_some_and(is_this_table),
            _ => false,
        }
    });
    if !alone_in_controls || !alone_in_chars {
        return 0.0;
    }
    let Some(shape) = doc.header.para_shapes.get(para.para_shape.0 as usize) else {
        return 0.0;
    };
    let left = shape.margin_left as f32 / 200.0;
    let right = shape.margin_right as f32 / 200.0;
    let outer_left = inline_table_left_margin(table).unwrap_or(0.0);
    let outer_right = inline_table_right_margin_hu(table).map_or(0.0, |hu| f32::from(hu) / 100.0);
    // A negative left margin is clamped to zero by the paragraph's own text geometry
    // (`margin_left.max(0)`), and a cell's paragraph carries no margin of its own in the probes -
    // neither reaches this rule from a reading.
    let unmeasured_left = left < 0.0
        || (left != 0.0
            && (outer_left != 0.0 || outer_right != 0.0 || carrier == BandCarrier::Cell));
    // The nested probes carried no outer margin on the inner table, so what one does to a cell's
    // band is unmeasured; the left one's measured shift is already in `margin_dx`.
    let cell_outer = carrier == BandCarrier::Cell && (outer_left != 0.0 || outer_right != 0.0);
    if right != 0.0 || shape.indent != 0 || unmeasured_left || cell_outer {
        return 0.0;
    }
    let band = avail_width - left - right - outer_left - outer_right;
    if band <= grid_width {
        return 0.0;
    }
    let fraction = match shape.alignment() {
        2 => 1.0,         // right: the band's end
        3 => 0.5,         // centre: half of what the grid leaves over
        0 | 1 | 4 => 0.0, // justify, left, distribute: the band's start
        _ => return 0.0,  // divide (5): unmeasured
    };
    left + (band - grid_width) * fraction
}

/// A body table can end a tab segment without text on both sides, outside
/// the renderer's mixed-line path. Hangul counts its object box and both
/// horizontal outer margins (#902, probe 4). The HWP5 common header holds
/// the width at byte 12 (§4.3.9 table 69). For an unsized authored table
/// use the renderer's grid width.
pub(crate) fn inline_table_advance_hu(table: &Table) -> Option<u32> {
    let left = inline_table_left_margin_hu(table)?;
    let right = inline_table_right_margin_hu(table)?;
    let width = if let Some(p) = &table.placement {
        p.width
    } else {
        i32::from_le_bytes(table.common_data.get(12..16)?.try_into().ok()?)
    };
    let width = if width > 0 {
        width as u32
    } else {
        (table_true_width(table) * 100.0).round() as u32
    };
    (width > 0).then(|| {
        width
            .saturating_add(u32::from(left))
            .saturating_add(u32::from(right))
    })
}

/// B18 (#674): the measured mixed paragraph has one inline table between text runs.
struct InlineTable<'a> {
    index: usize,
    table: &'a Table,
    width: f32,
    height: f32,
    left: f32,
    top: f32,
}

impl InlineTable<'_> {
    fn shape(&self) -> (usize, f32, f32) {
        (self.index, self.width, self.height)
    }
}

#[allow(clippy::too_many_arguments)]
fn inline_table_in_text<'a>(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    para: &'a Paragraph,
    saved_lines: &[hwp_model::LineSeg],
    width: f32,
    height_limit: f32,
    notes: &[Note],
) -> Option<InlineTable<'a>> {
    let mut tables =
        para.controls
            .iter()
            .enumerate()
            .filter_map(|(index, control)| match control {
                Control::Table(table) => Some((index, table)),
                _ => None,
            });
    let (index, table) = tables.next()?;
    if tables.next().is_some()
        || table.caption.is_some()
        || crate::shape::has_unsized_inline_equation(para)
        || table.rows != 1
        || table.cells.is_empty()
        || table.cells.iter().any(|cell| {
            cell.row_span != 1
                || cell.row != 0
                || cell.col >= table.cols.max(1)
                || cell
                    .paragraphs
                    .iter()
                    .any(crate::shape::has_unsized_inline_equation)
        })
    {
        return None;
    }
    let mut chars = para.chars.iter();
    let mut text_before = false;
    let mut anchor = 0u32;
    for ch in chars.by_ref() {
        if matches!(ch, HwpChar::ExtCtrl { ctrl_index: Some(i), .. } if *i as usize == index) {
            break;
        }
        anchor = anchor.saturating_add(ch.wchar_width());
        text_before |= matches!(ch, HwpChar::Text(c) if !c.is_whitespace());
    }
    if !text_before || !chars.any(|ch| matches!(ch, HwpChar::Text(c) if !c.is_whitespace())) {
        return None;
    }
    // B21 assigns notes to the block table and its fragments. The B18 mixed-line
    // probe carries no nested notes, so keep that established path for these tables.
    if !notes.is_empty()
        && table
            .cells
            .iter()
            .any(|cell| !footnote::collect_notes(&cell.paragraphs).is_empty())
    {
        return None;
    }
    let left = inline_table_left_margin(table)?;
    let right = inline_table_right_margin_hu(table)?;
    let (height, top, bottom) = crate::lineseg::inline_table_object_extent(table)?;
    if height <= 0 {
        return None;
    }
    let columns = table_col_widths(table, usize::from(table.cols.max(1)), 0.0);
    let advance = columns.iter().sum::<f32>() + left + f32::from(right) / 100.0;
    let geom = para_geometry(doc, para);
    if advance > width - geom.left - geom.right {
        return None;
    }
    let row_height = table
        .cells
        .iter()
        .filter(|cell| cell.row == 0)
        .map(|cell| cell.height.to_pt() as f32)
        .fold(0.0, f32::max);
    let (grid_heights, _, _) = measure_table_rows(
        doc,
        store,
        page,
        table,
        &columns,
        &[true],
        vec![if row_height > 0.0 { row_height } else { 18.0 }],
        false,
        &[],
        &[],
        None,
    );
    let grid_height = grid_heights[0].max(height as f32 / 100.0);
    let height = grid_height + (top + bottom) as f32 / 100.0;
    // Saved geometry stays authoritative only if the anchor line can contain the
    // measured grid. Text-only caches and smaller stored lines keep block flow.
    if !saved_lines.is_empty()
        && !saved_lines
            .iter()
            .rfind(|line| line.text_start <= anchor)
            .is_some_and(|line| line.line_height as f32 / 100.0 + 0.001 >= height)
    {
        return None;
    }
    if height > height_limit {
        return None;
    }
    Some(InlineTable {
        index,
        table,
        width: advance,
        height,
        left,
        top: top as f32 / 100.0,
    })
}

/// The 2266 HU mixed anchor lines in C-F have a 1926 HU baseline gap.
fn table_baseline_gap(height: f32) -> f32 {
    (height * 85.0).round() / 100.0
}

#[allow(clippy::too_many_arguments)]
fn draw_inline_table(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &InlineTable<'_>,
    x: f32,
    line_top: f32,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    measure_equations: bool,
) -> f32 {
    rec.begin_table(table.index, table.table, page);
    // The cells of a treat-as-char table in mixed text get no anchor (phase B): no Q7 probe
    // covered this case, so nested objects there keep main in both passes.
    let (bottom, _, _, _, _) = layout_table(
        doc,
        store,
        page,
        table.table,
        x + table.left,
        line_top + table.top,
        table.width,
        None,
        None,
        None,
        warnings,
        rec,
        measure_equations,
        &[],
        &mut Vec::new(),
        &[],
        None,
        None,
    );
    rec.end_segment(page);
    bottom
}

/// A text box's line box inside its frame (rule B19, #672): the left offset and width in pt
/// after removing the left and right text margins (HWPUNIT). Hancom PDFs of
/// `corpus/hancom-repro/issue-672/textbox.hwpx` (margins 283x4, 1417/567, 283/2834, 0x4) put
/// the left-aligned line start at box left + L and the right-aligned end at box right - R, and
/// its Save As caches store seg_width = box width - L - R. The text origin sits T below the box
/// top ([`text_box_top`]). A margin pair that leaves no room keeps the frame width.
fn text_box_inset(margins: Option<[u16; 4]>, box_width: f32) -> (f32, f32) {
    let Some([left, right, ..]) = margins else {
        return (0.0, box_width);
    };
    let (left, right) = (f32::from(left) / 100.0, f32::from(right) / 100.0);
    let width = box_width - left - right;
    // In HWPUNIT: exactly 8 pt left over is not always 8.0 in `f32`.
    if (width * 100.0).round() < 800.0 {
        return (0.0, box_width);
    }
    (left, width)
}

/// The top text margin in pt (rule B19): the Hancom PDF of `issue-672/textbox.hwpx` starts the text
/// 0, 2.9 and 5.7 pt below the box top for top margins of 0, 283 and 567 (#879).
fn text_box_top(margins: Option<[u16; 4]>) -> f32 {
    margins.map_or(0.0, |[_, _, top, _]| f32::from(top) / 100.0)
}

/// Moves a drawing object's text, `items` laid out from the top margin of the `(top, height)` box
/// down to `text_bottom`, to the vertical alignment the object states (`hp:subList@vertAlign`,
/// #879), inside its bottom text margin. Text taller than the room stays at the top.
fn align_shape_text(
    items: &mut [Item],
    vert_align: Option<u8>,
    margins: Option<[u16; 4]>,
    (top, height): (f32, f32),
    text_bottom: f32,
) {
    let bottom = margins.map_or(0.0, |[_, _, _, bottom]| f32::from(bottom) / 100.0);
    let spare = (top + height - bottom - text_bottom).max(0.0);
    let dy = match vert_align {
        Some(1) => spare * 0.5,
        Some(2) => spare,
        _ => return,
    };
    for item in items {
        translate_item_in_place(item, 0.0, dy);
    }
}

/// The text margins of an HWP5 text-box LIST_HEADER: left/right/top/bottom u16 at @8..@16, as
/// Hancom saved them for `textbox.hwpx` (Tb: 1417/567/283/283) and as
/// `lineseg::saved_generic_list_width` reads them.
fn hwp5_text_box_margins(header: &[u8]) -> Option<[u16; 4]> {
    let at = |o: usize| Some(u16::from_le_bytes(header.get(o..o + 2)?.try_into().ok()?));
    Some([at(8)?, at(10)?, at(12)?, at(14)?])
}

/// Column widths in pt exactly as `layout_table` draws them: the widest span-1 cell of each
/// column over every row, then `derive_col_widths` for columns only spans or nothing define.
pub(crate) fn table_col_widths(table: &Table, cols: usize, avail_width: f32) -> Vec<f32> {
    let mut col_w = vec![0.0f32; cols];
    for cell in &table.cells {
        let c = cell.col as usize;
        if cell.col_span == 1 && c < cols {
            col_w[c] = col_w[c].max(cell.width.to_pt() as f32);
        }
    }
    derive_col_widths(&mut col_w, table, avail_width);
    col_w
}

/// The height (gap plus laid-out caption) reserved for a table or B20 picture,
/// measured on a scratch accumulator held to `allowance` display items (`None`: no limit), and
/// the number of items that pass charged. On overflow it stops and returns the height it
/// reached; the live caption layout then stops at the live budget as on main.
fn measure_caption_height(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    cap: &Caption,
    available_width: f32,
    allowance: Option<usize>,
) -> (f32, usize) {
    let mut measure = RenderIssueAccumulator::new();
    if let Some(allowance) = allowance {
        measure.set_display_item_limit(allowance);
    }
    let wrap = caption_wrap_pt(cap, available_width);
    let (_, ch) = layout_caption_items(doc, store, page, cap, wrap, &mut measure);
    (cap.gap as f32 / 100.0 + ch, measure.display_items_charged())
}

/// A table's starting grid: column widths, stored row heights (unknown ones averaged, uncovered
/// rows zero), which rows carry a stored height, and whether any row is uncovered. Rows only
/// merged cells size start at zero: `measure_table_rows` gives them the merged cells' heights
/// (#1011), unless a cell holds content the synthesis measures differently (#1013). Rule B18
/// (#670): Hancom draws an inline table at its stored width even past the column (probe
/// `issue-670/inline-table-wide.hwpx` row H: a 505 pt grid drawn 505.3 pt wide in a 425.2 pt
/// column), so only floating tables are clamped to the available width.
fn table_grid(table: &Table, avail_width: f32) -> (Vec<f32>, Vec<f32>, Vec<bool>, bool) {
    let cols = table.cols.max(1) as usize;
    let rows = table.rows.max(1) as usize;
    let clamp_width = if inline_table_left_margin(table).is_some() {
        0.0
    } else {
        avail_width
    };
    let col_w = table_col_widths(table, cols, clamp_width);
    let mut row_h = vec![0.0f32; rows];
    let mut row_covered = vec![false; rows];
    // Rows with a stored height carry Hangul's final calculated height;
    // trust it. A measurement pass fills rows without a stored height.
    let mut row_stored = vec![false; rows];
    for cell in &table.cells {
        let (c, r) = (cell.col as usize, cell.row as usize);
        if cell.row_span == 1 && c < cols && r < rows {
            row_h[r] = row_h[r].max(cell.height.to_pt() as f32);
            row_stored[r] = true;
        }
        if c < cols && r < rows {
            let span_end = (r + (cell.row_span as usize).max(1)).min(rows);
            row_covered[r..span_end].fill(true);
        }
    }
    fill_unknown(&mut row_h, 18.0);
    for (height, merged_only) in row_h
        .iter_mut()
        .zip(crate::lineseg::merged_only_rows(table))
    {
        if merged_only {
            *height = 0.0;
        }
    }
    let uncovered = row_covered.iter().any(|covered| !covered);
    if uncovered {
        for (height, covered) in row_h.iter_mut().zip(&row_covered) {
            if !covered {
                *height = 0.0;
            }
        }
    }
    (col_w, row_h, row_stored, uncovered)
}

/// The grid height in pt `layout_table` gives `table` before any equation remeasure: its
/// starting grid (`table_grid`) grown by the cell measure pass (`measure_table_rows`) with
/// `cell_anchor`. Geometry only, nothing is drawn; the cell heights are memoized under the same
/// key `layout_table`'s own first measure uses, so the live layout reuses them.
fn measured_table_height(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    table: &Table,
    avail_width: f32,
    cell_anchor: Option<&crate::gso::AnchorCtx>,
    notes: &[Note],
) -> f32 {
    let (col_w, row_h, row_stored, _) = table_grid(table, avail_width);
    let (row_h, _, _) = measure_table_rows(
        doc,
        store,
        page,
        table,
        &col_w,
        &row_stored,
        row_h,
        false,
        &[],
        notes,
        cell_anchor,
    );
    rows_height(&row_h, is_inline(table))
}

/// The resolved origin of a B23 floating table (design-150 A4), or `None` (main) when its
/// measured grid would end below the anchor page's body bottom (Q9). The height comes from the
/// same layout the table gets (`measured_table_height`, cells anchored), so a row that grows in
/// measurement counts.
#[allow(clippy::too_many_arguments)]
fn b23_table_origin<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    para: &Paragraph,
    index: usize,
    table: &Table,
    avail_width: f32,
    anchor: &crate::gso::AnchorCtx,
    notes: &'s [Note<'s>],
) -> Option<(f32, f32)> {
    let plan = crate::gso::b20_plan(para, index, Some(anchor))?;
    let cols = table.cols.max(1) as usize;
    let grid_width: f32 = table_col_widths(table, cols, avail_width).iter().sum();
    let nested = anchor.nested();
    let height = measured_table_height(doc, store, page, table, avail_width, Some(&nested), notes);
    let (gx, gy) = crate::gso::resolve_float_origin(&plan.pos, (grid_width, height), &plan.frames);
    let body_bottom = plan.frames.body.1 + plan.frames.body.3;
    (gy + height <= body_bottom + 0.01).then_some((gx, gy))
}

/// How a switched-body floating table that crosses the body bottom continues (#738 D1/D2).
#[derive(Debug, Clone, Copy, PartialEq)]
enum CrossingKind {
    /// Room at least 20.5 pt (X2, X4, X7, X8): the first piece ends at the body bottom.
    Split,
    /// Room at most 10.4 pt (X1, X3, X6): the whole table goes to the continuation place.
    Whole,
}

/// The measured continuation of a left-column switched-body floating table that crosses the
/// body bottom (#738): the rest goes to the next page's right column at the body top.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CrossingPlan {
    kind: CrossingKind,
    /// The resolved origin on the anchor page.
    origin: (f32, f32),
    /// The continuation origin on the next page: the right column's left edge, the body top.
    rest: (f32, f32),
    body_bottom: f32,
    layer: crate::gso::Layer,
}

/// The #738 plan for a B23 table that fails the body-bottom fit, or `None` (the section keeps
/// the fallback). Only the probed configuration is admitted: a top-level left-column anchor in
/// a measured switched body, a 1x1 CELL-policy table without caption, and a room outside the
/// unmeasured band between 10.4 and 20.5 pt (D2). A continuation taller than one column is not
/// measured (D3).
#[allow(clippy::too_many_arguments)]
fn b23_crossing_plan<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    para: &Paragraph,
    index: usize,
    table: &Table,
    avail_width: f32,
    anchor: &crate::gso::AnchorCtx,
    notes: &'s [Note<'s>],
) -> Option<CrossingPlan> {
    if !anchor.switched_body
        || anchor.nested
        || !anchor.column_relations_only
        || table.rows != 1
        || table.cols != 1
        || table.cells.len() != 1
        || table.caption.is_some()
        || table.page_break_policy() != hwp_model::TablePageBreak::Cell
    {
        return None;
    }
    let plan = crate::gso::b20_plan(para, index, Some(anchor))?;
    let grid_width: f32 = table_col_widths(table, 1, avail_width).iter().sum();
    let nested = anchor.nested();
    let height = measured_table_height(doc, store, page, table, avail_width, Some(&nested), notes);
    let (gx, gy) = crate::gso::resolve_float_origin(&plan.pos, (grid_width, height), &plan.frames);
    let (body_left, body_top, body_width, body_height) = plan.frames.body;
    let body_bottom = body_top + body_height;
    let room = body_bottom - gy;
    let kind = if room >= 20.5 - 0.01 {
        (height - room <= body_height + 0.01).then_some(CrossingKind::Split)
    } else if (0.0..=10.4 + 0.01).contains(&room) {
        (height <= body_height + 0.01).then_some(CrossingKind::Whole)
    } else {
        None
    }?;
    Some(CrossingPlan {
        kind,
        origin: (gx, gy),
        // X1-X8: the piece keeps its horizontal offset from the column edge (right column 309.0,
        // piece 319.0) but starts at the body top, without the vertical offset (99.0).
        rest: (
            body_left + body_width - plan.frames.column.1 + (gx - plan.frames.column.0),
            body_top,
        ),
        body_bottom,
        layer: plan.layer,
    })
}

/// Lays out a #738 crossing table: the piece on the anchor page goes to `page`, and the
/// continuation waits in `ctx.layers` for the next page. The pieces come from the CELL fragment
/// planner run on scratch pages (`TableSplitCtx::detached`) with a forked recorder, whose cell
/// and cell-paragraph spans [`SegmentRecorder::absorb`] takes back. A plan the planner does not
/// cut into exactly two pieces, or whose first piece does not reach the body bottom (D2), returns
/// false and places nothing, so the section keeps the fallback.
#[allow(clippy::too_many_arguments)]
fn place_b23_crossing<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &Table,
    plan: &CrossingPlan,
    avail_width: f32,
    ctx: &mut TableSplitCtx<'_, 's>,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    notes: &'s [Note<'s>],
) -> bool {
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    let mut fork = rec.fork();
    let (first, rest) = match plan.kind {
        CrossingKind::Whole => {
            let (bottom, _, _, _, _) = layout_table(
                doc,
                store,
                &mut scratch,
                table,
                plan.rest.0,
                plan.rest.1,
                avail_width,
                None,
                None,
                None,
                warnings,
                &mut fork,
                false,
                notes,
                &mut Vec::new(),
                &[],
                None,
                None,
            );
            // Drawing without the source anchor can grow the cell beyond its
            // preflight height. Validate the geometry we actually carry.
            if !bottom.is_finite() || bottom > plan.body_bottom + 0.01 {
                return false;
            }
            (None, scratch.items)
        }
        CrossingKind::Split => {
            let mut pieces = Vec::new();
            let mut page_notes = Vec::new();
            let mut note_pages = Vec::new();
            let (mut prev_v_pos, mut paras_on_page, mut col_band) = (-1, 0, 0);
            let mut has_flow = false;
            let mut layers = PageLayers::default();
            let mut scratch_ctx = TableSplitCtx {
                pages: &mut pieces,
                page_numbers: &mut *ctx.page_numbers,
                furniture: ctx.furniture,
                page_notes: &mut page_notes,
                body_top: plan.rest.1,
                body_bottom: plan.body_bottom,
                body_left: ctx.body_left,
                body_width: ctx.body_width,
                notes_width: ctx.notes_width,
                note_pages: &mut note_pages,
                page_dims: ctx.page_dims,
                prev_v_pos: &mut prev_v_pos,
                paras_on_page: &mut paras_on_page,
                col_band: &mut col_band,
                has_flow: &mut has_flow,
                layers: &mut layers,
                bg_slice: None,
                line_moved: false,
                detached: true,
                cut_bottoms: Vec::new(),
            };
            let (_, split, _, whole, _) = layout_table(
                doc,
                store,
                &mut scratch,
                table,
                plan.origin.0,
                plan.origin.1,
                avail_width,
                None,
                None,
                Some(&mut scratch_ctx),
                warnings,
                &mut fork,
                false,
                notes,
                &mut Vec::new(),
                &[],
                None,
                None,
            );
            // D2: the measured first piece ends at the body bottom (X2 755.5, X8 755.5).
            // The planner's cut, not the drawn decoration, so a table without fill or border is
            // checked the same way.
            let reaches_bottom = scratch_ctx
                .cut_bottoms
                .first()
                .is_some_and(|&cut| cut >= plan.body_bottom - 0.5);
            if !split || whole || pieces.len() != 1 || !reaches_bottom {
                return false;
            }
            let dx = plan.rest.0 - plan.origin.0;
            let rest = scratch
                .items
                .into_iter()
                .map(|item| translate_item(item, dx, 0.0))
                .collect();
            (Some(pieces.remove(0).items), rest)
        }
    };
    let rest: Vec<Item> = rest;
    let draws = !rest.is_empty();
    let offset = page.items.len();
    let placed = first.as_ref().map(|items| (offset, items.len()));
    let rest_page = usize::from(placed.is_some());
    let carried = rec.absorb(fork, placed, (rest_page, rest.len()));
    if let Some(items) = first {
        page.items.extend(items);
    }
    ctx.layers.carry.push((
        plan.layer,
        LayerEntry {
            items: rest,
            flow: false,
            owner: rec.current_owner(),
            carried,
            // A continuation that draws nothing (a blank rest without fill or border) has no order.
            unmeasured: draws,
        },
    ));
    true
}

/// The anchor a flowing top-level table gives its cells (phase B, row Q7), decided once before
/// layout so its measure and draw passes agree. Only a table that will be one fragment at its
/// flow position gets it: no notes of its own (they change the first fragment's bottom), no
/// equation cells (their remeasure depends on pagination), and a measured grid, laid out with the
/// anchor, that fits above the body bottom less the page's notes. A table that would split or
/// move to another page passes `None`, so its nested objects keep main in both passes.
#[allow(clippy::too_many_arguments)]
fn flow_table_cell_anchor<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    control: &Control,
    table: &Table,
    (y, avail_width, inline_line): (f32, f32, Option<(f32, f32)>),
    anchor: &crate::gso::AnchorCtx,
    ctx: &TableSplitCtx<'_, 's>,
    notes: &'s [Note<'s>],
) -> Option<crate::gso::AnchorCtx> {
    if footnote::object_footnotes(notes, control).next().is_some()
        || table.cells.iter().any(|cell| {
            cell.paragraphs
                .iter()
                .any(crate::shape::has_unsized_inline_equation)
        })
    {
        return None;
    }
    let nested = anchor.nested();
    let height = measured_table_height(doc, store, page, table, avail_width, Some(&nested), notes);
    let treat_as_char = table.placement.as_ref().is_some_and(|p| p.treat_as_char);
    let fit = inline_line
        .filter(|_| treat_as_char)
        .map_or(height, |(line, spacing)| (height + spacing).max(line));
    let earlier = page_notes_reservation_height(
        doc,
        store,
        page,
        ctx.page_notes,
        ctx.body_left,
        ctx.notes_width,
    );
    let bottom = (ctx.body_bottom - combined_page_note_reserve(earlier, 0.0)).max(ctx.body_top);
    let fits = if treat_as_char {
        !exceeds_in_units(y + fit, bottom)
    } else {
        y + fit <= bottom
    };
    fits.then_some(nested)
}

/// Whether `value` is greater than `limit`, both in pt, counted in whole HWPUNIT. Cache synthesis
/// decides in HWPUNIT whether the line of an inline table fits the page, and sums in `f32` can put
/// a line that ends exactly at the limit just past it (#987).
fn exceeds_in_units(value: f32, limit: f32) -> bool {
    (value * 100.0).round() > (limit * 100.0).round()
}

/// Whether the table sits in its line like a character.
fn is_inline(table: &Table) -> bool {
    table.placement.as_ref().is_some_and(|p| p.treat_as_char)
}

/// The sum of the heights of a table's rows, in pt. For an inline table the sum is made in `f64`:
/// on a tall page the rounding of many equal rows in `f32` adds up to more than half a HWPUNIT,
/// which [`exceeds_in_units`] would count (#987). A floating table keeps the `f32` sum its own fit
/// tests were made with.
fn rows_height(rows: &[f32], inline: bool) -> f32 {
    if inline {
        rows.iter().copied().map(f64::from).sum::<f64>() as f32
    } else {
        rows.iter().sum()
    }
}

/// The top of every row below the table's top, and the bottom of the last one, summed as
/// [`rows_height`] sums them.
fn row_tops(rows: &[f32], inline: bool) -> Vec<f32> {
    if !inline {
        return prefix_sums(rows, 0.0);
    }
    let mut sum = 0.0_f64;
    std::iter::once(0.0)
        .chain(rows.iter().map(|&height| {
            sum += f64::from(height);
            sum as f32
        }))
        .collect()
}

/// Whether the paragraph before `index` moves the next line down, by its line spacing or the space
/// between the two. After one that does not (fixed line spacing 0, whatever it holds) two lines
/// share a page at `v_pos` 0 (#987). Flowing columns do not ask: there a picture or chart moves the
/// next line by its own height.
fn follows_an_advance(doc: &Document, section: &Section, index: usize) -> bool {
    let Some(before) = index.checked_sub(1).map(|i| &section.paragraphs[i]) else {
        return false;
    };
    let advance = crate::lineseg::inline_table_line_advance(doc, before)
        .unwrap_or_else(|| crate::lineseg::paragraph_metrics(doc, before).advance);
    advance > 0
        || para_geometry(doc, before).spacing_bottom > 0.0
        || para_geometry(doc, &section.paragraphs[index]).spacing_top > 0.0
}

/// The page origin (left, top) in pt of a floating text box, shape or equation that takes the
/// B20 placement (rules B20 and B23, #633; design-150 A3). A bottom caption joins the aligned
/// extent as it does for pictures (round 5 R5-2, text boxes; `gso::b20_plan` keeps main for
/// any other kind that would need it). Horizontally only the object width counts.
fn b20_object_origin(
    plan: &crate::gso::B20Plan,
    size: (f32, f32),
    caption: Option<&CaptionBlock<'_>>,
) -> (f32, f32) {
    let extent = caption
        .filter(|c| {
            c.caption.side == CaptionSide::Bottom && crate::gso::uses_vertical_extent(&plan.pos)
        })
        .map_or(0.0, |c| c.caption.gap as f32 / 100.0 + c.height);
    crate::gso::resolve_float_origin(&plan.pos, (size.0, size.1 + extent), &plan.frames)
}

/// Places a floating picture that takes the B20 placement (rule B20, #633): at its relation
/// frame plus its alignment and its own offsets, queued in its paint layer, and outside the
/// flow, so neither the picture nor its caption moves the cursor or the paragraph bottom
/// (design rows P1-P7, P11, P13, F1). A BOTTOM caption joins the box that is aligned (round-2
/// probe `floats2.hwpx` page 14: a PAGE BOTTOM picture with a BOTTOM caption ends the caption,
/// not the picture, at the aligned edge); horizontally only the picture width counts.
/// Returns whether the caption drew anything, or `None` when the display budget stops layout, as
/// main's picture arm does.
#[allow(clippy::too_many_arguments)]
fn place_b20_picture(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    pic: &hwp_model::Picture,
    bytes: &[u8],
    plan: &crate::gso::B20Plan,
    // The page's paint layers for a top-level body picture. A nested picture (phase B, row Q7)
    // has none: it is drawn where its cell or text box draws, in document order.
    layers: Option<&mut PageLayers>,
    warnings: &mut RenderIssueAccumulator,
    rec: &SegmentRecorder,
) -> Option<bool> {
    let (w, h) = (pic.width.to_pt() as f32, pic.height.to_pt() as f32);
    // The picture's own items come before its bottom caption's, as in main's picture arm, so
    // a nearly exhausted display-item budget drops the caption, not the picture. Bottom and
    // center alignment need the caption height first, so the caption is measured on a scratch
    // accumulator (its budget and warnings are discarded) and laid out for real after the
    // picture is drawn. The measuring pass runs only when the alignment uses the extent, and
    // it is held to the display items the live budget still allows, so it never lays out more
    // than the live caption could.
    let measured_caption = pic
        .caption
        .as_ref()
        .filter(|_| crate::gso::uses_vertical_extent(&plan.pos));
    // The image takes one of the remaining items first, so the measure gets the rest.
    let allowance = warnings
        .remaining_display_items()
        .map(|remaining| remaining.saturating_sub(1));
    let caption_height = measured_caption.map_or(0.0, |cap| {
        measure_caption_height(doc, store, page, cap, w, allowance).0
    });
    let (x, y) = crate::gso::resolve_float_origin(&plan.pos, (w, h + caption_height), &plan.frames);
    if pic.effect_flags != 0 {
        warnings.push(
            RenderIssueCode::PictureEffectsUnsupported,
            format!("flags={:#010x}", pic.effect_flags),
        );
    }
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    // The same drawing as main's picture arm, at the resolved origin.
    let untransformed = pic.flip == 0
        && pic.rotation.unwrap_or(0.0) == 0.0
        && pic.brightness == 0
        && pic.contrast == 0;
    let wmf_handled = untransformed
        && crate::wmf::is_wmf(bytes)
        && crate::wmf::draw_wmf(bytes, x, y, w, h, pic.crop, &mut scratch, store, warnings)
            != crate::wmf::WmfOutcome::Fallback;
    if !wmf_handled {
        if !warnings.charge_display_items(1) {
            return None;
        }
        scratch.items.push(Item::Image {
            x,
            y,
            w,
            h,
            data: warnings.cached_binary(bytes),
            crop: pic.crop,
            flip: pic.flip,
            rotation_deg: pic.rotation.unwrap_or(0.0),
            brightness: pic.brightness,
            contrast: pic.contrast,
        });
    }
    let drawn = scratch.items.len();
    if let Some(cap) = pic.caption.as_ref() {
        let wrap = caption_wrap_pt(cap, w);
        let (items, ch) = layout_caption_items(doc, store, page, cap, wrap, warnings);
        place_caption_items(&mut scratch, items, ch, cap, (x, y, w, h), wrap);
    }
    let captioned = scratch.items.len() > drawn;
    // A picture that drew nothing (an empty WMF) queues nothing, so it cannot reorder the page.
    if !scratch.items.is_empty() {
        match layers {
            Some(layers) => layers.push(plan.layer, scratch.items, rec.current_owner(), captioned),
            None => page.items.extend(scratch.items),
        }
    }
    Some(captioned)
}

/// Lay out paragraph-attached block objects (tables/images), returning the updated content bottom.
#[allow(clippy::too_many_arguments)]
fn layout_para_objects<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    para: &Paragraph,
    x: f32,
    anchor_top: f32,
    content_bottom: f32,
    avail_width: f32,
    // The page-absolute origin of the *enclosing* shape, when this call lays out a
    // paragraph reached recursively (via `layout_box_para_iter`, e.g. a text box's own
    // nested paragraph_lists). A non-anchored `Generic` control's own stored `gso_shapes`
    // x/y is page-absolute at the top level but relative to this origin when nested one
    // level deeper (issue #255 / GG-26; `ContainerBox`'s own doc comment: "a container's
    // child shapes are relative to the container's own origin",
    // `crates/hwp-model/src/control.rs`). Top-level call sites pass `(0.0, 0.0)`, a no-op.
    nested_origin: (f32, f32),
    // Only a cacheless body paragraph requests the B11 grid measurement.
    // Cached bands use saved geometry and nested lists have no B11 evidence (#410).
    // The second value is the line of [`crate::lineseg::grown_inline_table_line`], in pt.
    mut b11_growth: Option<(&mut f32, Option<f32>)>,
    // Rules B20 and B23 (#633): the paragraph's resolved anchor. The two top-level body calls pass
    // it, and the cells and text-box text of such a paragraph receive it with `nested` set
    // (phase B, row Q7). Headers, footers, notes and captions pass `None`. Design row F2 is
    // decided here, once, before any object is placed.
    anchor: Option<&crate::gso::AnchorCtx>,
    mut split: Option<&mut TableSplitCtx<'_, 's>>,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    measure_equations: bool,
    notes: &'s [Note<'s>],
    inline_table_index: Option<usize>,
    // Rule B25 (#890) applies: an inline table's grid is aligned over the band its anchor leaves.
    // Measured in the body and in a table cell; every other carrier keeps the previous position.
    band_carrier: BandCarrier,
    // The available body height when measuring a group on a scratch page.
    // Only the live pass can split pages, emit table rows or change switch policy.
    keep_height: Option<f32>,
) -> (f32, bool, bool, f32) {
    let mut anchor = anchor;
    // Rule B23 (#633): each floating table's resolved origin, decided once before any object is
    // placed from its measured grid (Q9: a grid past the body bottom keeps main). Design row F2
    // then counts a table that fails that fit as not capable, so a B20 object before it keeps
    // main with it (`gso::mixed_after_b20`).
    let mut b23_origins: Vec<Option<(f32, f32)>> = Vec::new();
    let mut crossings: Vec<Option<CrossingPlan>> = Vec::new();
    if let Some(a) = anchor {
        b23_origins = para
            .controls
            .iter()
            .enumerate()
            .map(|(index, control)| match control {
                Control::Table(table)
                    if crate::gso::b23_table_candidate(para, index, a.scope()) =>
                {
                    b23_table_origin(doc, store, page, para, index, table, avail_width, a, notes)
                }
                _ => None,
            })
            .collect();
        // #738 D1/D2: a switched-body table that crosses the body bottom splits or moves to the
        // next page's right column, in the configuration the probe measured.
        if split.is_some() {
            crossings = para
                .controls
                .iter()
                .enumerate()
                .map(|(index, control)| match control {
                    // Notes (footnotes or endnotes) inside a crossing table are not measured, so
                    // it keeps the fallback.
                    Control::Table(table)
                        if crate::gso::b23_table_candidate(para, index, a.scope())
                            && b23_origins[index].is_none()
                            && !footnote::object_has_notes(notes, control) =>
                    {
                        b23_crossing_plan(
                            doc,
                            store,
                            page,
                            para,
                            index,
                            table,
                            avail_width,
                            a,
                            notes,
                        )
                    }
                    _ => None,
                })
                .collect();
        }
        let unplaced = |index: usize| {
            crate::gso::b23_table_candidate(para, index, a.scope())
                && b23_origins[index].is_none()
                && crossings.get(index).copied().flatten().is_none()
        };
        // #730 Q9-2C-2/3 and #738: any other crossing (the D2 band, D3, other shapes) is not
        // modelled; the section keeps the fallback instead (a second layout pass,
        // `layout_document_inner`).
        if keep_height.is_none()
            && a.switched_body
            && !a.nested
            && (0..para.controls.len()).any(unplaced)
        {
            store.switch_table_unfit = true;
        }
        if crate::gso::mixed_after_b20(para, a.scope(), unplaced) {
            anchor = None;
        }
    }
    let mut bottom = content_bottom;
    let mut object_y = anchor_top;
    // After a split, the returned cursor is relative to the final page.
    let mut page_split = false;
    // The split was a whole table moved to the next page as one fragment (no rows divided).
    let mut moved_whole = false;
    let mut equation_row_growth = 0.0f32;

    for (control_index, control) in para.controls.iter().enumerate() {
        // #723: an attached object already placed on this page belongs to the paragraph's open
        // background fragment, so a later table's page break closes the fragment below it. The
        // object flow cursor is that extent; `bottom` cannot serve, because it starts at
        // `content_bottom`, which already holds the paragraph's space-after.
        if object_y > anchor_top
            && let Some(slice) = split.as_deref_mut().and_then(|ctx| ctx.bg_slice.as_mut())
        {
            slice.bottom = slice.bottom.max(object_y);
        }
        // Design row P18: once a table split or moved to another page, the anchor no longer
        // describes the page later objects land on, so they keep main's placement.
        if page_split || moved_whole {
            anchor = None;
        }
        // A B20 anchor is the paragraph's entry, which its first line may have left.
        rec.object_column(
            || match control {
                Control::Table(_) => {
                    anchor.is_some()
                        && (b23_origins.get(control_index).copied().flatten().is_some()
                            || crossings.get(control_index).copied().flatten().is_some())
                }
                _ => crate::gso::b20_plan(para, control_index, anchor).is_some(),
            },
            page,
        );
        if let Some(ctx) = split.as_deref_mut()
            && matches!(control, Control::Generic(g) if footnote::is_text_box(g))
        {
            ctx.page_notes
                .extend(footnote::object_footnotes(notes, control));
        }
        match control {
            // A bookmark is an invisible point marker by design (GG-25): it never reaches a
            // display item, so it is recorded directly instead of as a span (D-08a).
            Control::Generic(generic) if generic.ctrl_id == *b"bokm" => {
                rec.bookmark(control_index, generic, para);
            }
            Control::Table(_) if inline_table_index == Some(control_index) => {}
            Control::Table(table) => {
                let mut first_page_notes = Vec::new();
                let mut final_page_notes = Vec::new();
                if split.is_some() {
                    // The only measured continuation rule is a floating, CELL-splittable
                    // single row. Unmeasured tables use their first emitted fragment.
                    let defer = table.rows == 1
                        && table.page_break_policy() == hwp_model::TablePageBreak::Cell
                        && table.placement.as_ref().is_some_and(|p| !p.treat_as_char);
                    let queue = if defer {
                        &mut final_page_notes
                    } else {
                        &mut first_page_notes
                    };
                    queue.extend(footnote::object_footnotes(notes, control));
                }
                rec.begin_table(control_index, table, page);
                // Measure a top caption before table planning so every fragment
                // reserves the correct first-fragment offset. The table emitter
                // places it after any page break selected by the planner.
                let mut top_caption: Option<CaptionPrelude> = None;
                if let Some(cap) = &table.caption
                    && cap.side == CaptionSide::Top
                {
                    let wrap = caption_wrap_pt(cap, avail_width);
                    let (items, h) = layout_caption_items(doc, store, page, cap, wrap, warnings);
                    let gap = cap.gap as f32 / 100.0;
                    top_caption = Some(CaptionPrelude {
                        items,
                        height: h,
                        gap,
                    });
                    object_y += h + gap;
                }
                let (margin_dx, margin_dy) = floating_table_margin_shift(
                    table,
                    split.is_some() || keep_height.is_some(),
                    doc.header
                        .para_shapes
                        .get(para.para_shape.0 as usize)
                        .map_or(0.0, |shape| shape.margin_left as f32 / 200.0),
                );
                // Paper guard (B16, #659): Hancom draws the shifted grid past the column's right
                // edge (probe d1/d2 right edges 535.75/564.05 against a 510.24 body edge, the same
                // with flowWithText and allowOverlap 0 or 1), so only a grid that would cross the
                // paper's right edge fails closed. That limit is a guard, not a measured rule: no
                // probe reached it. The width is the one `layout_table` draws (every row's cells,
                // derived widths).
                let cols = table.cols.max(1) as usize;
                let grid_width: f32 = table_col_widths(table, cols, avail_width).iter().sum();
                let limit = page.width_pt - x;
                // The paper guard is a B16 fail-closed rule for floating tables only. Hancom keeps
                // an inline table's full left margin past the paper edge (B18, #670: probe
                // `issue-670/inline-table-wide.hwpx` row G cell text 180.24 = 85.08 + 90 + 5.10).
                let inline = inline_table_left_margin(table).is_some();
                let (margin_dx, margin_dy) = if !inline && grid_width + margin_dx > limit + 0.01 {
                    (0.0, 0.0)
                } else {
                    (margin_dx, margin_dy)
                };
                // Rule B25 (#890): the grid is aligned over the band the anchor leaves, so the
                // paragraph's own margins shift it and its alignment decides where in the band it
                // sits. `margin_dx` already carries the table's left outer margin.
                let align_dx = if inline {
                    inline_table_band_shift(doc, para, table, avail_width, grid_width, band_carrier)
                } else {
                    0.0
                };
                let margin_dx = margin_dx + align_dx;
                // Rule B14 lays the table out at the shifted origin, so pagination fits the
                // grid where it is painted and the flow cursor clears it: following content
                // never overlaps the shifted grid and the grid never crosses the body bottom.
                // On the Hancom probe this moves the next paragraph toward Hancom's, not away
                // (case0 MARKER 159.97 -> 168.47 pt, Hancom 193.34; #655).
                // Rule B23 (#633; design-150 A4): a floating table outside B14/B16 lays out at
                // its resolved origin and takes no flow (round 4 Q4 BEHIND, round 5 R5-1
                // IN_FRONT). Only a grid whose measured height ends inside the anchor page's body
                // is placed here (`b23_table_origin`, decided before the paragraph's objects),
                // without pagination. Measured switched-body crossings use #738 below. Other
                // crossings keep the previous layout.
                let b20_origin = anchor.and(b23_origins.get(control_index).copied().flatten());
                // #738 D1/D2: the measured crossing continuation. A second continuation for the
                // same next page is not measured (D4: the probe's X5 never emitted its second
                // table), so it keeps the fallback. Crossings on different pages are measured
                // (X1-X8 share one section).
                if let Some(cross) = anchor.and(crossings.get(control_index).copied().flatten())
                    && let Some(ctx) = split.as_deref_mut()
                {
                    if !ctx.layers.carry.is_empty()
                        || !place_b23_crossing(
                            doc,
                            store,
                            page,
                            table,
                            &cross,
                            avail_width,
                            ctx,
                            warnings,
                            rec,
                            notes,
                        )
                    {
                        store.switch_table_unfit = true;
                    }
                    ctx.page_notes.append(&mut first_page_notes);
                    ctx.page_notes.append(&mut final_page_notes);
                    rec.end_segment(page);
                    continue;
                }
                // #730: an admitted switched-body table that does not take B23 here (its anchor
                // was dropped by a boundary or the cacheless split, F2 cleared it, or it fails
                // the body-bottom fit) would flow through the two-column body, which is not
                // measured, so the section keeps the fallback.
                if keep_height.is_none()
                    && b20_origin.is_none()
                    && store.switched_top_para == Some(std::ptr::from_ref(para) as usize)
                    && crate::gso::b20_switch_object(control)
                {
                    store.switch_table_unfit = true;
                }
                let (table_x, table_y) =
                    b20_origin.unwrap_or((x + margin_dx, object_y + margin_dy));
                let measure_table_equations = measure_equations
                    && (split.is_some() || keep_height.is_some())
                    && b20_origin.is_none();
                let stored_line = b11_growth
                    .is_some()
                    .then(|| crate::lineseg::inline_table_line_height(para))
                    .flatten()
                    .map(|h| h as f32 / 100.0);
                let grown_line = b11_growth.as_ref().and_then(|(_, line)| *line);
                // A measured line holds the cell spacing already.
                let inline_line = match (grown_line, stored_line) {
                    (Some(line), _) => Some((line, 0.0)),
                    (None, Some(line)) => Some((line, inline_grid_spacing(table).unwrap_or(0.0))),
                    (None, None) => None,
                };
                // Phase B (row Q7): the one decision both cell passes use.
                let cell_anchor = match (anchor, b20_origin, split.as_deref()) {
                    (None, _, _) => None,
                    (Some(a), Some(_), _) | (Some(a), None, None) => Some(a.nested()),
                    (Some(a), None, Some(ctx)) => flow_table_cell_anchor(
                        doc,
                        store,
                        page,
                        control,
                        table,
                        (table_y, avail_width, inline_line),
                        a,
                        ctx,
                        notes,
                    ),
                };
                let (end, table_split, final_fragment_top, whole, grew) = layout_table(
                    doc,
                    store,
                    page,
                    table,
                    table_x,
                    table_y,
                    avail_width,
                    top_caption,
                    inline_line,
                    if b20_origin.is_some() {
                        None
                    } else {
                        split.as_deref_mut()
                    },
                    warnings,
                    rec,
                    measure_table_equations,
                    notes,
                    &mut first_page_notes,
                    &final_page_notes,
                    cell_anchor.as_ref(),
                    keep_height,
                );
                // Measure before merging the grid with the empty text line's
                // cursor, which already includes paragraph spacing. A table
                // moved whole uses its origin on the destination page.
                if let (Some((growth, _)), Some(block)) = (b11_growth.as_mut(), stored_line)
                    && (!table_split || whole)
                {
                    // The painted rows can wrap differently from the measured ones, so a measured
                    // line gives the growth by itself (#969).
                    **growth = match grown_line {
                        Some(line) => line - block,
                        None => inline_grid_growth(table, final_fragment_top + block, end),
                    };
                }
                equation_row_growth += grew;
                if let Some(ctx) = split.as_deref_mut() {
                    // Keep notes from clipped or omitted anchors. If no fragment consumed
                    // the first-page queue, the current page is the deterministic fallback.
                    ctx.page_notes.append(&mut first_page_notes);
                    ctx.page_notes.append(&mut final_page_notes);
                }
                rec.end_segment(page);
                if b20_origin.is_some() {
                    // The table's notes are queued above; the flow cursor stays where it was.
                    continue;
                }
                if table_split {
                    // After a split, the cursor uses the new page's coordinates, not the previous
                    // page's bottom; doing so would create a blank page.
                    bottom = end;
                    page_split = true;
                    moved_whole = whole;
                } else {
                    bottom = bottom.max(end);
                }
                object_y = end; // Stack multiple objects in one paragraph vertically.
                // Use available width as the table-width approximation; it only
                // affects the horizontal position of left/right captions.
                if let Some(cap) = &table.caption {
                    let wrap = caption_wrap_pt(cap, avail_width);
                    if cap.side != CaptionSide::Top {
                        let (items, h) =
                            layout_caption_items(doc, store, page, cap, wrap, warnings);
                        // A side caption follows the grid's shifted x.
                        let obj = (
                            x + margin_dx,
                            final_fragment_top,
                            avail_width,
                            end - final_fragment_top,
                        );
                        if let Some(cap_bottom) =
                            place_caption_items(page, items, h, cap, obj, wrap)
                        {
                            bottom = bottom.max(cap_bottom);
                            object_y = cap_bottom;
                        }
                    }
                }
            }
            Control::Picture(_)
                if band_carrier == BandCarrier::Furniture
                    && furniture_picture(doc, control, (0.0, 0.0), (0.0, 0.0, 0.0, 0.0))
                        .is_some() => {}
            Control::Picture(pic) => {
                let (w, h) = (pic.width.to_pt() as f32, pic.height.to_pt() as f32);
                if w <= 0.0 || h <= 0.0 {
                    warnings.push(RenderIssueCode::ImageSizeMissingOmitted, b"picture");
                    continue;
                }
                match doc.resolve_bin(&pic.bin_ref) {
                    Some(bytes)
                        if let Some(plan) = crate::gso::b20_plan(para, control_index, anchor) =>
                    {
                        if keep_height.is_some() {
                            // This paint layer consumes no flow height.
                            continue;
                        }
                        let layers = split.as_deref_mut().map(|ctx| &mut *ctx.layers);
                        let placed = place_b20_picture(
                            doc, store, page, pic, bytes, &plan, layers, warnings, rec,
                        );
                        if placed.is_none() {
                            return (bottom, page_split, moved_whole, equation_row_growth);
                        }
                    }
                    Some(bytes) => {
                        // Picture effects from tables 108-116 are reported but not yet rendered.
                        if pic.effect_flags != 0 {
                            warnings.push(
                                RenderIssueCode::PictureEffectsUnsupported,
                                format!("flags={:#010x}", pic.effect_flags),
                            );
                        }
                        // Reserve space above the picture for a top caption.
                        let mut img_y = object_y;
                        let mut top_caption: Option<(Vec<Item>, f32)> = None;
                        if let Some(cap) = &pic.caption
                            && cap.side == CaptionSide::Top
                        {
                            let wrap = caption_wrap_pt(cap, w);
                            let (items, ch) =
                                layout_caption_items(doc, store, page, cap, wrap, warnings);
                            top_caption = Some((items, ch));
                            img_y += ch + cap.gap as f32 / 100.0;
                        }
                        // Lay out WMF vectors here only without transforms (flip/rotation/brightness/contrast).
                        // Transformed images retain the existing raster path
                        // (Item::Image -> backend decode). WMF intersects cropping with its own window;
                        // the corpus uses full-extent crops throughout.
                        // File extensions are ignored; byte sniffing is authoritative.
                        // Sniffing examines about 20 bytes, so a separate fast path
                        // adds no benefit. Placeholder already emits a magenta rectangle and
                        // a typed issue from wmf; Fallback emits nothing,
                        // so it returns to the raster path.
                        if keep_height.is_none() {
                            let untransformed = pic.flip == 0
                                && pic.rotation.unwrap_or(0.0) == 0.0
                                && pic.brightness == 0
                                && pic.contrast == 0;
                            let wmf_handled = untransformed
                                && crate::wmf::is_wmf(bytes)
                                && crate::wmf::draw_wmf(
                                    bytes, x, img_y, w, h, pic.crop, page, store, warnings,
                                ) != crate::wmf::WmfOutcome::Fallback;
                            if !wmf_handled {
                                if !warnings.charge_display_items(1) {
                                    return (bottom, page_split, moved_whole, equation_row_growth);
                                }
                                page.items.push(Item::Image {
                                    x,
                                    y: img_y,
                                    w,
                                    h,
                                    data: warnings.cached_binary(bytes),
                                    crop: pic.crop,
                                    flip: pic.flip,
                                    rotation_deg: pic.rotation.unwrap_or(0.0),
                                    brightness: pic.brightness,
                                    contrast: pic.contrast,
                                });
                            }
                        }
                        bottom = bottom.max(img_y + h);
                        object_y = img_y + h;
                        // Place the caption; bottom is the default side.
                        if let Some(cap) = &pic.caption {
                            let wrap = caption_wrap_pt(cap, w);
                            if cap.side == CaptionSide::Top {
                                if let Some((items, ch)) = top_caption {
                                    place_caption_items(
                                        page,
                                        items,
                                        ch,
                                        cap,
                                        (x, img_y, w, 0.0),
                                        wrap,
                                    );
                                }
                            } else {
                                let (items, ch) =
                                    layout_caption_items(doc, store, page, cap, wrap, warnings);
                                let obj = (x, img_y, w, h);
                                if let Some(cap_bottom) =
                                    place_caption_items(page, items, ch, cap, obj, wrap)
                                {
                                    bottom = bottom.max(cap_bottom);
                                    object_y = cap_bottom;
                                }
                            }
                        }
                    }
                    None => warnings.push(
                        RenderIssueCode::ImageDataMissingOmitted,
                        format!("{:?}", pic.bin_ref),
                    ),
                }
            }
            // Text box: lay out the GSO's paragraph lists inside its frame.
            Control::Generic(g) if g.ctrl_id == *b"gso " && !g.paragraph_lists.is_empty() => {
                let Some(b) = crate::gso::parse_gso_box(&g.data) else {
                    warnings.push(RenderIssueCode::TextBoxGeometryInvalidOmitted, b"gso");
                    rec.unlaid(control_index, g, page);
                    continue;
                };
                let bw = (b.width as f32 / 100.0).max(8.0);
                let bh = b.height as f32 / 100.0;
                let caption =
                    prepare_caption_block(doc, store, page, g.caption.as_ref(), bw, warnings);
                let inline = b.treat_as_char();
                let top_offset = if inline {
                    inline_top_caption_offset(caption.as_ref())
                } else {
                    0.0
                };
                // Split linked text boxes at internal v_pos resets. Column zero
                // uses this box; later columns use continuation boxes when known.
                let flat: Vec<&Paragraph> = g
                    .paragraph_lists
                    .iter()
                    .flat_map(|l| l.paragraphs.iter())
                    .collect();
                let columns = split_columns(&flat);
                // Rule B23 (#633): a floating box resolves its relation frame and alignment.
                // Linked boxes keep main (no Hancom-authored link was measured).
                let b20 = if inline || columns.len() > 1 {
                    None
                } else {
                    crate::gso::b20_plan(para, control_index, anchor).map(|plan| {
                        b20_object_origin(&plan, (b.width as f32 / 100.0, bh), caption.as_ref())
                    })
                };
                // Inline objects use the flow cursor; floating objects retain
                // their PAPER/PAGE-relative coordinates unless rule B23 places them.
                let (bx, by, inline) = if b.treat_as_char() {
                    (x, object_y + top_offset, true)
                } else if let Some((left, top)) = b20 {
                    (left, top, false)
                } else {
                    (
                        b.horz_offset as f32 / 100.0,
                        b.vert_offset as f32 / 100.0,
                        false,
                    )
                };

                // Draw the text-box frame/background before its text.
                let frame_origin = if inline || b20.is_some() {
                    (bx as f64 * 100.0, by as f64 * 100.0)
                } else {
                    (b.horz_offset as f64, b.vert_offset as f64)
                };
                crate::shape_draw::draw_gso_shapes(g, frame_origin, doc, page, warnings);
                let cont = if columns.len() > 1 && !inline {
                    continuation_columns(para, &b)
                } else {
                    Vec::new()
                };

                let mut max_bottom = by;
                let mut box_list_state = crate::list::ListState::default();
                // Rule B19: the text lays out inside the box minus the list header's text margins.
                let margins = g
                    .paragraph_lists
                    .first()
                    .and_then(|l| hwp5_text_box_margins(&l.header_data));
                let (tdx, tw) = text_box_inset(margins, bw);
                let tdy = text_box_top(margins);
                for (k, range) in columns.iter().enumerate() {
                    let (cx, cy) = if k == 0 {
                        (bx + tdx, by)
                    } else if let Some(&o) = cont.get(k - 1) {
                        (o.0 + tdx, o.1)
                    } else {
                        (bx + tdx + k as f32 * (bw + COL_GAP_PT), by)
                    };
                    let inner = layout_box_para_iter(
                        doc,
                        store,
                        page,
                        flat[range.clone()]
                            .iter()
                            .map(|para| (*para, BoxParaSelection::All)),
                        cx,
                        cy + tdy,
                        tw,
                        warnings,
                        Some(&mut box_list_state),
                        None,
                        0,
                        None,
                        // The envelope numbers a drawing object's text `[para, control, n]`
                        // across all of its lists, so a column continues where the one before
                        // it stopped.
                        Some(&mut *rec),
                        Some((control_index, range.start)),
                        if columns.len() == 1 && crate::shape_draw::native_rectangle_text_box(g) {
                            BoxTextKind::TextBox
                        } else {
                            BoxTextKind::Other
                        },
                        measure_equations,
                        None,
                        notes,
                        anchor.map(|a| a.nested()).as_ref(),
                    );
                    max_bottom = max_bottom.max(inner);
                }

                let used = (max_bottom - by).max(bh);
                let mut flow_end = by + used;
                if let Some(caption) = caption {
                    flow_end = flow_end.max(place_caption_block(page, caption, (bx, by, bw, used)));
                }
                if inline {
                    bottom = bottom.max(flow_end);
                    object_y = flow_end;
                }
            }
            // Text-free HWP5 GSO shape.
            Control::Generic(g)
                if g.ctrl_id == *b"gso "
                    && g.paragraph_lists.is_empty()
                    && crate::shape_draw::has_shape(&g.raw_children) =>
            {
                let Some(b) = crate::gso::parse_gso_box(&g.data) else {
                    continue;
                };
                let bw = (b.width as f32 / 100.0).max(8.0);
                let bh = (b.height as f32 / 100.0).max(0.0);
                let caption =
                    prepare_caption_block(doc, store, page, g.caption.as_ref(), bw, warnings);
                let inline = b.treat_as_char();
                let top_offset = if inline {
                    inline_top_caption_offset(caption.as_ref())
                } else {
                    0.0
                };
                // Rule B23 (#633): a floating shape resolves its relation frame and alignment.
                let b20 = (!inline)
                    .then(|| crate::gso::b20_plan(para, control_index, anchor))
                    .flatten()
                    .map(|plan| {
                        b20_object_origin(&plan, (b.width as f32 / 100.0, bh), caption.as_ref())
                    });
                let (bx, by) = if inline {
                    (x, object_y + top_offset)
                } else if let Some(origin) = b20 {
                    origin
                } else {
                    (b.horz_offset as f32 / 100.0, b.vert_offset as f32 / 100.0)
                };
                let origin = if inline || b20.is_some() {
                    (bx as f64 * 100.0, by as f64 * 100.0)
                } else {
                    (b.horz_offset as f64, b.vert_offset as f64)
                };
                crate::shape_draw::draw_gso_shapes(g, origin, doc, page, warnings);
                let mut flow_end = by + bh;
                if let Some(caption) = caption {
                    flow_end = flow_end.max(place_caption_block(page, caption, (bx, by, bw, bh)));
                }
                if inline {
                    bottom = bottom.max(flow_end);
                    object_y = flow_end;
                }
            }
            // HWPX container (hp:container): container_box plus child shapes relative to its origin.
            Control::Generic(g) if g.container_box.is_some() => {
                let cb = g.container_box.as_ref().expect("is_some 가드");
                // If the reader could not parse a visible child (pic/ole/chart/equation/unknown element),
                // report typed loss even when drawing the container; details are hashed.
                if cb.skipped_objects > 0 {
                    warnings.push(
                        RenderIssueCode::UnsupportedControlOmitted,
                        format!("container children skipped: {}", cb.skipped_objects),
                    );
                }
                let bw = (cb.w as f32 / 100.0).max(8.0);
                let bh = (cb.h as f32 / 100.0).max(0.0);
                let caption =
                    prepare_caption_block(doc, store, page, g.caption.as_ref(), bw, warnings);
                let top_offset = if cb.anchored {
                    inline_top_caption_offset(caption.as_ref())
                } else {
                    0.0
                };
                // Container origin: text-flow position when anchored, otherwise PAPER-relative offsets.
                let origin = if cb.anchored {
                    ((x * 100.0) as i32, ((object_y + top_offset) * 100.0) as i32)
                } else {
                    (cb.x, cb.y)
                };
                // Expand child shapes into absolute page coordinates on a copy, preserving IR immutability.
                let adjusted: Vec<hwp_model::ShapeGeom> = g
                    .gso_shapes
                    .iter()
                    .map(|s| {
                        let mut s2 = s.clone();
                        s2.x = s2.x.saturating_add(origin.0);
                        s2.y = s2.y.saturating_add(origin.1);
                        s2.anchored = false;
                        s2
                    })
                    .collect();
                // A child is painted with its own text, so a later child covers both. Text that no
                // child is known to own says nothing about that order: a group that holds some
                // gets all its shapes first and then all its text.
                let owners = g.text_owners();
                let mut unpainted = &adjusted[..];
                if owners.iter().any(Option::is_none) {
                    crate::shape_draw::draw_ir_shapes(unpainted, page, warnings);
                    unpainted = &[];
                }
                let (bx, by) = (origin.0 as f32 / 100.0, origin.1 as f32 / 100.0);
                let mut flow_end = by + bh;
                // Lay out container text (single column in v1). With text_boxes, each list uses
                // its owning child-shape box; otherwise lay it out flat in the container box.
                if !g.paragraph_lists.is_empty() {
                    if cb.text_boxes.is_empty() && owners.iter().all(Option::is_none) {
                        let flat = g.paragraph_lists.iter().flat_map(|l| l.paragraphs.iter());
                        let mut box_list_state = crate::list::ListState::default();
                        let inner = layout_box_para_iter(
                            doc,
                            store,
                            page,
                            flat.map(|para| (para, BoxParaSelection::All)),
                            bx,
                            by,
                            bw,
                            warnings,
                            Some(&mut box_list_state),
                            None,
                            0,
                            None,
                            Some(&mut *rec),
                            Some((control_index, 0)),
                            BoxTextKind::Other,
                            false,
                            None,
                            notes,
                            None,
                        );
                        flow_end = flow_end.max(inner);
                    } else {
                        // Laid out per list, but numbered across all of them, as for the
                        // text box above.
                        let mut first = 0;
                        for (i, list) in g.paragraph_lists.iter().enumerate() {
                            // Up to and with the owner.
                            let painted = adjusted.len() - unpainted.len();
                            let through = owners[i].map_or(painted, |child| child + 1);
                            let (now, later) = unpainted
                                .split_at(through.saturating_sub(painted).min(unpainted.len()));
                            crate::shape_draw::draw_ir_shapes(now, page, warnings);
                            unpainted = later;
                            // The owning box is relative to the container origin; translate it to page coordinates.
                            // None means the container itself owns the text, so use the container box.
                            let owner = owners[i].map(|child| &g.gso_shapes[child]);
                            let owning_box = owner
                                .map(|child| [child.x, child.y, child.w, child.h])
                                .or_else(|| cb.text_boxes.get(i).copied().flatten());
                            let (tx, ty, tw, th) = match owning_box {
                                Some([sx, sy, sw, sh]) => (
                                    origin.0.saturating_add(sx) as f32 / 100.0,
                                    origin.1.saturating_add(sy) as f32 / 100.0,
                                    (sw as f32 / 100.0).max(8.0),
                                    sh as f32 / 100.0,
                                ),
                                None => (bx, by, bw, bh),
                            };
                            // A child's text keeps its own margins and alignment, as a single
                            // text box's does (rule B19): the line boxes Hangul saves for the
                            // children are width - L - R wide.
                            let margins = owner.and_then(|child| child.text_margins);
                            let (tdx, tw) = text_box_inset(margins, tw);
                            let start = page.items.len();
                            let mut box_list_state = crate::list::ListState::default();
                            let inner = layout_box_para_iter(
                                doc,
                                store,
                                page,
                                list.paragraphs
                                    .iter()
                                    .map(|para| (para, BoxParaSelection::All)),
                                tx + tdx,
                                ty + text_box_top(margins),
                                tw,
                                warnings,
                                Some(&mut box_list_state),
                                None,
                                0,
                                None,
                                Some(&mut *rec),
                                Some((control_index, first)),
                                BoxTextKind::Other,
                                false,
                                None,
                                notes,
                                None,
                            );
                            align_shape_text(
                                &mut page.items[start..],
                                owner.and_then(|child| child.text_vert_align),
                                margins,
                                (ty, th),
                                inner,
                            );
                            first += list.paragraphs.len();
                            flow_end = flow_end.max(inner);
                        }
                    }
                }
                crate::shape_draw::draw_ir_shapes(unpainted, page, warnings);
                if let Some(caption) = caption {
                    flow_end = flow_end.max(place_caption_block(
                        page,
                        caption,
                        (bx, by, bw, flow_end - by),
                    ));
                }
                if cb.anchored {
                    bottom = bottom.max(flow_end);
                    object_y = flow_end;
                }
            }
            // Structured HWPX shape, optionally with text and a caption.
            Control::Generic(g) if !g.gso_shapes.is_empty() => {
                let source = &g.gso_shapes[0];
                let bw = (source.w as f32 / 100.0).max(8.0);
                let bh = (source.h as f32 / 100.0).max(0.0);
                let caption =
                    prepare_caption_block(doc, store, page, g.caption.as_ref(), bw, warnings);
                let top_offset = if source.anchored {
                    inline_top_caption_offset(caption.as_ref())
                } else {
                    0.0
                };
                // Move anchored shapes to the flow position without mutating IR. A
                // non-anchored shape keeps its own stored x/y, but that value is only
                // page-absolute at the top level; reached recursively (nested inside a
                // parent shape's own paragraph_lists) it is relative to the parent's own
                // origin and must have that origin added (issue #255 / GG-26).
                // Rule B23 (#633): a floating shape or text box with its own `hp:pos` resolves
                // its relation frame and alignment (one shape only, see `gso::b20_plan`).
                let b20 = (!source.anchored)
                    .then(|| crate::gso::b20_plan(para, control_index, anchor))
                    .flatten()
                    .map(|plan| {
                        b20_object_origin(&plan, (source.w as f32 / 100.0, bh), caption.as_ref())
                    });
                let adjusted: Vec<hwp_model::ShapeGeom> = g
                    .gso_shapes
                    .iter()
                    .map(|s| {
                        let mut s2 = s.clone();
                        if s.anchored {
                            s2.x = (x * 100.0) as i32;
                            s2.y = ((object_y + top_offset) * 100.0) as i32;
                        } else if let Some((left, top)) = b20 {
                            s2.x = (left * 100.0).round() as i32;
                            s2.y = (top * 100.0).round() as i32;
                        } else {
                            s2.x = s2.x.saturating_add((nested_origin.0 * 100.0) as i32);
                            s2.y = s2.y.saturating_add((nested_origin.1 * 100.0) as i32);
                        }
                        s2
                    })
                    .collect();
                crate::shape_draw::draw_ir_shapes(&adjusted, page, warnings);
                let s0 = &adjusted[0];
                let (bx, by) = (s0.x as f32 / 100.0, s0.y as f32 / 100.0);
                let mut flow_end = by + bh;
                // Lay text inside the first shape's box minus its inner margins (rule B19).
                if !g.paragraph_lists.is_empty() {
                    let (tdx, tw) = text_box_inset(source.text_margins, bw);
                    let flat = g.paragraph_lists.iter().flat_map(|l| l.paragraphs.iter());
                    let mut box_list_state = crate::list::ListState::default();
                    let start = page.items.len();
                    let inner = layout_box_para_iter(
                        doc,
                        store,
                        page,
                        flat.map(|para| (para, BoxParaSelection::All)),
                        bx + tdx,
                        by + text_box_top(source.text_margins),
                        tw,
                        warnings,
                        Some(&mut box_list_state),
                        None,
                        0,
                        None,
                        Some(&mut *rec),
                        Some((control_index, 0)),
                        if g.ctrl_id == *b"rect" && source.kind == hwp_model::ShapeKind::Rect {
                            BoxTextKind::TextBox
                        } else {
                            BoxTextKind::Other
                        },
                        measure_equations,
                        None,
                        notes,
                        anchor.map(|a| a.nested()).as_ref(),
                    );
                    align_shape_text(
                        &mut page.items[start..],
                        source.text_vert_align,
                        source.text_margins,
                        (by, bh),
                        inner,
                    );
                    flow_end = flow_end.max(inner);
                }
                if let Some(caption) = caption {
                    flow_end = flow_end.max(place_caption_block(
                        page,
                        caption,
                        (bx, by, bw, flow_end - by),
                    ));
                }
                if s0.anchored {
                    bottom = bottom.max(flow_end);
                    object_y = flow_end;
                }
            }
            // Preserve a caption even when the underlying GSO subtype (for
            // example OLE) has no drawable shape implementation yet.
            Control::Generic(g) if g.ctrl_id == *b"gso " && g.caption.is_some() => {
                let Some(b) = crate::gso::parse_gso_box(&g.data) else {
                    continue;
                };
                let bw = (b.width as f32 / 100.0).max(8.0);
                let bh = (b.height as f32 / 100.0).max(0.0);
                let caption =
                    prepare_caption_block(doc, store, page, g.caption.as_ref(), bw, warnings)
                        .expect("guarded by caption.is_some()");
                let inline = b.treat_as_char();
                let top_offset = if inline {
                    inline_top_caption_offset(Some(&caption))
                } else {
                    0.0
                };
                let (bx, by) = if inline {
                    (x, object_y + top_offset)
                } else {
                    (b.horz_offset as f32 / 100.0, b.vert_offset as f32 / 100.0)
                };
                let flow_end = place_caption_block(page, caption, (bx, by, bw, bh));
                if inline {
                    bottom = bottom.max(flow_end);
                    object_y = flow_end;
                }
            }
            // Native HWPX chart placement.
            Control::Generic(g) if g.chart.is_some() => {
                let chart = g.chart.as_deref().expect("checked chart");
                if let Some(data) = &chart.data
                    && data.validate().is_ok()
                {
                    let placement = &chart.placement;
                    let dimension = |stored: i32, fallback| {
                        if stored > 0 {
                            stored as f32 / 100.0
                        } else {
                            fallback
                        }
                    };
                    let width = dimension(placement.width, 200.0);
                    let height = dimension(placement.height, 120.0);
                    let (left, top) = if placement.treat_as_char {
                        (x, object_y)
                    } else if let Some(plan) = crate::gso::b20_plan(para, control_index, anchor) {
                        b20_object_origin(&plan, (width, height), None)
                    } else {
                        (
                            placement.horz_offset as f32 / 100.0,
                            placement.vert_offset as f32 / 100.0,
                        )
                    };
                    crate::chart::draw(
                        doc,
                        store,
                        page,
                        warnings,
                        data,
                        chart.reversed_categories,
                        [left, top, width, height],
                    );
                    if placement.treat_as_char {
                        object_y += height;
                        bottom = bottom.max(object_y);
                    }
                } else {
                    warnings.push(RenderIssueCode::UnsupportedControlOmitted, "opaque chart");
                }
            }
            Control::Generic(_)
                if measure_equations
                    && crate::shape::unsized_inline_equation(para, control_index).is_some()
                    && para.chars.iter().any(|ch| {
                        matches!(
                            ch,
                            HwpChar::ExtCtrl { ctrl_id, ctrl_index: Some(index), .. }
                                if ctrl_id == b"eqed" && *index as usize == control_index
                        )
                    }) =>
            {
                // The inline stream already drew this equation at its anchor.
            }
            Control::Generic(g) if g.equation.is_some() => {
                let eq = g.equation.as_ref().expect("is_some");
                let h = (eq.height as f32 / 100.0).max(12.0);
                // Rule B23 (#633): a floating equation resolves its relation frame and alignment.
                let b20 = (!eq.inline)
                    .then(|| crate::gso::b20_plan(para, control_index, anchor))
                    .flatten()
                    .map(|plan| {
                        b20_object_origin(
                            &plan,
                            (eq.width as f32 / 100.0, eq.height as f32 / 100.0),
                            None,
                        )
                    });
                let (bx, by, inline) = if eq.inline {
                    (x, object_y, true)
                } else if let Some((left, top)) = b20 {
                    (left, top, false)
                } else {
                    (eq.x as f32 / 100.0, eq.y as f32 / 100.0, false)
                };
                let ebox = crate::equation::typeset_equation(store, doc, eq, h);
                // Interpret the observed baseline values as percentages of the
                // object height. Exact external layout remains to be compared.
                let baseline_y = by
                    + if eq.baseline == 0 || eq.height <= 0 {
                        ebox.ascent
                    } else {
                        eq.height as f32 * f32::from(eq.baseline) / 10_000.0
                    };
                crate::equation::render_into(page, ebox, bx + 2.0, baseline_y, warnings);
                if inline {
                    object_y += h;
                    bottom = bottom.max(by + h);
                }
            }
            // A control with text that no arm above draws still has envelope segments.
            Control::Generic(g) if !g.paragraph_lists.is_empty() => {
                rec.unlaid(control_index, g, page);
            }
            _ => {}
        }
    }
    (bottom, page_split, moved_whole, equation_row_growth)
}

/// Cell margins in pt (left/right/top/bottom): cell override, table default, then Hangul
/// default. The resolution rule is `hwp_model::Table::cell_margins`, shared with
/// `insert_blocks`, so the two cannot disagree about how wide a cell's content is.
fn cell_margins(table: &Table, cell: &hwp_model::Cell) -> (f32, f32, f32, f32) {
    let m = table.cell_margins(cell);
    (
        m[0] as f32 / 100.0,
        m[1] as f32 / 100.0,
        m[2] as f32 / 100.0,
        m[3] as f32 / 100.0,
    )
}

/// Height, in points, that the line-layout cache of `cell` proves the cell's
/// content has: the text-bearing cached lines, summed per run. A run ends at a
/// restart — a page-start flag, a `v_pos` going backwards, or a paragraph whose
/// first line does not advance past the previous line (a cumulative cache
/// always advances between paragraphs; equal `v_pos` inside a paragraph is one
/// line split into several segments) — which is Hancom continuing the cell on a
/// later page (#233); each run's extent is its last line bottom minus its first
/// line top. A record whose text range is empty adds no height — except an empty
/// paragraph's own line, which occupies a line in the cell even though it carries
/// no text, so a trailing blank keeps contributing its line to the row (#422).
///
/// The stored row height is only a lower bound on this. Hancom's HWPX export
/// keeps the declared minimum height while the cache runs past it, and an edit
/// that re-synthesizes a cell keeps the pre-edit height under a taller cache
/// (#245); in both cases the row was taller than stored.
fn cell_cache_total(cell: &hwp_model::Cell, adjusted: Option<&[Vec<hwp_model::LineSeg>]>) -> f32 {
    let mut previous_v: Option<i32> = None;
    let mut run_start = 0i32;
    let mut run_end = 0i32;
    let mut total = 0.0f32;
    for (para_index, para) in cell.paragraphs.iter().enumerate() {
        let line_segs = adjusted
            .and_then(|lines| lines.get(para_index))
            .map_or(para.line_segs.as_slice(), Vec::as_slice);
        let wchar_len = para.wchar_len();
        let mut para_start = true;
        for (index, seg) in line_segs.iter().enumerate() {
            let line_end = line_segs
                .get(index + 1)
                .map_or(wchar_len, |next| next.text_start);
            if line_end <= seg.text_start && !para.chars.is_empty() {
                continue;
            }
            let restarts = previous_v.is_some_and(|previous| {
                seg.v_pos < previous || (para_start && seg.v_pos == previous)
            });
            para_start = false;
            if seg.flags & 0x1 != 0 || restarts {
                total += (run_end - run_start).max(0) as f32 / 100.0;
                run_start = seg.v_pos;
                run_end = seg.v_pos;
            }
            previous_v = Some(seg.v_pos);
            run_end = run_end.max(
                seg.v_pos
                    .saturating_add(seg.line_height.max(seg.text_height)),
            );
        }
    }
    total + (run_end - run_start).max(0) as f32 / 100.0
}

/// Whether #898 measures this paragraph's first-line tab stops from the cell content's edge
/// instead of the indented line start. The cached draw, the overflow measurement and the
/// equation re-wrap must read one answer, or they break the same line at different widths.
fn measured_from_cell_edge(doc: &Document, para: &Paragraph) -> bool {
    doc.header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .is_some_and(|ps| crate::tab::column_edge_paragraph(ps, ps.alignment()))
}

fn can_measure_cell_equations(
    enabled: bool,
    cell: &hwp_model::Cell,
    adjusted: Option<&ProjectedCellLines>,
) -> bool {
    enabled && (adjusted.is_some() || cell.paragraphs.iter().all(|para| para.line_segs.is_empty()))
}

/// Project only cached equation lines in an unsplit, monotonic cell. The stored record and
/// all unaffected cell geometry stay intact. The height and drawing passes share these lines.
fn cell_equation_cache(
    store: &mut FontStore,
    doc: &Document,
    cell: &hwp_model::Cell,
    content_width: f32,
) -> Option<ProjectedCellLines> {
    if !cell
        .paragraphs
        .iter()
        .any(|para| !para.line_segs.is_empty() && crate::shape::has_unsized_inline_equation(para))
    {
        return None;
    }
    if cell.paragraphs.iter().any(|para| para.line_segs.is_empty()) {
        return None;
    }
    let mut previous_v = None;
    for (index, seg) in cell
        .paragraphs
        .iter()
        .flat_map(|para| para.line_segs.iter().enumerate())
    {
        if seg.flags & 0x3 != 0
            || previous_v
                .is_some_and(|prior| seg.v_pos < prior || (index == 0 && seg.v_pos == prior))
        {
            // The adjusted height must not be mixed with the old split-cell cache.
            return None;
        }
        previous_v = Some(seg.v_pos);
    }
    let mut extra = 0i32;
    let mut adjusted = Vec::with_capacity(cell.paragraphs.len());
    for para in &cell.paragraphs {
        let metrics = if crate::shape::has_unsized_inline_equation(para) {
            measure_cached_equation_lines(store, doc, para, &crate::tab::tab_stops(doc, para))
        } else {
            Vec::new()
        };
        if metrics.iter().any(|line| line.overflows) {
            // Width overflow is unmeasured. Reflow only this paragraph using the draw-time
            // wrapper, and share the resulting virtual lines between drawing and row fit.
            let original = &para.line_segs;
            let first = original[0].v_pos;
            let old_end = original
                .iter()
                .map(|seg| seg.v_pos.saturating_add(seg.line_height))
                .max()
                .unwrap_or(first);
            let mut lines = reflow_equation_cell_lines(store, doc, para, content_width);
            for seg in &mut lines {
                seg.v_pos = seg.v_pos.saturating_add(first).saturating_add(extra);
            }
            let new_end = lines
                .iter()
                .map(|seg| seg.v_pos.saturating_add(seg.line_height))
                .max()
                .unwrap_or(old_end.saturating_add(extra));
            extra = extra.max(new_end.saturating_sub(old_end));
            adjusted.push(lines);
            continue;
        }
        let mut lines = para.line_segs.clone();
        for (index, seg) in lines.iter_mut().enumerate() {
            seg.v_pos = seg.v_pos.saturating_add(extra);
            let measured = metrics.get(index).copied().unwrap_or_default();
            if measured.grows {
                let height = (measured.height(seg) * 100.0).ceil() as i32;
                let ascent = (measured.ascent(seg) * 100.0).ceil() as i32;
                extra = extra.saturating_add(height.saturating_sub(seg.line_height));
                seg.line_height = height;
                seg.text_height = seg.text_height.max(height);
                seg.baseline_gap = ascent;
            }
        }
        adjusted.push(lines);
    }
    Some(adjusted)
}

struct WrappedBody {
    scratch: PageList,
    /// How many items at the head of `scratch` draw the list marker.
    marker_items: usize,
    lines: Vec<WrappedLine>,
    max_size: f32,
    last_y: f32,
    /// Bottom of the last line's box, without line spacing (`WrappedLine::box_bottom`).
    box_bottom: f32,
    extra: f32,
    line_advance: f32,
    /// The first line that goes below a picture, and how far down it and the lines after it move.
    push: Option<(usize, f32)>,
    /// The narrowed lines beside the picture.
    beside: Option<Beside>,
    /// The baseline of the first line that paints over the picture, before inline objects move it.
    clash: Option<f32>,
}

/// Wrap once with the same dynamic content for both measurement and placement.
/// The caller chooses which lines to keep and where to start a new page. `float` is the picture
/// the lines keep clear of, with the bottom of the body. When a line beside it cannot hold its
/// first piece, the first line that meets the picture goes below it, with every line after it.
#[allow(clippy::too_many_arguments)]
fn wrap_body(
    store: &mut FontStore,
    doc: &Document,
    page: &PageList,
    para: &Paragraph,
    origin: (f32, f32),
    width: f32,
    marker: Option<&str>,
    notes: &[Note],
    page_numbers: &PageNumberState,
    measure_equations: bool,
    inline_shape: Option<(usize, f32, f32)>,
    tabs: &[TabStop],
    float: Option<(WrapBox, f32)>,
    warnings: &mut RenderIssueAccumulator,
) -> WrappedBody {
    let mut wrap = |float, lines, warnings: &mut RenderIssueAccumulator| {
        wrap_body_at(
            store,
            doc,
            page,
            para,
            origin,
            width,
            marker,
            notes,
            page_numbers,
            measure_equations,
            inline_shape,
            tabs,
            float,
            lines,
            warnings,
        )
    };
    let Some((mut placed, body_bottom)) = float else {
        return wrap(None, None, warnings);
    };
    // Only the wrapped lines show which pieces stand beside the picture and what they paint over
    // it. These wraps are thrown away, so their warnings and recorded tabs are too.
    let mut lines = None;
    while !placed.pushes {
        let mut trial = warnings.scratch();
        let body = wrap(Some((placed, body_bottom)), lines, &mut trial);
        warnings.absorb_budget(&trial);
        let Some(beside) = body.beside else {
            break;
        };
        if body.lines.iter().any(|line| line.overfull) {
            placed.pushes = true;
            break;
        }
        let Some(baseline) = body.clash else {
            break;
        };
        // A line that paints over the picture from outside the range joins it. One that does so
        // although it is narrowed has no room there.
        if (beside.from..=beside.to).contains(&baseline) {
            placed.pushes = true;
        } else {
            lines = Some((beside.from.min(baseline), beside.to.max(baseline)));
        }
    }
    wrap(Some((placed, body_bottom)), lines, warnings)
}

#[allow(clippy::too_many_arguments)]
fn wrap_body_at(
    store: &mut FontStore,
    doc: &Document,
    page: &PageList,
    para: &Paragraph,
    (column_left, top): (f32, f32),
    width: f32,
    marker: Option<&str>,
    notes: &[Note],
    page_numbers: &PageNumberState,
    measure_equations: bool,
    inline_shape: Option<(usize, f32, f32)>,
    tabs: &[TabStop],
    float: Option<(WrapBox, f32)>,
    beside_lines: Option<(f32, f32)>,
    warnings: &mut RenderIssueAccumulator,
) -> WrappedBody {
    let marks = footnote::para_marks(notes, para);
    let links = crate::shape::hyperlink_ranges(para);
    let end = para.wchar_len();
    let mut items = shape_range_flow(
        store,
        doc,
        para,
        (0, end),
        &mut CharCursor::default(),
        &marks,
        page_numbers.visible_number(),
        measure_equations,
        inline_shape,
        warnings,
    );
    crate::shape::apply_link_style(&mut items, &links);
    // The empty line beside or below the only picture of a paragraph is as tall as its style says.
    let empty_line =
        (float.is_some() && marker.is_none() && crate::gso::only_pictures(para, |_| true))
            .then(|| crate::lineseg::paragraph_metrics(doc, para).height as f32 / 100.0);
    // Saved lines that only reflow keep the default for a paragraph without text.
    let max_size = empty_line.unwrap_or_else(|| {
        if para.line_segs.is_empty() {
            own_size(doc, para, &items)
        } else {
            items_max_size(&items).unwrap_or(10.0)
        }
    });

    let geom = para_geometry(doc, para);
    let left = column_left + geom.left;
    let avail = (width - geom.left - geom.right).max(4.0);
    let baseline_y = top + max_size * 1.2;
    let beside = float
        .and_then(|(placed, body_bottom)| {
            let marker = marker
                .and_then(|m| list_marker(store, doc, m, own_size(doc, para, &items)))
                .map_or(0.0, |(_, advance)| advance);
            let (first, rest) = line_indents(&geom, marker);
            // Any room will do here: `place_wrapped` compares each line's letters with it. Only
            // the first line has the marker, which is not one of those letters.
            let beside = |indent: f32| {
                placed.beside(
                    (column_left, width),
                    avail - indent.clamp(0.0, avail * 0.8),
                    0.01,
                    max_size,
                    body_bottom,
                )
            };
            let lines = beside(first.min(rest))?;
            if (lines.from..=lines.to).contains(&baseline_y) {
                beside(first)
            } else {
                Some(lines)
            }
        })
        .map(|beside| {
            let (from, to) = beside_lines.unwrap_or((beside.from, beside.to));
            Beside { from, to, ..beside }
        });
    let start = LineStart { x: left, beside };
    // A fallback paragraph carries no cached line geometry, so no line here can
    // declare a page boundary the way the cached band's `LineSeg` flags do.
    // Wrap into a scratch page first, then move whole lines onto real pages,
    // breaking where the next line's descent would cross the body bottom
    // (#282). Without this a paragraph taller than the page is emitted in full
    // below the page bottom and only the *next* paragraph paginates.
    let mut scratch = PageList {
        width_pt: page.width_pt,
        height_pt: page.height_pt,
        items: Vec::new(),
    };
    // Place the marker left of the line box and shift the first line's text by its width.
    // It goes into the scratch page too, so that if the first line moves to the
    // next page the marker moves with it instead of being left behind.
    let mut marker_advance = 0.0;
    if let Some(m) = marker {
        marker_advance = render_list_marker(
            &mut scratch,
            store,
            doc,
            m,
            (
                start.frame(baseline_y, avail).0,
                baseline_y,
                own_size(doc, para, &items),
            ),
            warnings,
        );
    }
    let marker_items = scratch.items.len();
    // First-line indent/hanging indent: cap excessively large positive values.
    // Do not subtract from wrap width, avoiding runaway wrapping in narrow cells.
    let (first_indent, rest_indent) = line_indents(&geom, marker_advance);
    let first_indent = first_indent.min(avail * 0.8);
    let rest_indent = rest_indent.min(avail * 0.8);
    let align = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(1, |p| p.alignment());
    let line_advance =
        crate::lineseg::paragraph_advance(doc, para, (max_size * 100.0).round() as i32) as f32
            / 100.0;
    // #898 measures a tab stop from the column's left edge, so a column-edge paragraph hands
    // the wrap that edge as its tab frame's origin instead of the indented line start.
    let tab_origin = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .is_some_and(|ps| crate::tab::column_edge_paragraph(ps, align))
        .then_some(column_left);

    let mut lines = Vec::new();
    // Width overflow reflows the entire cached paragraph.
    // Record that single source range before pagination.
    if let Some(capture) = &mut warnings.tab_placements {
        capture.begin_range(para, 0);
    }
    let last_y = place_cacheless_paragraph(
        &mut scratch,
        items,
        start,
        tab_origin,
        baseline_y,
        avail,
        line_advance,
        align,
        crate::shape::wraps_at_hangul_words(doc, para),
        tabs,
        first_indent,
        rest_indent,
        &doc.header.border_fills,
        Some(&mut lines),
        warnings,
    );
    if let Some(capture) = &mut warnings.tab_placements {
        capture.end_range();
    }
    // The marker was pushed before the wrap, so the first line's recorded start
    // is past it. Pull it back to 0 so the marker travels with that line.
    if let Some(first) = lines.first_mut() {
        first.start = 0;
    }
    let wrapped_at: Vec<f32> = lines.iter().map(|line| line.baseline).collect();
    // ponytail: an inline object moves lines down after they were narrowed beside a picture. One
    // that reaches the picture that way is wrapped again (`clash`); one that leaves it stays narrow
    // until a saved file shows such a line.
    let extra = reserve_inline_lines(&mut scratch, &mut lines, max_size);
    let painted = |index: usize| {
        let end = lines
            .get(index + 1)
            .map_or(scratch.items.len(), |next| next.start);
        &scratch.items[lines[index].start.min(end)..end]
    };
    let clash = float
        .filter(|_| beside.is_some())
        .and_then(|(placed, body_bottom)| {
            let area = [placed.left, placed.top, placed.right, placed.bottom];
            // A line below the body goes to the next page, clear of the picture.
            lines
                .iter()
                .take_while(|line| {
                    !exceeds_in_units(line.baseline + line.descent(max_size), body_bottom)
                })
                .enumerate()
                .find(|(index, line)| {
                    let table = line
                        .table_x
                        .zip(inline_shape)
                        .is_some_and(|(x, (_, width, _))| {
                            let (top, bottom) = (
                                line.baseline - line.object_ascent,
                                line.baseline + line.object_descent,
                            );
                            meets([x, top, x + width, bottom], area, 0.5)
                        });
                    table || painted(*index).iter().any(|item| paints_in(item, area))
                })
                .map(|(index, _)| wrapped_at[index])
        });
    let push = float.filter(|_| beside.is_none()).and_then(|(placed, _)| {
        let spans: Vec<(f32, f32)> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                if let Some(height) = empty_line {
                    return (top, top + height);
                }
                let (top, bottom) = glyph_span(painted(index));
                (
                    top.min(line.baseline - line.ascent(max_size)),
                    bottom
                        .max(line.box_bottom(max_size))
                        .max(line.baseline + max_size * GLYPH_DESCENT),
                )
            })
            .collect();
        let first = spans
            .iter()
            .position(|&span| overlaps(span, (placed.top, placed.bottom)))?;
        let down = spans[first..]
            .iter()
            .map(|&(top, _)| placed.bottom - top)
            .fold(0.0, f32::max);
        Some((first, down))
    });
    // Taken before the trim below: a trailing line that draws nothing still takes its place.
    let box_bottom = lines
        .last()
        .map_or(last_y, |line| line.box_bottom(max_size));
    let total_items = scratch.items.len();
    // `place_wrapped` keeps advancing the baseline after `charge_display_items`
    // stops accepting items, so a truncated wrap ends in a run of lines that
    // carry nothing. Planning a page for each of those emits blank pages.
    while lines.len() > 1
        && lines
            .last()
            .is_some_and(|line| line.start >= total_items && line.table_x.is_none())
    {
        lines.pop();
    }

    WrappedBody {
        scratch,
        marker_items,
        lines,
        max_size,
        last_y,
        box_bottom,
        extra,
        line_advance,
        push,
        beside,
        clash,
    }
}

fn reflow_equation_cell_lines(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    width: f32,
) -> Vec<hwp_model::LineSeg> {
    let mut warnings = RenderIssueAccumulator::new();
    let mut scratch = PageList {
        width_pt: width,
        height_pt: 0.0,
        items: Vec::new(),
    };
    let items = shape_range_page(
        store,
        doc,
        para,
        (0, para.wchar_len()),
        &std::collections::HashMap::new(),
        None,
        true,
        &mut warnings,
    );
    let size = items_max_size(&items).unwrap_or(10.0);
    let geom = para_geometry(doc, para);
    let available = (width - geom.left - geom.right).max(4.0);
    let (first, rest) = line_indents(&geom, 0.0);
    let advance =
        crate::lineseg::paragraph_advance(doc, para, (size * 100.0).round() as i32) as f32 / 100.0;
    let mut lines = Vec::new();
    // The scratch page's x = 0 is the cell content's edge, so a measured paragraph hands that
    // edge to the wrap as the tab frame's origin, as the cached draw of these lines does.
    place_cacheless_paragraph(
        &mut scratch,
        items,
        geom.left,
        measured_from_cell_edge(doc, para).then_some(0.0),
        size * 1.2,
        available,
        advance,
        1,
        false,
        &crate::tab::tab_stops(doc, para),
        first.min(available * 0.8),
        rest.min(available * 0.8),
        &doc.header.border_fills,
        Some(&mut lines),
        &mut warnings,
    );
    reserve_inline_lines(&mut scratch, &mut lines, size);
    let hu = |pt: f32| (pt * 100.0).round() as i32;
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let end = lines
                .get(index + 1)
                .map_or(scratch.items.len(), |next| next.start);
            if end <= line.start && line.source_start.is_none() {
                return None;
            }
            let offset = if index == 0 {
                0
            } else {
                line.source_start.unwrap_or(u32::MAX)
            };
            if offset >= para.wchar_len() {
                return None;
            }
            let ascent = line.ascent(size);
            let height = ascent + line.descent(size);
            Some(hwp_model::LineSeg {
                text_start: offset,
                v_pos: hu(line.baseline - ascent),
                line_height: hu(height),
                text_height: hu(height),
                baseline_gap: hu(ascent),
                line_spacing: hu((advance - height).max(0.0)),
                col_start: hu(geom.left),
                seg_width: hu(available),
                flags: 0,
            })
        })
        .collect()
}

/// The same row spans and repeated headers constrain both lookahead and drawing.
fn table_bands(table: &Table, rows: usize, cols: usize) -> (usize, Vec<bool>) {
    // Count the leading all-header block and include rows covered by a header
    // cell's row span. A mixed row inside that span is unsafe to replay.
    let header_rows = if table.repeat_header() {
        let mut row = 0usize;
        let mut end = 0usize;
        let mut valid = true;
        while row < rows {
            let mut any = false;
            let mut all_header = true;
            for cell in &table.cells {
                if cell.row as usize == row && (cell.col as usize) < cols {
                    any = true;
                    if !cell.is_header() {
                        all_header = false;
                        break;
                    }
                }
            }
            if !any {
                if row < end {
                    row += 1;
                    continue;
                }
                break;
            }
            if !all_header {
                valid = row >= end;
                break;
            }
            for cell in &table.cells {
                if cell.row as usize == row && (cell.col as usize) < cols {
                    end = end.max((row + (cell.row_span as usize).max(1)).min(rows));
                }
            }
            row += 1;
        }
        if !valid || end >= rows { 0 } else { end }
    } else {
        0
    };

    // A boundary is legal only when it does not cut through a row-spanning
    // cell. Keep the complete header block together as well, otherwise a
    // continuation could both replay and render the same header row.
    let mut legal_boundary = vec![true; rows + 1];
    for cell in &table.cells {
        let start = cell.row as usize;
        if start >= rows {
            continue;
        }
        let end = (start + (cell.row_span as usize).max(1)).min(rows);
        for allowed in &mut legal_boundary[start + 1..end] {
            *allowed = false;
        }
    }
    if header_rows > 1 {
        for allowed in &mut legal_boundary[1..header_rows] {
            *allowed = false;
        }
    }

    (header_rows, legal_boundary)
}

fn has_equation_cells(table: &Table) -> bool {
    table.cells.iter().any(|cell| {
        cell.paragraphs
            .iter()
            .any(crate::shape::has_unsized_inline_equation)
    })
}

/// Keep measurement and the table draw pass must project the same cached
/// equation lines before measuring the final row heights.
fn table_equation_caches(
    doc: &Document,
    store: &mut FontStore,
    table: &Table,
    col_w: &[f32],
    row_h: &[f32],
    body_height: Option<f32>,
) -> Vec<Option<ProjectedCellLines>> {
    let has_cached_equations = table.cells.iter().any(|cell| {
        cell.paragraphs.iter().any(|para| {
            !para.line_segs.is_empty() && crate::shape::has_unsized_inline_equation(para)
        })
    });
    let mut equation_caches: Vec<_> = if has_cached_equations {
        table
            .cells
            .iter()
            .map(|cell| {
                let left = usize::from(cell.col).min(col_w.len());
                let right = (left + usize::from(cell.col_span)).min(col_w.len());
                let width: f32 = col_w[left..right].iter().sum();
                let (ml, mr, _, _) = cell_margins(table, cell);
                cell_equation_cache(store, doc, cell, (width - ml - mr).max(4.0))
            })
            .collect()
    } else {
        Vec::new()
    };
    // A single row bigger than the entire page uses the existing split/overflow rule.
    // Do not hand an adjusted cache to the legacy split planner.
    if equation_caches.iter().any(Option::is_some)
        && let Some(limit) = body_height
        && equation_caches
            .iter()
            .zip(&table.cells)
            .any(|(projection, cell)| {
                let top = usize::from(cell.row).min(row_h.len());
                let end = (top + usize::from(cell.row_span.max(1))).min(row_h.len());
                let stored: f32 = row_h[top..end].iter().sum();
                let (_, _, mt, mb) = cell_margins(table, cell);
                let extent = cell_cache_total(cell, projection.as_deref()).max(0.0) + mt + mb;
                stored.max(extent) > limit
            })
    {
        equation_caches.clear();
    }
    equation_caches
}

#[allow(clippy::too_many_arguments)]
fn layout_table<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &Table,
    x: f32,
    y: f32,
    avail_width: f32,
    mut top_caption: Option<CaptionPrelude>,
    // Rule B11 (#644): the anchor line height (pt) of a table-only inline anchor, which rule A
    // fits at the body bottom when it is taller than the row grid.
    // The line of a body paragraph that is this table, and the cell spacing its rows add to it.
    inline_line: Option<(f32, f32)>,
    mut split: Option<&mut TableSplitCtx<'_, 's>>,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    measure_equations: bool,
    notes: &'s [Note<'s>],
    first_page_notes: &mut Vec<&'s Note<'s>>,
    final_page_notes: &[&Note],
    // Phase B (#633, row Q7): the anchor for this table's cells, or `None`. The caller decides
    // it once, before layout, and keeps it `None` for a table that would split or move (the
    // cell measure and draw passes then both keep main); see `flow_table_cell_anchor`.
    cell_anchor: Option<&crate::gso::AnchorCtx>,
    keep_height: Option<f32>,
) -> (f32, bool, f32, bool, f32) {
    let cols = table.cols.max(1) as usize;
    let rows = table.rows.max(1) as usize;
    let top_caption_extent = top_caption
        .as_ref()
        .map_or(0.0, |caption| caption.height + caption.gap);

    let (col_w, row_h, row_stored, uncovered) = table_grid(table, avail_width);
    if uncovered {
        warnings.push_once(
            RenderIssueCode::InvalidTableCellOmitted,
            b"uncovered-table-row",
        );
    }

    let original_grid = (measure_equations && has_equation_cells(table)).then(|| row_h.clone());
    let (mut row_h, mut content_h_by_cell, mut overflow) = measure_table_rows(
        doc,
        store,
        page,
        table,
        &col_w,
        &row_stored,
        row_h,
        false,
        &[],
        notes,
        cell_anchor,
    );
    let treat_as_char = is_inline(table);
    let original_total = rows_height(&row_h, treat_as_char);

    // Prefixes are table-relative so every page fragment can add its own y.
    let col_x: Vec<f32> = prefix_sums(&col_w, x);
    let mut row_prefix: Vec<f32> = row_tops(&row_h, treat_as_char);

    // Report out-of-grid cells once rather than once per fragment.
    for cell in &table.cells {
        if cell.col as usize >= cols || cell.row as usize >= rows {
            warnings.push(
                RenderIssueCode::InvalidTableCellOmitted,
                format!("{}:{}", cell.row, cell.col),
            );
        }
    }

    let (header_rows, legal_boundary) = table_bands(table, rows, cols);

    let final_note_reserve = split.as_deref().map_or(0.0, |ctx| {
        let reserve = page_notes_reservation_height(
            doc,
            store,
            page,
            final_page_notes,
            ctx.body_left,
            ctx.notes_width,
        );
        let final_line = if reserve > 0.0 {
            cell_edge_line_height(table, 0, true)
        } else {
            0.0
        };
        if reserve + final_line > ctx.body_bottom - ctx.body_top {
            0.0
        } else {
            reserve
        }
    });
    // CELL policy is the one table mode where a single row may legitimately
    // cross a page.  Use the source's cached line boundaries for that case;
    // the row-based planner below remains the conservative fallback for
    // TABLE/NONE and for CELL documents that do not carry enough cache data.
    if table.page_break_policy() == hwp_model::TablePageBreak::Cell
        && !table
            .placement
            .as_ref()
            .is_some_and(|placement| placement.treat_as_char)
        && split.as_deref().is_some_and(|ctx| {
            let earlier = page_notes_reservation_height(
                doc,
                store,
                page,
                ctx.page_notes,
                ctx.body_left,
                ctx.notes_width,
            );
            let bottom = (ctx.body_bottom
                - combined_page_note_reserve(earlier, final_note_reserve))
            .max(ctx.body_top);
            y + original_total > bottom
        })
        && let Some(result) = layout_table_cell_fragments(
            doc,
            store,
            page,
            table,
            col_x.as_slice(),
            col_w.as_slice(),
            row_h.as_slice(),
            row_prefix.as_slice(),
            content_h_by_cell.as_slice(),
            x,
            y,
            top_caption_extent,
            header_rows,
            &mut top_caption,
            &mut split,
            warnings,
            rec,
            notes,
            first_page_notes,
            final_note_reserve,
        )
    {
        // The legacy plan splits a cell at this table position. Its emitter owns the
        // whole table and uses only the original geometry, including repeated headers.
        report_cell_overflow(warnings, overflow);
        return (result.0, result.1, result.2, false, 0.0);
    }

    let mut equation_caches = Vec::new();
    if let Some(original_grid) = original_grid {
        equation_caches = table_equation_caches(
            doc,
            store,
            table,
            &col_w,
            &row_h,
            keep_height.or_else(|| split.as_deref().map(|ctx| ctx.body_bottom - ctx.body_top)),
        );
        (row_h, content_h_by_cell, overflow) = measure_table_rows(
            doc,
            store,
            page,
            table,
            &col_w,
            &row_stored,
            original_grid,
            true,
            &equation_caches,
            notes,
            cell_anchor,
        );
        row_prefix = row_tops(&row_h, treat_as_char);
    }
    report_cell_overflow(warnings, overflow);
    let total_h = rows_height(&row_h, treat_as_char);
    let equation_row_growth = (total_h - original_total).max(0.0);
    // The keep probe needs the same grown rows and legal boundaries but
    // must not paginate or paint the grid. A floating continuation starts
    // with the header and the first band that can be separated from it.
    let fit_h = inline_line
        .filter(|_| treat_as_char)
        .map_or(total_h, |(line, spacing)| (total_h + spacing).max(line));
    let unsplit_h = fit_h + top_caption_extent;
    let keeps_whole = |height| {
        treat_as_char
            || (table.page_break_policy() == hwp_model::TablePageBreak::None && unsplit_h <= height)
    };
    if let Some(height) = keep_height {
        let grid = if keeps_whole(height) {
            total_h
        } else {
            let end = legal_boundary
                .iter()
                .enumerate()
                .skip(header_rows + 1)
                .find_map(|(end, &legal)| legal.then_some(end))
                .unwrap_or(rows);
            row_prefix[end]
        };
        return (y + grid, false, y, false, equation_row_growth);
    }
    let header_h: f32 = row_h[..header_rows].iter().sum();

    // Fragment tuple: first row, exclusive end row, data top, replay header,
    // and whether a page must be finalized immediately before emission.
    let mut fragments: Vec<(usize, usize, f32, bool, bool)> = vec![(0, rows, y, false, false)];
    if let Some(ctx) = split.as_deref() {
        let body_top = ctx.body_top;
        let body_bottom = ctx.body_bottom;
        let page_h = body_bottom - body_top;
        let keeps_whole = keeps_whole(page_h);
        let minimum_fragment_height = if keeps_whole {
            unsplit_h
        } else {
            let first_band_end = legal_boundary
                .iter()
                .enumerate()
                .skip(1)
                .find_map(|(end, &legal)| legal.then_some(end))
                .unwrap_or(rows);
            row_prefix[first_band_end] + top_caption_extent
        };
        // The row-boundary fallback keeps a deferred single row together.
        let reserved_notes = if final_note_reserve > 0.0 {
            final_page_notes
        } else {
            first_page_notes.as_slice()
        };
        let (first_body_bottom, fresh_first_bottom) = table_first_fragment_bottoms(
            doc,
            store,
            page,
            ctx,
            reserved_notes,
            minimum_fragment_height,
        );
        let exceeds = if treat_as_char {
            exceeds_in_units
        } else {
            |value: f32, limit: f32| value > limit
        };
        if exceeds(y + fit_h, first_body_bottom) {
            if keeps_whole {
                // An inline table is one indivisible character (GE-8).
                // NONE also keeps a page-sized table together.
                if y > body_top + top_caption_extent && !exceeds(unsplit_h, page_h) {
                    fragments = vec![(0, rows, body_top + top_caption_extent, false, true)];
                } else if exceeds(unsplit_h, page_h) {
                    // An indivisible table taller than a page must surface its overflow.
                    warnings.push(RenderIssueCode::TableRowTooTallClipped, b"treat-as-char");
                }
            } else {
                // TABLE splits at row boundaries; CELL falls back here only
                // when no row requires an internal split or its cached cell
                // boundaries were reported incomplete above. Oversized NONE
                // tables use the same conservative fallback.
                let boundaries: Vec<usize> = (0..=rows)
                    .filter(|&boundary| legal_boundary[boundary])
                    .collect();
                let bands: Vec<(usize, usize, f32)> = boundaries
                    .windows(2)
                    .map(|pair| {
                        let start = pair[0];
                        let end = pair[1];
                        (start, end, row_h[start..end].iter().sum())
                    })
                    .collect();

                let mut frags = Vec::new();
                let mut fragment_start = 0usize;
                let mut fragment_top = y;
                let mut fragment_bottom = first_body_bottom;
                let mut fragment_h = 0.0f32;
                let mut break_before = false;
                for &(band_start, band_end, band_h) in &bands {
                    let replay_header = header_rows > 0 && fragment_start > 0;
                    let fresh_top = body_top
                        + if replay_header { header_h } else { 0.0 }
                        + if fragment_start == 0 {
                            top_caption_extent
                        } else {
                            0.0
                        };

                    // If no band has been accepted and only a page-bottom
                    // sliver remains, move the same band to a fresh page.
                    if fragment_h == 0.0
                        && fragment_top + band_h > fragment_bottom
                        && fragment_top > fresh_top + 0.5
                    {
                        fragment_top = fresh_top;
                        fragment_bottom = if fragment_start == 0 {
                            fresh_first_bottom
                        } else {
                            body_bottom
                        };
                        break_before = true;
                    }

                    // Flush at the last legal boundary before overflow. Each
                    // band is indivisible, so row-spanning cells stay intact.
                    if fragment_h > 0.0 && fragment_top + fragment_h + band_h > fragment_bottom {
                        frags.push((
                            fragment_start,
                            band_start,
                            fragment_top,
                            header_rows > 0 && fragment_start > 0,
                            break_before,
                        ));
                        fragment_start = band_start;
                        fragment_top = body_top + if header_rows > 0 { header_h } else { 0.0 };
                        fragment_bottom = body_bottom;
                        fragment_h = 0.0;
                        break_before = true;
                    }

                    let available = fragment_bottom - fragment_top;
                    if fragment_h == 0.0 && band_h > available + 0.5 {
                        warnings.push(
                            RenderIssueCode::TableRowTooTallClipped,
                            format!("rows {band_start}..{band_end}"),
                        );
                    }
                    fragment_h += band_h;
                }
                frags.push((
                    fragment_start,
                    rows,
                    fragment_top,
                    header_rows > 0 && fragment_start > 0,
                    break_before,
                ));
                fragments = frags;
            }
        }
    }

    // Phase B (#633): `flow_table_cell_anchor` only anchors the cells of a table that fits as one
    // fragment where it starts, so the measure pass above and the draw pass below agree.
    debug_assert!(
        cell_anchor.is_none()
            || split.is_none()
            || (fragments.len() == 1 && fragments[0].0 == 0 && !fragments[0].4),
        "an anchored table must not split or move"
    );
    // Emit each fragment before advancing the page. Planning must not replace
    // the current PageList, otherwise all fragments land on the final page.
    // Repeated headers always replay from the state before the original
    // header, while the main state advances through body rows exactly once.
    let mut cell_ls = crate::list::ListState::default();
    let header_ls_seed = cell_ls.clone();
    let mut end_y = y;
    let mut final_fragment_top = y;
    let mut emitted_fragments = 0usize;
    let mut page_advanced = false;
    for &(rs, re, data_top, with_header, break_before) in &fragments {
        if re <= rs {
            continue;
        }
        if break_before {
            let Some(ctx) = split.as_deref_mut() else {
                break;
            };
            // The page keeps the fragments drawn so far; none when the table moves whole.
            let drawn_bottom = if emitted_fragments > 0 {
                end_y
            } else {
                f32::NEG_INFINITY
            };
            if !ctx.break_page(doc, store, page, drawn_bottom, warnings, rec) {
                break;
            }
            page_advanced = true;
        }
        if emitted_fragments == 0
            && let Some(ctx) = split.as_deref_mut()
        {
            ctx.page_notes.append(first_page_notes);
        }
        if emitted_fragments == 0
            && let Some(prelude) = top_caption.take()
        {
            let caption_y = data_top - prelude.gap - prelude.height;
            for item in prelude.items {
                page.items.push(translate_item(item, x, caption_y));
            }
        }
        if with_header {
            let mut header_ls = header_ls_seed.clone();
            draw_table_rows(
                doc,
                store,
                page,
                table,
                &col_x,
                &col_w,
                &row_h,
                &row_prefix,
                &content_h_by_cell,
                0..header_rows,
                data_top - header_h,
                &mut header_ls,
                warnings,
                rec,
                measure_equations,
                &equation_caches,
                notes,
                cell_anchor,
            );
        }
        draw_table_rows(
            doc,
            store,
            page,
            table,
            &col_x,
            &col_w,
            &row_h,
            &row_prefix,
            &content_h_by_cell,
            rs..re,
            data_top - row_prefix[rs],
            &mut cell_ls,
            warnings,
            rec,
            measure_equations,
            &equation_caches,
            notes,
            cell_anchor,
        );
        end_y = data_top + (row_prefix[re] - row_prefix[rs]);
        final_fragment_top = data_top - if with_header { header_h } else { 0.0 };
        emitted_fragments += 1;
        if let Some(ctx) = split.as_deref_mut() {
            ctx.mark_flow();
        }
    }
    if page_advanced && emitted_fragments > 1 {
        warnings.push(
            RenderIssueCode::TableSplitAcrossPages,
            format!("{rows} rows"),
        );
    }
    (
        end_y,
        page_advanced,
        final_fragment_top,
        page_advanced && emitted_fragments == 1,
        equation_row_growth,
    )
}

/// Measures row geometry without emitting or recording table fragments. An adjusted cell
/// needs its own cache entry; unaffected cells reuse the original measurement.
#[allow(clippy::too_many_arguments)]
fn measure_table_rows(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    table: &Table,
    col_w: &[f32],
    row_stored: &[bool],
    mut row_h: Vec<f32>,
    measure_equations: bool,
    equation_caches: &[Option<ProjectedCellLines>],
    notes: &[Note],
    // Phase B (#633): the anchor the draw pass gives these cells, so both passes make the same
    // B20/B23 choice for nested objects (one decision, `layout_table`'s `cell_anchor`).
    cell_anchor: Option<&crate::gso::AnchorCtx>,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let cols = col_w.len();
    let rows = row_h.len();
    let merged_only = crate::lineseg::merged_only_rows(table);
    let stored_merged = table.placement.as_ref().is_some_and(|p| p.treat_as_char)
        && !table.cells.iter().any(|cell| {
            // A cell outside the grid is not drawn, so its lines say nothing about the rows.
            usize::from(cell.col) < cols
                && usize::from(cell.row) < rows
                && cell
                    .paragraphs
                    .iter()
                    .any(|para| !para.line_segs.is_empty())
        });
    // Merged cells pass every difference in the other rows on to a merged-only row, so there the
    // rows are summed exactly, as `lineseg::table_rows_height` does.
    let growth_tolerance = if merged_only.contains(&true) {
        0.0
    } else {
        CELL_CONTENT_OVERFLOW_EPSILON_PT
    };
    let mut overflow = Vec::new();
    // Measurement pass: grow rows to measured content height. Stored cell.height reflects Hangul's
    // line wrapping; extra shaped/synthesized lines could otherwise overlap the next row.
    // Measure on a scratch page and take the maximum. Reuse measured content heights
    // for vertical alignment rather than measuring them again.
    let mut spanned: Vec<(usize, usize, f32)> = Vec::new(); // (start row, span, required height).
    let mut content_h_by_cell: Vec<f32> = Vec::with_capacity(table.cells.len());
    for (cell_index, cell) in table.cells.iter().enumerate() {
        let (c, r) = (cell.col as usize, cell.row as usize);
        if c >= cols || r >= rows {
            content_h_by_cell.push(0.0);
            continue;
        }
        let cw: f32 = col_w[c..(c + cell.col_span as usize).min(cols)]
            .iter()
            .sum();
        let (ml, mr, mt, mb) = cell_margins(table, cell);
        let content_w = (cw - ml - mr).max(4.0);
        // The measure pass is a pure function of the cell, its width and the page
        // size, so a repeat returns the memoized height (#321). Without this, a
        // nested table re-measured its cells inside the parent's draw pass as well,
        // and layout time doubled per nesting level.
        let projected = equation_caches.get(cell_index).and_then(Option::as_ref);
        let measure_cell_equations = can_measure_cell_equations(measure_equations, cell, projected)
            && cell
                .paragraphs
                .iter()
                .any(crate::shape::has_unsized_inline_equation);
        let measured_key = (
            std::ptr::from_ref(cell) as usize,
            content_w.to_bits(),
            page.width_pt.to_bits(),
            page.height_pt.to_bits(),
            measure_cell_equations,
            cell_anchor.map(|a| a.frames.key()),
        );
        // Empty cells skip scratch layout and shaping: content height is zero; add mt+mb below.
        let content_h = if cell.paragraphs.is_empty() {
            0.0
        } else if let Some(&memoized) = store.measured_cells.get(&measured_key) {
            memoized
        } else {
            let mut scratch = PageList {
                width_pt: page.width_pt,
                height_pt: page.height_pt,
                items: Vec::new(),
            };
            let mut scratch_warn = RenderIssueAccumulator::new();
            let measured = layout_box_para_iter(
                doc,
                store,
                &mut scratch,
                cell.paragraphs
                    .iter()
                    .map(|para| (para, BoxParaSelection::All)),
                0.0,
                0.0,
                content_w,
                &mut scratch_warn,
                None,
                None,
                0,
                None,
                None,
                None,
                BoxTextKind::Cell,
                measure_cell_equations,
                equation_caches.get(cell_index).and_then(Option::as_deref),
                notes,
                cell_anchor,
            );
            store.measured_cells.insert(measured_key, measured);
            measured
        };
        content_h_by_cell.push(content_h);
        let needed = content_h + mt + mb;
        let span = (cell.row_span as usize).max(1);
        let end = (r + span).min(rows);
        // The stored height of a merged cell counts in an inline table without saved lines (#987),
        // and where it covers a row nothing else sizes (#1011). Such a row carries no stored
        // height, so the cell is measured below even when it has saved lines: they leave out
        // edited paragraphs.
        // The line of the paragraph that holds the table does not matter: cells without lines in a
        // saved document were edited after the save.
        // ponytail: in a floating or partly cached table it is left out over rows that all have
        // their own height; a file Hangul saved with such a cell would settle it.
        let own = if stored_merged || merged_only.get(r..end).is_some_and(|m| m.contains(&true)) {
            cell.height.to_pt() as f32
        } else {
            0.0
        };
        // Cached cells' stored row heights are Hangul's final geometry. Do not grow them for larger
        // measurements: that shifts all following rows away from the genuine grid.
        // In one measured case an object enlarged a cell by 190pt and moved an entire next-page fragment.
        // Report typed overflow instead so the cause remains visible. Uncached cells, such as
        // authored documents, have no layout-derived stored height; their measurement
        // is the sole evidence, so continue growing those rows.
        //
        // When the cache itself exceeds the stored height, however, that height is only a lower bound.
        // Cache coordinates are the lines Hangul drew: lines ending outside the stored row prove
        // a taller row. Edited cells grow monotonic caches over their pre-edit heights (#245),
        // producing this mismatch; Hangul's HWPX export similarly records declared minima.
        // Fragments separated by v_pos decreases, page-start flags or nonadvancing paragraph starts
        // continue on later pages (#233), so sum their heights. Use the greater of stored height
        // and total cached height as the row floor. Measurements beyond that floor (objects or
        // our wrapping) are reported without growing the row, as before. Continuation fragments
        // follow prior lines in layout_box_para_iter and fit within the row. If our page breaks
        // differ from Hangul's, move the whole row to the next page without losing content.
        let cell_cached = cell
            .paragraphs
            .iter()
            .any(|para| !para.line_segs.is_empty());
        if cell_cached && (r..end).all(|i| row_stored.get(i).copied().unwrap_or(false)) {
            let stored = rows_height(&row_h[r..end], is_inline(table));
            let projected = equation_caches.get(cell_index).and_then(Option::as_deref);
            let floor = stored.max(cell_cache_total(cell, projected) + mt + mb);
            if needed > floor + CELL_CONTENT_OVERFLOW_EPSILON_PT {
                overflow.push(needed - floor);
            }
            if floor <= stored + growth_tolerance {
                continue;
            }
            if span == 1 {
                row_h[r] = row_h[r].max(floor);
            } else {
                spanned.push((r, span, floor));
            }
            continue;
        }
        if span == 1 {
            row_h[r] = row_h[r].max(needed);
        } else {
            spanned.push((r, span, needed.max(own)));
        }
    }
    // For row_span>1, add any deficit in the spanned rows' total height to the final row. Take the
    // cells by their end row, as `lineseg::table_height` does, so a row one of them grew counts for
    // the next one that covers it (#912).
    spanned.sort_by_key(|&(r, span, _)| (r + span).min(rows));
    for (r, span, needed) in spanned {
        let end = (r + span).min(rows);
        let cur = rows_height(&row_h[r..end], is_inline(table));
        if end > r && needed > cur {
            row_h[end - 1] += needed - cur;
        }
    }

    (row_h, content_h_by_cell, overflow)
}

fn report_cell_overflow(warnings: &mut RenderIssueAccumulator, overflow: Vec<f32>) {
    for extra in overflow {
        warnings.push_once(
            RenderIssueCode::TableCellContentOverflow,
            format!("{extra:.0}"),
        );
    }
}

/// Maximum full vertical extent of cells starting at `row`.  A row-spanning
/// cell is drawn once with its whole span height, so fragment packing must
/// keep that extent on a single page.
fn row_span_extent(table: &Table, row: usize, rows: usize, row_h: &[f32]) -> f32 {
    table
        .cells
        .iter()
        .filter(|cell| cell.row as usize == row)
        .map(|cell| {
            let end = (row + usize::from(cell.row_span.max(1))).min(rows);
            row_h[row..end].iter().sum()
        })
        .fold(row_h[row], f32::max)
}

/// The largest cached edge line in a row, including one set of cell margins.
fn cell_edge_line_height(table: &Table, row: usize, last: bool) -> f32 {
    table
        .cells
        .iter()
        .filter(|cell| cell.row as usize == row)
        .filter_map(|cell| {
            let mut lines = cell.paragraphs.iter().flat_map(|para| &para.line_segs);
            let line = if last {
                lines.next_back()
            } else {
                lines.next()
            }?;
            let (_, _, top, bottom) = cell_margins(table, cell);
            Some(line.line_height.max(line.text_height) as f32 / 100.0 + top + bottom)
        })
        .fold(0.0, f32::max)
}

/// CELL-policy table emitter.  It is intentionally separate from the row
/// planner above: a row fragment has a different border contract and its
/// content must be selected from the cached line ranges rather than replaying
/// the whole cell on every page.
#[allow(clippy::too_many_arguments)]
fn layout_table_cell_fragments<'s>(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &Table,
    col_x: &[f32],
    col_w: &[f32],
    row_h: &[f32],
    row_prefix: &[f32],
    content_h_by_cell: &[f32],
    x: f32,
    y: f32,
    top_caption_extent: f32,
    header_rows: usize,
    top_caption: &mut Option<CaptionPrelude>,
    split: &mut Option<&mut TableSplitCtx<'_, 's>>,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    notes: &'s [Note<'s>],
    first_page_notes: &mut Vec<&'s Note<'s>>,
    final_note_reserve: f32,
) -> Option<(f32, bool, f32)> {
    let (body_top, body_bottom, first_body_bottom, fresh_first_bottom) = {
        let ctx = split.as_deref()?;
        let first_line = if first_page_notes.is_empty() {
            0.0
        } else {
            cell_edge_line_height(table, 0, false)
        };
        let minimum_fragment_height = if first_line > 0.0 {
            row_h[0].min(first_line)
        } else {
            row_h[0]
        } + top_caption_extent;
        let (first, fresh_first) = table_first_fragment_bottoms(
            doc,
            store,
            page,
            ctx,
            first_page_notes,
            minimum_fragment_height,
        );
        (ctx.body_top, ctx.body_bottom, first, fresh_first)
    };
    let continuation_bottom = |emitted| {
        if emitted == 0 {
            fresh_first_bottom
        } else {
            body_bottom
        }
    };
    let final_body_bottom = (body_bottom - final_note_reserve).max(body_top);
    let final_current_bottom = (first_body_bottom - final_note_reserve
        + if final_note_reserve > 0.0 && first_body_bottom < body_bottom {
            PAGE_NOTE_SEPARATOR_GAP
        } else {
            0.0
        })
    .max(body_top);
    let final_fit_bottom = |current_bottom: f32, first_page: bool, last: bool| {
        if last && final_note_reserve > 0.0 {
            current_bottom.min(if first_page {
                final_current_bottom
            } else {
                final_body_bottom
            })
        } else {
            current_bottom
        }
    };
    let header_height: f32 = row_h[..header_rows].iter().sum();

    let rows = row_h.len();
    // The #689 probe measured one floating, over-height CELL row with one
    // top-aligned cell. Its source has only text paragraphs and note anchors.
    let render_lines = if rows == 1
        && table.cols == 1
        && row_h[0] > body_bottom - body_top + 0.5
        && table.caption.is_none()
        && let [cell] = table.cells.as_slice()
        && cell.row == 0
        && cell.col == 0
        && cell.row_span == 1
        && cell.col_span == 1
        && cell.vert_align() == 0
    {
        let (ml, mr, _, _) = cell_margins(table, cell);
        cacheless_cell_fragment_lines(
            store,
            doc,
            &cell.paragraphs,
            (col_w[0] - ml - mr).max(4.0),
            notes,
            warnings,
        )
    } else {
        None
    };
    let mut cell_plans: Vec<Option<CellSplitPlan>> = vec![None; table.cells.len()];
    let mut row_group_counts = vec![1usize; rows];
    let mut found_cached_split = false;
    // Page index each row starts on in the planned fragment sequence.  A row
    // span is unsafe only when it crosses one of these planned transitions.
    let mut row_start_page = vec![0usize; rows];
    let mut planned_page = 0usize;
    let mut planned_cursor = y;
    let mut planned_bottom = first_body_bottom;
    let mut planned_emitted_parts = 0usize;

    for row in 0..rows {
        let mut row_cells = Vec::new();
        for (cell_index, cell) in table.cells.iter().enumerate() {
            let start = cell.row as usize;
            let end = (start + usize::from(cell.row_span.max(1))).min(rows);
            if start <= row && row < end {
                row_cells.push((cell_index, cell));
            }
        }
        if row_cells.is_empty() {
            warnings.push(
                RenderIssueCode::TableCellFragmentationIncomplete,
                format!("row={row}:no-cells"),
            );
            return None;
        }

        let final_remaining =
            (final_fit_bottom(planned_bottom, planned_page == 0, true) - planned_cursor).max(0.0);
        let needs_final_split = final_note_reserve > 0.0 && row_h[row] > final_remaining + 0.5;
        let row_crosses_page =
            needs_final_split || planned_cursor + row_h[row] > planned_bottom + 0.5;
        if !row_crosses_page {
            // A row-spanning cell starting here is drawn once with its full
            // span height, so the row may stay on this page only when the
            // whole span extent fits the remaining capacity.
            let span_extent = row_span_extent(table, row, rows, row_h);
            if planned_cursor + span_extent <= planned_bottom + 0.5 {
                row_start_page[row] = planned_page;
                planned_cursor += row_h[row];
                planned_emitted_parts += 1;
                continue;
            }
            let continuation_top = body_top
                + if planned_emitted_parts == 0 {
                    top_caption_extent
                } else if header_rows > 0 && row >= header_rows {
                    header_height
                } else {
                    0.0
                };
            // The emitter cannot break before the very first fragment when
            // the table still sits at the page top, so that case cannot move.
            let can_move =
                planned_emitted_parts > 0 || planned_cursor > body_top + top_caption_extent + 0.5;
            if !can_move
                || span_extent > continuation_bottom(planned_emitted_parts) - continuation_top + 0.5
            {
                // The span fits nowhere this row can be placed: keep the
                // fail-closed contract instead of clipping or splitting it.
                warnings.push(
                    RenderIssueCode::TableCellFragmentationIncomplete,
                    format!("row={row}:row-span-height"),
                );
                return None;
            }
            planned_page += 1;
            row_start_page[row] = planned_page;
            planned_cursor = continuation_top + row_h[row];
            planned_bottom = continuation_bottom(planned_emitted_parts);
            planned_emitted_parts += 1;
            continue;
        }

        let remaining_height = (planned_bottom - planned_cursor).max(0.0);
        let continuation_top = body_top
            + if planned_emitted_parts == 0 {
                top_caption_extent
            } else if header_rows > 0 && row >= header_rows {
                header_height
            } else {
                0.0
            };
        let fresh_first_height =
            (continuation_bottom(planned_emitted_parts) - continuation_top).max(1.0);
        let continuation_height = (body_bottom - continuation_top).max(1.0);
        let final_height = (final_body_bottom - continuation_top).max(1.0);
        let final_group_height = if needs_final_split && row_h[row] <= remaining_height + 0.5 {
            final_height.min(final_remaining)
        } else {
            final_height
        };
        // The blank-remainder contract is the declared row height, decided
        // once per row after all cell plans are known.
        let declared_h: f32 = table
            .cells
            .iter()
            .filter(|cell| cell.row as usize == row && cell.row_span.max(1) == 1)
            .map(|cell| cell.height.to_pt() as f32)
            .fold(0.0, f32::max);
        let mut row_groups = 1usize;
        let mut cells_requiring_boundary = Vec::new();
        let mut row_plan_candidates: Vec<(usize, CellSplitPlan, f32)> = Vec::new();
        for &(cell_index, cell) in &row_cells {
            if cell.row as usize != row || cell.row_span.max(1) != 1 {
                continue;
            }
            let measured = content_h_by_cell.get(cell_index).copied().unwrap_or(0.0);
            let has_cell_payload = cell
                .paragraphs
                .iter()
                .any(|para| !para.chars.is_empty() || !para.controls.is_empty());
            if !has_cell_payload {
                continue;
            }
            let (_, _, mt, mb) = cell_margins(table, cell);
            let needs_boundary = measured + mt + mb > remaining_height + 0.5
                || measured + mt + mb > continuation_height + 0.5;
            if needs_boundary {
                cells_requiring_boundary.push(cell_index);
            }
            let Some(mut plan) = cached_cell_split_plan(
                cell,
                render_lines.as_ref(),
                if render_lines.is_some() {
                    0.0
                } else {
                    measured
                },
                CellFragmentCapacity {
                    current: remaining_height - mt - mb,
                    fresh_first: fresh_first_height - mt - mb,
                    following: continuation_height - mt - mb,
                    final_group: (final_note_reserve > 0.0)
                        .then_some((final_group_height - mt - mb).max(1.0)),
                },
                mt + mb,
            ) else {
                continue;
            };
            for group in &mut plan.groups {
                group.height += mt + mb;
            }
            let cached_height: f32 = plan.groups.iter().map(|group| group.height).sum();
            row_plan_candidates.push((cell_index, plan, cached_height));
        }

        // Pad the declared row-height remainder into at most one plan: the
        // row-height owner with the largest cached fragment sum (first maximum
        // wins ties).  Cached content taller than declared is trusted as-is,
        // and our own re-measured cell height must not manufacture blank
        // continuation area.  Other cells keep their cached content groups and
        // emit Empty selections on continuation fragments, so they never
        // manufacture independent blank pages.
        let mut owner = None;
        for (index, (_, _, cached_height)) in row_plan_candidates.iter().enumerate() {
            if owner.is_none_or(|o: usize| *cached_height > row_plan_candidates[o].2) {
                owner = Some(index);
            }
        }
        if let Some(o) = owner {
            let (cell_index, plan, cached_height) = &mut row_plan_candidates[o];
            let target_h = if declared_h > 0.0 {
                declared_h
            } else {
                row_h[row]
            };
            if target_h > *cached_height {
                // Preserve the declared row height as blank continuation
                // area.  Grow each cached fragment only up to its page
                // capacity; the overflow becomes trailing blank-only
                // fragments that draw background and borders but replay no
                // text or nested objects.
                let mut remainder = target_h - *cached_height;
                let last_index = plan.groups.len() - 1;
                for (index, group) in plan.groups.iter_mut().enumerate() {
                    if remainder <= 0.0 {
                        break;
                    }
                    let capacity = if index == 0 {
                        remaining_height
                    } else {
                        continuation_height
                    };
                    let capacity = if index == last_index && final_note_reserve > 0.0 {
                        capacity.min(if index == 0 {
                            final_group_height
                        } else {
                            final_height
                        })
                    } else {
                        capacity
                    };
                    let grow = remainder.min((capacity - group.height).max(0.0));
                    group.height += grow;
                    remainder -= grow;
                }
                let para_count = table.cells[*cell_index].paragraphs.len();
                let last_v_pos = plan.groups.last().map_or(0, |group| group.first_v_pos);
                while remainder > 0.0 {
                    let height = if final_note_reserve > 0.0 && remainder > final_height {
                        (remainder - final_height).min(continuation_height)
                    } else {
                        remainder.min(continuation_height)
                    };
                    plan.groups.push(CellFragmentGroup {
                        selections: vec![BoxParaSelection::Empty; para_count],
                        first_v_pos: last_v_pos,
                        height,
                        has_content: false,
                    });
                    remainder -= height;
                }
            }
        }
        for (cell_index, plan, _) in row_plan_candidates {
            if !plan.is_usable() {
                continue;
            }
            row_groups = row_groups.max(plan.groups.len());
            cell_plans[cell_index] = Some(plan);
        }

        if row_groups > 1 {
            // A cell that needs a boundary but has no usable multi-fragment
            // plan is drawn whole into fragment 0 (All selections).  That is
            // safe only while its measured content is contained by the
            // planned first fragment; otherwise the required split has no
            // cached geometry and the render is incomplete.  `cell_plans`
            // persists across rows, so the containment height must come only
            // from plans owned by THIS row — an earlier row's taller first
            // fragment must not vouch for a later row.
            let first_part_height = table
                .cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.row as usize == row)
                .filter_map(|(cell_index, _)| {
                    cell_plans[cell_index]
                        .as_ref()
                        .and_then(|plan| plan.groups.first())
                })
                .map(|group| group.height)
                .fold(0.0f32, f32::max)
                .max(1.0);
            let uncontained = cells_requiring_boundary.iter().any(|&cell_index| {
                if cell_plans[cell_index]
                    .as_ref()
                    .is_some_and(|plan| plan.is_usable())
                {
                    return false;
                }
                let cell = &table.cells[cell_index];
                let (_, _, mt, mb) = cell_margins(table, cell);
                let measured = content_h_by_cell.get(cell_index).copied().unwrap_or(0.0);
                measured + mt + mb > first_part_height + 0.5
            });
            if uncontained {
                warnings.push(
                    RenderIssueCode::TableCellFragmentationIncomplete,
                    format!("row={row}:cache"),
                );
                return None;
            }
        }

        if row_groups == 1 {
            // No cached content needs to use the current-page remainder. Let
            // the existing row-boundary planner move this row as a unit.  A
            // span starting here must fit a fresh page as a whole.
            if row_span_extent(table, row, rows, row_h) > fresh_first_height + 0.5 {
                warnings.push(
                    RenderIssueCode::TableCellFragmentationIncomplete,
                    format!("row={row}:boundary"),
                );
                return None;
            }
            planned_page += 1;
            row_start_page[row] = planned_page;
            planned_cursor = continuation_top + row_h[row];
            planned_bottom = continuation_bottom(planned_emitted_parts);
            planned_emitted_parts += 1;
            continue;
        }

        found_cached_split = true;
        row_group_counts[row] = row_groups;
        row_start_page[row] = planned_page;
        for group_index in 0..row_groups {
            let part_height = table
                .cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.row as usize == row)
                .filter_map(|(cell_index, _)| {
                    cell_plans[cell_index]
                        .as_ref()
                        .and_then(|plan| plan.groups.get(group_index))
                        .map(|group| group.height)
                })
                .fold(0.0f32, f32::max)
                .max(1.0);
            let final_group = row + 1 == rows && group_index + 1 == row_groups;
            if planned_cursor + part_height
                > final_fit_bottom(planned_bottom, planned_page == 0, final_group) + 0.5
            {
                planned_page += 1;
                planned_cursor = body_top
                    + if planned_emitted_parts == 0 {
                        top_caption_extent
                    } else if header_rows > 0 && row >= header_rows {
                        header_height
                    } else {
                        0.0
                    };
                planned_bottom = continuation_bottom(planned_emitted_parts);
            }
            if planned_cursor + part_height
                > final_fit_bottom(planned_bottom, planned_page == 0, final_group) + 0.5
            {
                warnings.push(
                    RenderIssueCode::TableCellFragmentationIncomplete,
                    format!("row={row}:fragment={group_index}:height"),
                );
                return None;
            }
            planned_cursor += part_height;
            planned_emitted_parts += 1;
        }
    }
    // A CELL row may fit on a fresh page yet still be split by Hancom to use
    // the space remaining on the current page. Cached line boundaries, not
    // `row_height > full_body_height`, define that Regime-A split.
    if !found_cached_split {
        return None;
    }
    // A row span is unsafe only where it intersects an internally fragmented
    // row or crosses a planned page transition — the fragment emitter draws a
    // spanning cell once, on the page where its first row starts.  Spans that
    // live entirely on one page keep the CELL fragmenting path.
    let unsafe_row_span = table.cells.iter().any(|cell| {
        let start = cell.row as usize;
        let span = usize::from(cell.row_span.max(1));
        if start >= rows || span <= 1 {
            return false;
        }
        let end = (start + span).min(rows);
        row_group_counts[start..end].iter().any(|&count| count > 1)
            || row_start_page[start] != row_start_page[end - 1]
    });
    if unsafe_row_span {
        warnings.push(
            RenderIssueCode::TableCellFragmentationIncomplete,
            b"row-span-with-cell-fragment",
        );
        return None;
    }

    // A local list state advances through body cells exactly once. Replayed
    // headers use a seed so their marker is stable on every continuation.
    let mut cell_ls = crate::list::ListState::default();
    let header_ls_seed = cell_ls.clone();
    let mut cursor = y;
    let mut current_bottom = first_body_bottom;
    let mut emitted_parts = 0usize;
    let mut page_advanced = false;
    let mut final_fragment_top = y;
    for row in 0..rows {
        let group_count = row_group_counts[row];
        // A soft cached reset opens another fragment on the *same* page, so the
        // closing edge must follow the real page crossings, not the group index.
        let mut opened_page = true;
        for group_index in 0..group_count {
            let group_height = |index: usize| {
                table
                    .cells
                    .iter()
                    .enumerate()
                    .filter(|(_, cell)| cell.row as usize == row)
                    .filter_map(|(cell_index, _)| {
                        cell_plans[cell_index]
                            .as_ref()
                            .and_then(|plan| plan.groups.get(index))
                            .map(|group| group.height)
                    })
                    .fold(0.0f32, f32::max)
                    .max(1.0)
            };
            let part_height = if group_count == 1 {
                row_h[row]
            } else {
                group_height(group_index)
            };
            let next_part_height = if group_index + 1 < group_count {
                group_height(group_index + 1)
            } else {
                0.0
            };
            let mut replay_header = false;
            // The page-break decision for an unfragmented row must cover the
            // full extent of any span starting here; the planner already
            // guaranteed that extent fits a fresh page.
            let fit_extent = if group_count == 1 {
                row_span_extent(table, row, rows, row_h)
            } else {
                part_height
            };
            let final_group = row + 1 == rows && group_index + 1 == group_count;
            if cursor + fit_extent
                > final_fit_bottom(current_bottom, !page_advanced, final_group) + 0.5
            {
                let ctx = split.as_deref_mut()?;
                if emitted_parts == 0 && cursor <= body_top + top_caption_extent + 0.5 {
                    warnings.push(
                        RenderIssueCode::TableRowTooTallClipped,
                        format!("cell row={row} fragment={group_index}"),
                    );
                } else if !ctx.break_page(
                    doc,
                    store,
                    page,
                    // The parts drawn on this page end at the cursor; none before the first.
                    if emitted_parts > 0 {
                        cursor
                    } else {
                        f32::NEG_INFINITY
                    },
                    warnings,
                    rec,
                ) {
                    return Some((cursor, page_advanced, final_fragment_top));
                } else {
                    page_advanced = true;
                    opened_page = true;
                    cursor = body_top
                        + if emitted_parts == 0 {
                            top_caption_extent
                        } else {
                            0.0
                        };
                    current_bottom = continuation_bottom(emitted_parts);
                    replay_header = header_rows > 0 && row >= header_rows && emitted_parts > 0;
                }
            }
            if replay_header {
                let mut header_ls = header_ls_seed.clone();
                draw_table_rows(
                    doc,
                    store,
                    page,
                    table,
                    col_x,
                    col_w,
                    row_h,
                    row_prefix,
                    content_h_by_cell,
                    0..header_rows,
                    body_top,
                    &mut header_ls,
                    warnings,
                    rec,
                    false,
                    &[],
                    notes,
                    None,
                );
                cursor = body_top + row_h[..header_rows].iter().sum::<f32>();
                if cursor + part_height > body_bottom + 0.5 {
                    warnings.push(
                        RenderIssueCode::TableRowTooTallClipped,
                        format!("cell row={row} header"),
                    );
                }
            }
            if emitted_parts == 0
                && let Some(ctx) = split.as_deref_mut()
            {
                ctx.page_notes.append(first_page_notes);
            }
            if emitted_parts == 0
                && let Some(prelude) = top_caption.take()
            {
                let caption_y = cursor - prelude.gap - prelude.height;
                for item in prelude.items {
                    page.items.push(translate_item(item, x, caption_y));
                }
            }

            for (cell_index, cell) in table.cells.iter().enumerate() {
                if cell.row as usize != row {
                    continue;
                }
                let plan = cell_plans[cell_index].as_ref();
                let group = plan.and_then(|split_plan| split_plan.groups.get(group_index));
                let selections = if let Some(group) = group {
                    group.selections.clone()
                } else if group_index == 0 {
                    vec![BoxParaSelection::All; cell.paragraphs.len()]
                } else {
                    vec![BoxParaSelection::Empty; cell.paragraphs.len()]
                };
                let v_origin = group.map_or(0, |fragment| fragment.first_v_pos);
                // A spanning cell is drawn once with its full span height.
                // The planner's row-span safety check guarantees the whole
                // span stays on this page.
                let span_end = (row + usize::from(cell.row_span.max(1))).min(rows);
                let cell_height = if span_end > row + 1 {
                    row_h[row..span_end].iter().sum()
                } else {
                    part_height
                };
                // The next fragment breaks the page when it no longer fits, so
                // this one ends at a page boundary. Mirrors the break test above.
                let closes_page = group_index + 1 == group_count
                    || cursor + part_height + next_part_height
                        > final_fit_bottom(
                            current_bottom,
                            !page_advanced,
                            row + 1 == rows && group_index + 2 == group_count,
                        ) + 0.5;
                rec.begin_cell(cell_index, cell, page);
                draw_table_cell_fragment(
                    doc,
                    store,
                    page,
                    table,
                    cell,
                    cell_index,
                    col_x,
                    col_w,
                    cursor,
                    cell_height,
                    content_h_by_cell.get(cell_index).copied().unwrap_or(0.0),
                    selections,
                    render_lines
                        .as_ref()
                        .map(|projection| projection.lines.as_slice()),
                    v_origin,
                    group_count == 1 || group_index == 0,
                    group_count == 1 || group_index + 1 == group_count,
                    opened_page,
                    closes_page,
                    &mut cell_ls,
                    warnings,
                    rec,
                    notes,
                );
                rec.end_segment(page);
            }
            opened_page = false;
            cursor += part_height;
            final_fragment_top = cursor - part_height;
            emitted_parts += 1;
            if let Some(ctx) = split.as_deref_mut() {
                ctx.mark_flow();
            }
        }
    }

    if page_advanced && emitted_parts > 1 {
        warnings.push(
            RenderIssueCode::TableSplitAcrossPages,
            format!("{} rows (cell fragments)", rows),
        );
    }
    Some((cursor, page_advanced, final_fragment_top))
}

#[allow(clippy::too_many_arguments)]
fn draw_table_cell_fragment(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &Table,
    cell: &hwp_model::Cell,
    cell_index: usize,
    col_x: &[f32],
    col_w: &[f32],
    cy: f32,
    ch: f32,
    measured_content_h: f32,
    selections: Vec<BoxParaSelection>,
    render_lines: Option<&[Vec<hwp_model::LineSeg>]>,
    v_origin: i32,
    first_fragment: bool,
    last_fragment: bool,
    opened_page: bool,
    closes_page: bool,
    cell_ls: &mut crate::list::ListState,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    notes: &[Note],
) {
    let c = cell.col as usize;
    if c >= col_w.len() {
        return;
    }
    let cx = col_x[c];
    let cw: f32 = col_w[c..(c + cell.col_span as usize).min(col_w.len())]
        .iter()
        .sum();
    if cw <= 0.0 || ch <= 0.0 {
        return;
    }
    let border_fill = doc
        .header
        .border_fills
        .get((cell.border_fill.0 as usize).saturating_sub(1));
    if let Some(item) = border_fill.and_then(|bf| bg_fill_item(bf, cx, cy, cw, ch))
        && warnings.charge_display_items(1)
    {
        page.items.push(item);
    }

    let (ml, mr, mt, mb) = cell_margins(table, cell);
    let available_h = (ch - mt - mb).max(0.0);
    // Vertical alignment applies to the complete cell, not independently to
    // each continuation fragment. Re-centering every fragment creates a large
    // blank band and can push selected cached lines under the next row.
    let voff = if first_fragment && last_fragment {
        let spare = (available_h - measured_content_h).max(0.0);
        match cell.vert_align() {
            1 => spare * 0.5,
            2 => spare,
            _ => 0.0,
        }
    } else {
        0.0
    };
    if !selections
        .iter()
        .all(|selection| matches!(selection, BoxParaSelection::Empty))
    {
        let _ = layout_box_para_iter(
            doc,
            store,
            page,
            cell.paragraphs.iter().zip(selections),
            cx + ml,
            cy + mt + voff,
            (cw - ml - mr).max(4.0),
            warnings,
            Some(cell_ls),
            None,
            v_origin,
            // The fragment's content bottom bounds `para_shift`: a paragraph
            // the flow floor pushes down may never be drawn outside the cell.
            Some(cy + ch - mb),
            Some(rec),
            None,
            BoxTextKind::Cell,
            false,
            render_lines,
            notes,
            None,
        );
    }

    if let Some(bf) = border_fill {
        // Hangul closes every page's fragment with its own horizontal edge, so a
        // split row reads as a complete box on each page (measured: the oracle
        // draws a full-width rule at both the page-bottom and the continuation
        // top of a split row, where we drew none). Only real page crossings get
        // that edge: a soft cached reset opens another fragment on the same
        // page, and closing it there would rule through the middle of the cell.
        let items = crate::border::border_rectangle_items(
            cx,
            cy,
            cx + cw,
            cy + ch,
            &bf.sides,
            [
                true,
                true,
                first_fragment || opened_page,
                last_fragment || closes_page,
            ],
        );
        if warnings.charge_display_items(items.len()) {
            page.items.extend(items);
        }
        // Diagonals describe the complete cell, so emit them only on the
        // first fragment; continuation fragments carry the four-sided frame.
        if first_fragment {
            let (slash, backslash) = diagonal_dirs(bf.attr);
            if (slash || backslash) && bf.diagonal.is_visible() {
                let mut dirs = Vec::with_capacity(2);
                if backslash {
                    dirs.push((cx, cy, cx + cw, cy + ch));
                }
                if slash {
                    dirs.push((cx, cy + ch, cx + cw, cy));
                }
                for (dx1, dy1, dx2, dy2) in dirs {
                    let items = crate::border::border_line_items(dx1, dy1, dx2, dy2, &bf.diagonal);
                    if warnings.charge_display_items(items.len()) {
                        page.items.extend(items);
                    }
                }
            }
        }
    }
    let _ = cell_index;
}

/// Draw one row-range fragment. `base_y + row_prefix[r]` is the row top.
/// The planner guarantees that the range never cuts through a row span.
#[allow(clippy::too_many_arguments)]
fn draw_table_rows(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    table: &Table,
    col_x: &[f32],
    col_w: &[f32],
    row_h: &[f32],
    row_prefix: &[f32],
    content_h_by_cell: &[f32],
    range: std::ops::Range<usize>,
    base_y: f32,
    cell_ls: &mut crate::list::ListState,
    warnings: &mut RenderIssueAccumulator,
    rec: &mut SegmentRecorder,
    measure_equations: bool,
    equation_caches: &[Option<ProjectedCellLines>],
    notes: &[Note],
    cell_anchor: Option<&crate::gso::AnchorCtx>,
) {
    let cols = col_w.len();
    let rows = row_h.len();
    for (ci, cell) in table.cells.iter().enumerate() {
        let (c, r) = (cell.col as usize, cell.row as usize);
        if c >= cols || r >= rows || !range.contains(&r) {
            continue; // `layout_table` already reported this out-of-grid cell.
        }
        let cx = col_x[c];
        let cy = base_y + row_prefix[r];
        let cw: f32 = col_w[c..(c + cell.col_span as usize).min(cols)]
            .iter()
            .sum();
        let span_end = (r + (cell.row_span as usize).max(1)).min(rows);
        if span_end > range.end {
            debug_assert!(false, "fragment cut through row span at {r}:{c}");
            warnings.push(RenderIssueCode::InvalidTableCellOmitted, format!("{r}:{c}"));
            continue;
        }
        // The bottom of a cell merged over rows of an inline table is the row boundary its
        // neighbours use (#987).
        let ch: f32 = if span_end - r > 1 && is_inline(table) {
            row_prefix[span_end] - row_prefix[r]
        } else {
            row_h[r..span_end].iter().sum()
        };

        rec.begin_cell(ci, cell, page);

        let border_fill = doc
            .header
            .border_fills
            .get((cell.border_fill.0 as usize).saturating_sub(1));

        // 1) Background.
        if let Some(item) = border_fill.and_then(|bf| bg_fill_item(bf, cx, cy, cw, ch)) {
            if !warnings.charge_display_items(1) {
                rec.end_segment(page);
                return;
            }
            page.items.push(item);
        }

        // 2) Content: cell margins and vertical alignment (list_attr bits5-6: top/center/bottom = 0/1/2).
        // Use the measurement pass's content height to calculate the remaining-space offset.
        let (ml, mr, mt, mb) = cell_margins(table, cell);
        let content_h = content_h_by_cell.get(ci).copied().unwrap_or(0.0);
        let avail = (ch - mt - mb - content_h).max(0.0);
        let voff = match cell.vert_align() {
            1 => avail * 0.5,
            2 => avail,
            _ => 0.0,
        };
        layout_box_para_iter(
            doc,
            store,
            page,
            cell.paragraphs
                .iter()
                .map(|para| (para, BoxParaSelection::All)),
            cx + ml,
            cy + mt + voff,
            (cw - ml - mr).max(4.0),
            warnings,
            Some(cell_ls), // Render pass: draw cell list markers.
            None,
            0,
            // Same bound as the fragment emitter: a floor-pushed paragraph
            // must stay inside the cell instead of running into the row below.
            Some(cy + ch - mb),
            Some(rec),
            None,
            BoxTextKind::Cell,
            can_measure_cell_equations(
                measure_equations,
                cell,
                equation_caches.get(ci).and_then(Option::as_ref),
            ),
            equation_caches.get(ci).and_then(Option::as_deref),
            notes,
            cell_anchor,
        );

        // 3) Borders (left, right, top, bottom).
        if let Some(bf) = border_fill {
            let items = crate::border::border_rectangle_items(
                cx,
                cy,
                cx + cw,
                cy + ch,
                &bf.sides,
                [true; 4],
            );
            if !warnings.charge_display_items(items.len()) {
                rec.end_segment(page);
                return;
            }
            page.items.extend(items);

            // 4) Diagonals: draw only when slash/backSlash bits are set; merged cells span the full area.
            // The diagonal line provides style/color only; without direction bits, draw nothing.
            let (slash, backslash) = diagonal_dirs(bf.attr);
            if (slash || backslash) && bf.diagonal.is_visible() {
                // Emit backslash before slash and preserve compound/dashed styles (GG-24).
                let mut dirs = Vec::with_capacity(2);
                if backslash {
                    dirs.push((cx, cy, cx + cw, cy + ch));
                }
                if slash {
                    dirs.push((cx, cy + ch, cx + cw, cy));
                }
                for (dx1, dy1, dx2, dy2) in dirs {
                    let items = crate::border::border_line_items(dx1, dy1, dx2, dy2, &bf.diagonal);
                    if !warnings.charge_display_items(items.len()) {
                        rec.end_segment(page);
                        return;
                    }
                    page.items.extend(items);
                }
            }
        }
        rec.end_segment(page);
    }
}

/// BORDER_FILL attribute bits indicating whether to draw slash `/` or backslash `\\` diagonals.
/// slash uses bits2-4, backSlash bits5-7; both zero means no diagonals.
fn diagonal_dirs(attr: u16) -> (bool, bool) {
    let slash = (attr >> 2) & 0x7 != 0;
    let backslash = (attr >> 5) & 0x7 != 0;
    (slash, backslash)
}

/// Lay out paragraphs inside a box/cell; origin is the text area's top-left corner (pt).
/// Cell lineseg v_pos is relative to the cell text-area top, matching the body model.
#[allow(clippy::too_many_arguments)]
fn layout_box_paragraphs(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    paras: &[Paragraph],
    origin_x: f32,
    origin_y: f32,
    width: f32,
    warnings: &mut RenderIssueAccumulator,
    text_kind: BoxTextKind,
    page_number: Option<u32>,
) -> f32 {
    layout_box_para_iter(
        doc,
        store,
        page,
        paras.iter().map(|para| (para, BoxParaSelection::All)),
        origin_x,
        origin_y,
        width,
        warnings,
        None,
        page_number,
        0,
        None,
        // This wrapper serves headers, footers, notes and captions.
        // These lists have no segment in the envelope `--segments v2` emits by default
        // (notes and captions never, headers and footers unless asked for), so a row would join
        // to nothing. Cell measurement calls layout_box_para_iter directly with no recorder.
        None,
        None,
        text_kind,
        false,
        None,
        &[],
        None,
    )
}

/// A cached cell fragment selects a contiguous range of line segments from
/// each paragraph.  `Empty` is deliberately distinct from `All`: a paragraph
/// can own a nested object, but must not be replayed on every continuation
/// page merely because its text was split there.
#[derive(Debug, Clone)]
enum BoxParaSelection {
    All,
    Segments(std::ops::Range<usize>),
    Empty,
}

#[derive(Clone, Copy)]
enum BoxTextKind {
    Cell,
    /// A header or footer. `measured`: its cache-less list gets synthesized lines, as a cell's.
    Furniture {
        measured: bool,
    },
    TextBox,
    Other,
}

/// Project only the single-line cell paragraphs measured in the Hancom #689
/// resaves. They advance by before-space, the stored line advance and after-space.
fn cacheless_cell_fragment_lines(
    store: &mut FontStore,
    doc: &Document,
    paragraphs: &[Paragraph],
    width: f32,
    notes: &[Note<'_>],
    warnings: &mut RenderIssueAccumulator,
) -> Option<CellRenderLines> {
    if paragraphs.iter().any(|para| {
        para.chars.is_empty()
            || !para.line_segs.is_empty()
            || para.controls.iter().any(|control| {
                !matches!(control, Control::Generic(g) if matches!(&g.ctrl_id, b"fn  " | b"en  "))
            })
    }) {
        return None;
    }
    let width_hu = (width * 100.0).round() as i32;
    let mut v = 0i32;
    let mut projection = CellRenderLines {
        lines: Vec::with_capacity(paragraphs.len()),
        space_before: Vec::with_capacity(paragraphs.len()),
    };
    for para in paragraphs {
        let shape = doc.header.para_shapes.get(para.para_shape.0 as usize);
        // Plain line synthesis does not reserve the painted list marker's advance.
        if shape.is_some_and(|shape| shape.head_type() != 0) {
            return None;
        }
        let before = crate::lineseg::list_space_before(doc, para);
        v = v.saturating_add(before);
        let lines = crate::lineseg::compute_box_linesegs(
            store, doc, para, width_hu, true, &mut v, warnings,
        );
        let [line] = lines.as_slice() else {
            return None;
        };
        let marks = footnote::para_marks(notes, para);
        if !marks.is_empty() {
            // The plain cache synthesis omits note markers. Check the actual
            // paint items against the same post-indent width before using it.
            let mut items = crate::shape::shape_range_notes(
                store,
                doc,
                para,
                (0, para.wchar_len()),
                &marks,
                warnings,
            );
            let geom = para_geometry(doc, para);
            let (indent, _) = line_indents(&geom, 0.0);
            let available = ((line.seg_width as f32 / 100.0).min(width) - indent).max(1.0);
            // The projection is one line, so the first-line term is already met; the other two
            // are the paragraph's (#898). Anything else keeps the line-start origin, and the
            // measured line stays `Some` when its inset is zero.
            let align = shape.map_or(0, |shape| shape.alignment());
            let inset = shape
                .is_some_and(|shape| crate::tab::column_edge_paragraph(shape, align))
                .then_some(geom.left + indent);
            if cached_line_width(&mut items, &crate::tab::tab_stops(doc, para), false, inset)
                > available
            {
                return None;
            }
        }
        v = v.saturating_add(crate::lineseg::list_space_after(doc, para));
        projection.lines.push(lines);
        projection.space_before.push(before);
    }
    Some(projection)
}

/// Iterator form of `layout_box_paragraphs`; it also accepts a column fragment.
///
/// A cached lineseg `v_pos` is honoured exactly as Hancom stored it and is never
/// pulled down to the flow cursor: pulling it down accumulates per-line drift in
/// a tall text box until the content runs off the page. `flow_floor` is a lower
/// bound only, raised (never lowered) so that a following cached paragraph cannot
/// land on top of content already placed.
///
/// The floor advances in two ways. Flow-placed content raises it as it is
/// emitted: a fallback paragraph without a cache, a nested table or image, and a
/// line whose re-wrap pushed it below the position its cache claims. On top of
/// that it advances once at the end of every paragraph, to that paragraph's
/// content bottom. That per-paragraph raise is what keeps a paragraph whose
/// cached `v_pos` restarts at zero from landing on the previous paragraph
/// (#222); for the cell-cumulative caches genuine Hancom files carry it is a
/// no-op, because the next paragraph already starts below that bottom.
///
/// A paragraph the floor does push down moves as a whole, by the single offset
/// its first line needs (`para_shift`), so its own line spacing survives.
/// Clamping each of its lines to the floor separately would fold them onto one
/// baseline, which is the overlap this guard exists to remove.
///
/// `content_limit` is the bottom of the container the caller owns (a table
/// cell or cell fragment; `None` for a text box, a header/footer, and the
/// measurement pass, which have no such edge). It bounds the shift only: a
/// line the shift would push past that edge is clipped and reported as
/// `TableCellContentOverflow` instead of being painted over the row below or
/// over the footer. A cached line that already overflows where Hancom stored
/// it is left alone, because a stored row height is never grown here and the
/// measurement pass already reports that overflow.
#[allow(clippy::too_many_arguments)]
fn layout_box_para_iter<'a>(
    doc: &Document,
    store: &mut FontStore,
    page: &mut PageList,
    paras: impl Iterator<Item = (&'a Paragraph, BoxParaSelection)> + Clone,
    origin_x: f32,
    origin_y: f32,
    width: f32,
    warnings: &mut RenderIssueAccumulator,
    mut list_state: Option<&mut crate::list::ListState>,
    page_number: Option<u32>,
    v_origin: i32,
    content_limit: Option<f32>,
    // `Some` for a table cell's paragraphs and a drawing object's text, whose paths the recorder
    // derives from the open cell or paragraph. Every other box passes `None`, each call site
    // saying why.
    mut rec: Option<&mut SegmentRecorder>,
    // For a drawing object's text: the object's control index in the enclosing paragraph and
    // the position, across all of its lists, of the first paragraph laid out here. `None`
    // records the paragraphs as a cell's.
    drawing: Option<(usize, usize)>,
    text_kind: BoxTextKind,
    measure_equations: bool,
    adjusted_cache: Option<&[Vec<hwp_model::LineSeg>]>,
    notes: &[Note],
    // Phase B (#633, row Q7): the outer body paragraph's anchor, `nested` set, for a cell or a
    // text box of a top-level body paragraph. `None` everywhere else (headers, footers, notes,
    // captions, containers, and cells of a table that splits or moves).
    anchor: Option<&crate::gso::AnchorCtx>,
) -> f32 {
    // A cell's paragraphs are the only box content whose tabs #898 measures from the column
    // edge; a text box, a caption, a header, a footer and a note keep the line-start origin.
    let cell_paragraphs = matches!(text_kind, BoxTextKind::Cell);
    let mut content_bottom = origin_y;
    // Only flow-placed content raises this floor; saved cache positions stay authoritative.
    let mut flow_floor = origin_y;
    let mut uncached_next_v = v_origin;
    // A mixed list still uses its saved cache and existing flow-floor contract.
    // Only wholly cache-less lists receive ephemeral synthesized geometry.
    let synthesize_uncached = (cell_paragraphs
        || matches!(text_kind, BoxTextKind::Furniture { measured: true }))
        && paras.clone().all(|(para, _)| para.line_segs.is_empty());
    // Enumerated before the `Empty` skip: the index is the paragraph's own position in the
    // cell, which is what the envelope's path component for it is.
    for (para_index, (para, selection)) in paras.enumerate() {
        if matches!(selection, BoxParaSelection::Empty) {
            continue;
        }
        if let Some(rec) = rec.as_deref_mut() {
            match drawing {
                Some((control_index, first)) => {
                    rec.begin_drawing_paragraph(control_index, first + para_index, para, page)
                }
                None => rec.begin_cell_paragraph(para_index, para, page),
            }
        }
        // A header or footer draws these pictures from its box, so they leave the paragraph blank.
        let blank = para.chars.is_empty()
            || (matches!(text_kind, BoxTextKind::Furniture { .. })
                && crate::gso::only_pictures(para, |control| {
                    furniture_picture(doc, control, (0.0, 0.0), (0.0, 0.0, 0.0, 0.0)).is_some()
                }));
        let projected_lines = adjusted_cache.and_then(|lines| lines.get(para_index));
        let saved_lines = projected_lines.map_or(para.line_segs.as_slice(), Vec::as_slice);
        let inline_table = match text_kind {
            BoxTextKind::Cell | BoxTextKind::TextBox => inline_table_in_text(
                doc,
                store,
                page,
                para,
                saved_lines,
                width,
                page.height_pt,
                notes,
            ),
            BoxTextKind::Furniture { .. } | BoxTextKind::Other => None,
        };
        let inline_shape = inline_table.as_ref().map(InlineTable::shape);
        let mut synthesized;
        let was_uncached = para.line_segs.is_empty();
        // Keep the stored geometry of text boxes when measuring equations.
        let measure_equations = measure_equations && (cell_paragraphs || was_uncached);
        let line_segs = if let Some(lines) = projected_lines {
            lines.as_slice()
        } else if synthesize_uncached
            && inline_table.is_none()
            && !blank
            && !(measure_equations && crate::shape::has_unsized_inline_equation(para))
        {
            // Keep the logical cursor separate from the painted floor. A short
            // fixed advance can put the next start inside the previous line.
            // Apply space-before once, then let para_shift clamp the result
            // exactly as it does for a saved line.
            let mut v =
                uncached_next_v.saturating_add(crate::lineseg::list_space_before(doc, para));
            synthesized = crate::lineseg::compute_box_linesegs(
                store,
                doc,
                para,
                (width * 100.0).round() as i32,
                cell_paragraphs,
                &mut v,
                warnings,
            );
            // Keep the cursor from the same lines we draw, including B24 picture growth.
            if cell_paragraphs {
                crate::lineseg::raise_inline_picture_line(para, &mut synthesized, &mut v);
            }
            uncached_next_v = v;
            synthesized.as_slice()
        } else {
            para.line_segs.as_slice()
        };
        let mut para_top: Option<f32> = None;
        let marks = footnote::para_marks(notes, para);
        let tabs = crate::tab::tab_stops(doc, para);
        // Do not advance a list counter for a completely empty box paragraph.
        let marker = if line_segs.is_empty() && blank {
            None
        } else {
            list_state
                .as_deref_mut()
                .and_then(|ls| ls.marker_for_render(doc, para))
        };

        if line_segs.is_empty() {
            if blank {
                // An empty cacheless paragraph still owns the one line synthesis writes for it
                // (#422). It is not synthesized here, so it stays out of the list counter and
                // draws no marker, but it has to contribute that line: its own line bottom is
                // what the row measures, including when it is the last paragraph, and the
                // transient cursor steps by its line spacing for whatever follows.
                let metrics = crate::lineseg::paragraph_metrics(doc, para);
                if synthesize_uncached {
                    uncached_next_v = uncached_next_v
                        .saturating_add(crate::lineseg::list_space_before(doc, para));
                    let line_bottom = origin_y
                        + (uncached_next_v.saturating_add(metrics.height) - v_origin) as f32
                            / 100.0;
                    content_bottom = line_bottom.max(flow_floor + metrics.height as f32 / 100.0);
                    uncached_next_v = uncached_next_v.saturating_add(metrics.advance);
                } else {
                    content_bottom += metrics.height as f32 / 100.0;
                }
            } else {
                let end = para.wchar_len();
                let items = shape_range_flow(
                    store,
                    doc,
                    para,
                    (0, end),
                    &mut CharCursor::default(),
                    &marks,
                    page_number,
                    measure_equations,
                    inline_shape,
                    warnings,
                );
                let max_size = items_max_size(&items).unwrap_or(10.0);
                let geom = para_geometry(doc, para);
                let left = origin_x + geom.left;
                let avail = (width - geom.left - geom.right).max(4.0);
                let baseline_y = content_bottom + geom.spacing_top + max_size * 1.2;
                para_top = Some(content_bottom + geom.spacing_top);
                let marker_start = page.items.len();
                let mut marker_advance = 0.0;
                if let Some(m) = &marker {
                    marker_advance = render_list_marker(
                        page,
                        store,
                        doc,
                        m,
                        (left, baseline_y, own_size(doc, para, &items)),
                        warnings,
                    );
                    if let Some(rec) = rec.as_deref_mut() {
                        rec.marker_drawn(page);
                    }
                }
                // First-line/hanging indent follows the body fallback rules.
                // Do not reduce wrap width; cap extreme positive values to protect narrow cells.
                let (first_indent, rest_indent) = line_indents(&geom, marker_advance);
                let first_indent = first_indent.min(avail * 0.8);
                let rest_indent = rest_indent.min(avail * 0.8);
                let align = doc
                    .header
                    .para_shapes
                    .get(para.para_shape.0 as usize)
                    .map_or(1, |p| p.alignment());
                // #898 measures a tab stop from the column's left edge in a table cell's first
                // line of a left-aligned or justified paragraph only. A caption, a text box, a
                // header, a footer and a note keep the line-start origin every tab had before it.
                let column_edge = cell_paragraphs
                    && doc
                        .header
                        .para_shapes
                        .get(para.para_shape.0 as usize)
                        .is_some_and(|ps| crate::tab::column_edge_paragraph(ps, align));
                let mut lines = Vec::new();
                let record_lines = inline_table.is_some()
                    || (measure_equations && crate::shape::has_unsized_inline_equation(para));
                let last_y = place_cacheless_paragraph(
                    page,
                    items,
                    left,
                    column_edge.then_some(origin_x),
                    baseline_y,
                    avail,
                    max_size * 1.6,
                    align,
                    false,
                    &tabs,
                    first_indent,
                    rest_indent,
                    &doc.header.border_fills,
                    record_lines.then_some(&mut lines),
                    warnings,
                );
                if marker.is_some()
                    && let Some(first) = lines.first_mut()
                {
                    first.start = marker_start;
                }
                let extra = reserve_inline_lines(page, &mut lines, max_size);
                content_bottom = last_y + max_size * 0.4 + extra + geom.spacing_bottom;
                if let Some(table) = &inline_table {
                    let mut disabled = SegmentRecorder::disabled();
                    for line in &lines {
                        if let Some(x) = line.table_x {
                            let bottom = draw_inline_table(
                                doc,
                                store,
                                page,
                                table,
                                x,
                                line.baseline - line.ascent(max_size),
                                warnings,
                                rec.as_deref_mut().unwrap_or(&mut disabled),
                                measure_equations,
                            );
                            content_bottom = content_bottom.max(bottom);
                        }
                    }
                }
            }
            // Uncached paragraphs use flow layout; raise the floor so later cached paragraphs cannot overlap.
            flow_floor = flow_floor.max(content_bottom);
        } else {
            let last_content = last_content_seg_in(para, line_segs);
            let selected = match &selection {
                BoxParaSelection::All => 0..line_segs.len(),
                BoxParaSelection::Segments(range) => {
                    range.start.min(line_segs.len())..range.end.min(line_segs.len())
                }
                BoxParaSelection::Empty => unreachable!("empty selections are skipped above"),
            };
            if para.chars.is_empty() {
                // An empty paragraph's cache carries the one line synthesis writes for it, but
                // every segment of it is zero length, so the loop below skips it and the row
                // measured as if the blank were not there: a trailing blank stopped adding its
                // line, and a cell holding only an empty paragraph collapsed to its margins and
                // stored minimum. Its line bottom is the paragraph's whole contribution (#422
                // review P2), taken at the same floor the placed lines below obey.
                if let Some(seg) = line_segs.last() {
                    let gap_pt = seg.baseline_gap as f32 / 100.0;
                    let v_pos = seg.v_pos.saturating_sub(v_origin);
                    let stored = origin_y + v_pos.saturating_add(seg.baseline_gap) as f32 / 100.0;
                    let baseline_y = stored.max(flow_floor + gap_pt);
                    content_bottom = content_bottom
                        .max(baseline_y + (seg.line_height as f32 / 100.0 - gap_pt).max(0.0));
                }
            }
            // A paragraph whose cached position starts above the flow floor is
            // moved down as a whole, by the one offset its first line needs.
            // Clamping each line to the floor on its own would fold every line
            // of the paragraph onto the floor and re-create the overlap this
            // guard exists to remove (#222). Zero for a well-formed cache.
            let para_shift = line_segs.get(selected.start).map_or(0.0, |first| {
                let v_pos = first.v_pos.saturating_sub(v_origin);
                let stored = origin_y + v_pos.saturating_add(first.baseline_gap) as f32 / 100.0;
                (flow_floor + first.baseline_gap as f32 / 100.0 - stored).max(0.0)
            });
            // A cached run that restarts inside the paragraph is Hancom continuing
            // the cell on a later page (#233). It follows the previous line instead
            // of being painted over the paragraph's first run; the offset is the
            // one its first line needs, so the run keeps its own line spacing.
            let mut run_shift = 0.0f32;
            let mut previous_v: Option<i32> = None;
            let mut cursor = CharCursor::default();
            for i in selected {
                let seg = &line_segs[i];
                let line_start = seg.text_start;
                let line_end = line_segs
                    .get(i + 1)
                    .map_or_else(|| para.wchar_len(), |next| next.text_start);
                if line_end <= line_start {
                    continue;
                }
                let gap_pt = seg.baseline_gap as f32 / 100.0;
                let v_pos = seg.v_pos.saturating_sub(v_origin);
                let stored = origin_y + v_pos.saturating_add(seg.baseline_gap) as f32 / 100.0;
                if previous_v.is_some_and(|previous| seg.v_pos < previous) {
                    run_shift = run_shift.max(content_bottom + gap_pt - stored - para_shift);
                }
                previous_v = Some(seg.v_pos);
                let shift = para_shift + run_shift;
                // Respect cached v_pos, shifting only above the flow floor rather than forcing the flow cursor.
                // para_shift moves the entire paragraph equally, preserving its line spacing.
                let baseline_y = (stored + shift).max(flow_floor + gap_pt);
                // Fail closed on a shift that would leave the container: the
                // line is clipped rather than painted over the row below or
                // over the footer, and the loss is reported (#222 follow-up).
                // Only a shifted line is checked - a cached line that overflows
                // where Hancom stored it keeps the established contract that a
                // stored row height is never grown, and is already reported by
                // the measurement pass.
                if shift > 0.0
                    && let Some(limit) = content_limit
                    && baseline_y - gap_pt + seg.line_height.max(seg.text_height) as f32 / 100.0
                        > limit + CELL_CONTENT_OVERFLOW_EPSILON_PT
                {
                    warnings.push_once(
                        RenderIssueCode::TableCellContentOverflow,
                        format!("shift-clipped {:.0}", baseline_y - gap_pt - limit),
                    );
                    continue;
                }
                let mut items = shape_range_flow(
                    store,
                    doc,
                    para,
                    (line_start, line_end),
                    &mut cursor,
                    &marks,
                    page_number,
                    measure_equations,
                    inline_shape,
                    warnings,
                );
                // The following cached line already owns this break. Advancing
                // here as well would raise flow_floor and push each subsequent
                // line below its saved position: into the next row of a table
                // (#884), or past the bottom of a shape (#879).
                if i + 1 < line_segs.len()
                    && matches!(items.last(), Some(InlineItem::LineBreak(next)) if *next == line_end)
                {
                    items.pop();
                }
                fit_cached_equations(&mut items, gap_pt, seg.line_height as f32 / 100.0 - gap_pt);

                // Alignment uses width after subtracting indent, so compute it below after resolving indent.
                let seg_width_pt = (seg.seg_width as f32 / 100.0).min(width);
                let align = doc
                    .header
                    .para_shapes
                    .get(para.para_shape.0 as usize)
                    .map_or(0, |ps| ps.alignment());
                // #898 measures a tab stop from the cell content's edge in a cell paragraph's
                // first line of a left-aligned or justified paragraph only. A caption, a text
                // box, a header, a footer and a note keep the line-start origin.
                let column_edge = cell_paragraphs && measured_from_cell_edge(doc, para);

                let first_selected = match &selection {
                    BoxParaSelection::All => i == 0,
                    BoxParaSelection::Segments(range) => i == range.start,
                    BoxParaSelection::Empty => false,
                };
                let box_x = origin_x + seg.col_start as f32 / 100.0;
                let mut marker_advance = 0.0;
                if first_selected {
                    para_top = Some(baseline_y - gap_pt);
                    if let Some(m) = &marker {
                        let size = own_size(doc, para, &items);
                        marker_advance = render_list_marker(
                            page,
                            store,
                            doc,
                            m,
                            (box_x, baseline_y, size),
                            warnings,
                        );
                        // Every fragment of a split cell paragraph redraws its marker, so
                        // without this each fragment's range would reach back to 0 and the
                        // paragraph's rows would overlap (D-09).
                        if let Some(rec) = rec.as_deref_mut() {
                            rec.marker_drawn(page);
                        }
                    }
                }
                // col_start contains only the left margin; apply first-line/hanging indent here.
                let geom = para_geometry(doc, para);
                let (first_indent, rest_indent) = line_indents(&geom, marker_advance);
                let indent = if i == 0 { first_indent } else { rest_indent };
                // A tab stop is measured from the cell content's left edge, and this line starts
                // `col_start` plus its own indent past that edge (#898) - on the paragraph's
                // first line only, every later line keeping the line-start origin. The measured
                // line is `Some` even when that sum is zero: it can start on the edge.
                let tab_inset =
                    (i == 0 && column_edge).then(|| seg.col_start as f32 / 100.0 + indent);
                let natural_width =
                    cached_line_width(&mut items, &tabs, i + 1 < line_segs.len(), tab_inset);
                // Align and wrap within the post-indent width so the right edge does not move.
                let text_width = (seg_width_pt - indent).max(1.0);
                let shift = align_line(
                    &mut items,
                    align,
                    text_width,
                    natural_width,
                    i == last_content,
                );
                let x = box_x + indent + shift;
                // Match the body path's rule (CACHE_OVERFLOW_TOLERANCE).
                let wrap_width = if line_segs.len() == 1
                    && natural_width > text_width * CACHE_OVERFLOW_TOLERANCE
                {
                    text_width.max(4.0)
                } else {
                    f32::INFINITY
                };
                let line_advance = seg
                    .line_height
                    .saturating_add(seg.line_spacing)
                    .max(seg.line_height) as f32
                    / 100.0;

                let mut lines = Vec::new();
                if let Some(capture) = &mut warnings.tab_placements {
                    capture.begin_range(para, line_start);
                }
                let last_y = place_wrapped(
                    page,
                    items,
                    x,
                    (i == 0 && column_edge).then_some(origin_x),
                    baseline_y,
                    wrap_width,
                    line_advance,
                    false,
                    &tabs,
                    0.0, // The line offset is already included in x.
                    &doc.header.border_fills,
                    inline_shape.map(|_| &mut lines),
                    warnings,
                    None,
                );
                if let Some(capture) = &mut warnings.tab_placements {
                    capture.end_range();
                }
                let text_bottom = last_y + (seg.line_height as f32 / 100.0 - gap_pt).max(0.0);
                content_bottom = text_bottom;
                if let Some(table) = &inline_table {
                    let mut disabled = SegmentRecorder::disabled();
                    for line in &lines {
                        if let Some(x) = line.table_x {
                            let bottom = draw_inline_table(
                                doc,
                                store,
                                page,
                                table,
                                x,
                                line.baseline - gap_pt,
                                warnings,
                                rec.as_deref_mut().unwrap_or(&mut disabled),
                                measure_equations,
                            );
                            content_bottom = content_bottom.max(bottom);
                        }
                    }
                }
                // If our wrapping extends below the saved line (such as additional wrapping within
                // a single-segment paragraph), raise the flow floor to prevent later cache overlap.
                // Multiple segments use wrap_width=INFINITY, so last_y == baseline_y and the floor stays unchanged.
                if last_y > baseline_y || content_bottom > text_bottom {
                    flow_floor = flow_floor.max(content_bottom);
                }
            }
        }

        // Nested tables/images inside cells: raise the flow floor when objects extend the bottom.
        // A nested object belongs to the first fragment that contains this
        // paragraph.  Rendering it for every selected line range would
        // duplicate the object on continuation pages.
        let render_objects = match &selection {
            BoxParaSelection::All => true,
            BoxParaSelection::Segments(range) => range.start == 0,
            BoxParaSelection::Empty => false,
        };
        let before_objects = content_bottom;
        if render_objects {
            let mut disabled = SegmentRecorder::disabled();
            let (objects_bottom, _no_split, _, _) = layout_para_objects(
                doc,
                store,
                page,
                para,
                origin_x,
                para_top.unwrap_or(content_bottom),
                content_bottom,
                width,
                (origin_x, origin_y), // Nested shapes are relative to this box's own origin.
                None,                 // No B11 in nested lists (#410).
                anchor,
                None, // Nested objects inside a cell/text box do not cross pages.
                warnings,
                // A recorded paragraph's own tables, bookmarks and drawing objects nest under
                // its open span; any other box records nothing, so neither do its objects.
                match rec.as_deref_mut() {
                    Some(rec) => rec,
                    None => &mut disabled,
                },
                measure_equations,
                notes,
                inline_table.as_ref().map(|table| table.index),
                // The nested probe measured a cell; a text box's inner band is unmeasured, so
                // headers, footers, notes, captions and containers keep today's placement.
                match text_kind {
                    BoxTextKind::Cell => BandCarrier::Cell,
                    BoxTextKind::Furniture { .. } => BandCarrier::Furniture,
                    BoxTextKind::TextBox | BoxTextKind::Other => BandCarrier::Off,
                },
                None,
            );
            content_bottom = objects_bottom;
            if content_bottom > before_objects {
                flow_floor = flow_floor.max(content_bottom);
            }
        }
        if let Some(rec) = rec.as_deref_mut() {
            rec.end_segment(page);
        }

        // End of a paragraph: the next one may not start above what this one
        // occupies. Documents whose cached v_pos restarts at 0 per paragraph
        // would otherwise stack every paragraph of a cell on the first one
        // (#222). No-op for cell-cumulative caches, which already sit below.
        flow_floor = flow_floor.max(content_bottom);
        if synthesize_uncached && was_uncached && projected_lines.is_none() {
            // Match fill_list for measured lists (#933, #950). Generic wrapping
            // already includes spacing. Saved and projected positions stand alone.
            if !line_segs.is_empty() || blank {
                uncached_next_v =
                    uncached_next_v.saturating_add(crate::lineseg::list_space_after(doc, para));
            }
            // Generic wrapping and detached objects can occupy space outside
            // the measured line (#738). Carry that extra extent forward,
            // without using a clamped text baseline as the logical cursor.
            if content_bottom > before_objects || (line_segs.is_empty() && !blank) {
                let bottom = ((content_bottom - origin_y) * 100.0).round() as i32;
                uncached_next_v = uncached_next_v.max(v_origin.saturating_add(bottom));
            }
        }
    }
    content_bottom
}

/// Column widths in pt that draw every cell at its stored width, or `None` when there are none:
/// two cells put a border in different places, a border some cell uses is tied to no other row, or
/// the order of the borders is broken.
///
/// Each cell says that its right border lies its width after its left border. Following those
/// relations from the left edge of the table places the borders; one that no cell uses is spread
/// equally between its neighbours, as no saved width tells where it lies.
fn agreed_col_widths(table: &Table, cols: usize) -> Option<Vec<f32>> {
    /// Saved widths are whole HWPUNITs, so the sums of two rows may miss each other by a few.
    const ROUNDING: i64 = 4;
    let mut links: Vec<Vec<(usize, i64)>> = vec![Vec::new(); cols + 1];
    for cell in &table.cells {
        let left = cell.col as usize;
        let right = left + (cell.col_span as usize).max(1);
        let width = i64::from(cell.width.0);
        if right > cols || width <= 0 {
            return None;
        }
        links[left].push((right, width));
        links[right].push((left, -width));
    }
    let mut at: Vec<Option<i64>> = vec![None; cols + 1];
    at[0] = Some(0);
    let mut open = vec![0];
    while let Some(border) = open.pop() {
        let here = at[border]?;
        for &(other, distance) in &links[border] {
            match at[other] {
                Some(there) if (there - here - distance).abs() > ROUNDING => return None,
                Some(_) => {}
                None => {
                    at[other] = Some(here + distance);
                    open.push(other);
                }
            }
        }
    }
    let mut widths = Vec::with_capacity(cols);
    let (mut last, mut last_at) = (0, 0);
    for border in 1..=cols {
        let Some(here) = at[border] else {
            // The right edge has to be known, and so does every border a cell uses.
            if border == cols || !links[border].is_empty() {
                return None;
            }
            continue;
        };
        if here <= last_at {
            return None;
        }
        let each = (here - last_at) as f32 / 100.0 / (border - last) as f32;
        widths.resize(border, each);
        (last, last_at) = (border, here);
    }
    Some(widths)
}

/// Derive unknown columns from merged cells (col_span>1) when no col_span==1 cell defines them.
/// Scale widths to the table's actual width, the maximum sum of cell widths in any row.
/// If that exceeds avail_width (body/cell width), shrink to fit, matching Hangul.
/// This fixes merged tables overflowing pages under average fallback; normal tables retain s~1.
fn derive_col_widths(col_w: &mut [f32], table: &Table, avail_width: f32) {
    let cols = col_w.len();
    // 0) Where every cell agrees on one set of borders, those borders are the answer (#978).
    if col_w.iter().any(|w| *w <= 0.0)
        && let Some(widths) = agreed_col_widths(table, cols)
    {
        col_w.copy_from_slice(&widths);
    }
    // 1) Derive unknown columns from merged cells, processing smaller spans before larger spans.
    let mut spanning: Vec<_> = table.cells.iter().filter(|c| c.col_span > 1).collect();
    spanning.sort_by_key(|c| c.col_span);
    for cell in spanning {
        let c = cell.col as usize;
        let end = (c + cell.col_span as usize).min(cols);
        if c >= end {
            continue;
        }
        let known: f32 = col_w[c..end].iter().filter(|w| **w > 0.0).sum();
        let unknown: Vec<usize> = (c..end).filter(|&i| col_w[i] <= 0.0).collect();
        let cw = cell.width.to_pt() as f32;
        if !unknown.is_empty() && cw > known {
            let each = (cw - known) / unknown.len() as f32;
            for i in unknown {
                col_w[i] = each;
            }
        }
    }
    // 2) Average any columns still unknown, retaining the existing fallback.
    fill_unknown(col_w, 60.0);
    // 3) Target the actual table width to correct derivation residuals, bounded by available width
    // to match Hangul's shrinking behavior. Normal tables have sum==table_width<=avail and s=1.
    let mut target = table_true_width(table);
    if avail_width > 0.0 && target > avail_width {
        target = avail_width;
    }
    let sum: f32 = col_w.iter().sum();
    if target > 0.0 && sum > 0.0 {
        let s = target / sum;
        for w in col_w.iter_mut() {
            *w *= s;
        }
    }
}

/// Actual table width in pt: maximum sum of cell widths per row, covering every column.
fn table_true_width(table: &Table) -> f32 {
    let mut by_row: std::collections::HashMap<u16, f32> = std::collections::HashMap::new();
    for cell in &table.cells {
        *by_row.entry(cell.row).or_default() += cell.width.to_pt() as f32;
    }
    by_row.values().copied().fold(0.0, f32::max)
}

fn fill_unknown(values: &mut [f32], fallback: f32) {
    let known: Vec<f32> = values.iter().copied().filter(|v| *v > 0.0).collect();
    let avg = if known.is_empty() {
        fallback
    } else {
        known.iter().sum::<f32>() / known.len() as f32
    };
    for v in values.iter_mut() {
        if *v <= 0.0 {
            *v = avg;
        }
    }
}

fn prefix_sums(values: &[f32], start: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(values.len() + 1);
    let mut acc = start;
    for v in values {
        out.push(acc);
        acc += v;
    }
    out.push(acc);
    out
}

/// Index of the last text-bearing segment (line_end>line_start), ignoring empty trailing segments.
fn last_content_seg(para: &Paragraph) -> usize {
    last_content_seg_in(para, &para.line_segs)
}

fn last_content_seg_in(para: &Paragraph, segs: &[hwp_model::LineSeg]) -> usize {
    let n = segs.len();
    (0..n)
        .rev()
        .find(|&j| {
            let ls = segs[j].text_start;
            let le = segs
                .get(j + 1)
                .map_or_else(|| para.wchar_len(), |s| s.text_start);
            le > ls
        })
        .unwrap_or(n.saturating_sub(1))
}

/// Returns the horizontal shift for a paragraph alignment mode.
///
/// Justify (0) stretches non-final lines only. Distribute (4) and divide (5)
/// also stretch the final line to `seg_width`; that final-line behavior still
/// needs confirmation against Hancom output.
fn align_line(
    items: &mut [InlineItem],
    align: u8,
    seg_width: f32,
    natural: f32,
    is_last: bool,
) -> f32 {
    let available = (seg_width - natural).max(0.0);
    match align {
        2 => available,
        3 => available / 2.0,
        0 if !is_last => {
            // Retain the defensive 100% stretch cap for ordinary justification,
            // which may otherwise amplify a missing-font width estimate.
            let slack = available.min(natural.max(1.0));
            justify_line(items, slack, true, false);
            0.0
        }
        4 => {
            // Distribute includes the trailing gap and must fill the entire segment.
            justify_line(items, available, false, true);
            0.0
        }
        5 => {
            // Divide excludes the trailing gap and must fill the entire segment.
            justify_line(items, available, false, false);
            0.0
        }
        _ => 0.0,
    }
}

/// Distributes justification slack. `spaces_first` gives all slack to
/// whitespace before the last visible glyph, falling back to even gaps.
/// Otherwise the slack is spread evenly over inter-glyph gaps with no
/// space priority — `include_trailing` decides whether the gap after the last
/// glyph counts (distribute) or not (divide). Shaping-cluster source mappings identify
/// whitespace correctly even when ligatures change the glyph count.
fn justify_line(items: &mut [InlineItem], slack: f32, spaces_first: bool, include_trailing: bool) {
    if slack <= 0.0 {
        return;
    }
    // Determine whitespace from the source sequence represented by each glyph.
    let mut is_space: Vec<bool> = Vec::new();
    for item in items.iter() {
        if let InlineItem::Run(run) = item {
            is_space.extend(
                crate::shape::glyph_source_sequences(run)
                    .iter()
                    .map(|source| source.chars().all(char::is_whitespace)),
            );
        }
    }
    let total = is_space.len();
    if total == 0 || (total < 2 && !include_trailing) {
        return;
    }
    // Ordinary justification does not distribute after the last visible glyph.
    let last_visible = is_space.iter().rposition(|&s| !s).unwrap_or(total - 1);
    let space_count = is_space[..last_visible].iter().filter(|&&s| s).count();

    // Only ordinary justification prioritizes whitespace. Distribute and divide
    // treat every eligible glyph gap equally (05-rendering section 1.4).
    let use_spaces = spaces_first && space_count > 0;
    let denom = if use_spaces {
        space_count as f32
    } else if include_trailing {
        total as f32
    } else {
        last_visible.max(1) as f32
    };
    let extra = slack / denom;

    let mut gi = 0usize;
    for item in items.iter_mut() {
        if let InlineItem::Run(run) = item {
            let mut added = 0.0;
            for g in run.glyphs.iter_mut() {
                let apply = if use_spaces {
                    is_space[gi] && gi < last_visible
                } else if include_trailing {
                    true
                } else {
                    gi < last_visible
                };
                if apply {
                    g.x_advance += extra;
                    added += extra;
                }
                gi += 1;
            }
            run.width_pt += added;
        }
    }
}

/// Paragraph geometry in pt: indentation, margins and gaps for fallback layout.
/// Cached linesegs already encode these in col_start/v_pos, so that path does not use them.
#[derive(Default, Clone, Copy)]
struct ParaGeom {
    /// Left margin only (margin_left); indentation is separate in first_indent.
    left: f32,
    right: f32,
    /// Positive first-line indent or negative hanging indent, placing the first line farther left.
    /// Do not subtract this from wrap width: narrow cells would collapse avail and wrap every glyph,
    /// as measured in work_report. Clamp against the page's left edge where placement occurs.
    first_indent: f32,
    spacing_top: f32,
    spacing_bottom: f32,
}

/// The step from the last line of a drawn paragraph without saved lines to the next paragraph. Saved
/// lines take it from the size of the first character without its relative size, and so does this
/// where the letters differ in their relative size or their raised position alone (#1005). Text of
/// several sizes keeps the step of the largest (#1014).
fn step_after(doc: &Document, para: &Paragraph, line_advance: f32, max_size: f32) -> f32 {
    let saved = crate::lineseg::paragraph_metrics(doc, para);
    let one_size = drawn_text(doc, para, &[]).all(|(_, shape, _)| {
        saved.height
            == if shape.base_size > 0 {
                shape.base_size
            } else {
                1000
            }
    });
    if one_size && (max_size - saved.height as f32 / 100.0).abs() > 0.005 {
        saved.advance as f32 / 100.0
    } else {
        line_advance
    }
}

/// Whether the line spacing gives the letters 160 percent of their size or more. They can still be
/// closer than their text band, where a relative size draws them larger than the size that the
/// spacing counts.
fn is_loosely_spaced(doc: &Document, para: &Paragraph) -> bool {
    let sizes = drawn_text(doc, para, &[]).map(|(_, shape, _)| shape.base_size);
    sizes.max().is_some_and(|size| {
        let size = if size > 0 { size } else { 1000 };
        // The spacing is cut to whole units.
        crate::lineseg::paragraph_advance(doc, para, size) + 1 > size * 8 / 5
    })
}

/// How far the line spacing carries a drawn paragraph without saved lines past its text band, which
/// is 1.6 times the text size (negative: into it). A last line with an object keeps the band, so that
/// tight text stays clear of the object; one whose object leaves the band ends where the object does.
fn line_spacing_past_band(lines: &[WrappedLine], line_advance: f32, max_size: f32) -> f32 {
    let past_band = line_advance - max_size * 1.6;
    match lines.last() {
        Some(line) if !line.has_object() => past_band,
        Some(line)
            if line.object_ascent <= max_size * 1.2 && line.object_descent <= max_size * 0.4 =>
        {
            past_band.max(0.0)
        }
        _ => 0.0,
    }
}

/// `past_band` as the preview takes it (`keep_clear`): less than 1.8 HWPUNIT is no step. The line
/// spacing takes the text size in whole units (half a unit off, times 1.6) and is cut to whole units
/// itself, and the text band is neither. At 160 percent 36.33 points, also at a relative size of 80
/// percent, would otherwise count as set tight. Saved positions keep the whole difference.
fn past_band_or_none(past_band: f32, keep_clear: bool) -> f32 {
    if keep_clear && past_band.abs() < 0.0182 {
        0.0
    } else {
        past_band
    }
}

/// Where the line spacing ends the saved lines of a paragraph, in the pass that decides saved
/// positions. The lines start at `top` in a column of `width`; after a page or column break inside
/// the paragraph, `before` holds the lines drawn ahead of it. Each saved line takes its step from
/// the first character of the paragraph, without its relative size, and an object among the text does
/// not raise one, except that the lines are no lower than the tables among them. So neither the height nor the number of the drawn lines has a part in it: an object
/// without a stored size is saved on the line it fits on by that size, and drawn with its own, and a
/// last line without a glyph is saved and not drawn.
fn saved_end(
    doc: &Document,
    store: &mut FontStore,
    para: &Paragraph,
    before: &[WrappedLine],
    top: f32,
    width: f32,
    warnings: &mut RenderIssueAccumulator,
) -> f32 {
    let step = crate::lineseg::paragraph_metrics(doc, para).advance as f32 / 100.0;
    let width = (width * 100.0).round() as i32;
    // A drawn line starts at its first glyph, which can follow a tab. One without a glyph has no
    // start, and stands for one saved line.
    let (from, blank) = before
        .iter()
        .rev()
        .zip(0..)
        .find_map(|(line, after)| Some((line.source_start? + 1, after)))
        .unwrap_or((0, before.len()));
    let saved = crate::lineseg::body_line_starts(store, doc, para, width, &mut warnings.scratch())
        .into_iter()
        .filter(|&start| start >= from)
        .count()
        .saturating_sub(blank)
        .max(1);
    let tables = tables_in_text(para)
        .map(crate::lineseg::table_height)
        .fold(0i32, i32::saturating_add);
    top + (saved as f32 * step).max(tables as f32 / 100.0)
}

/// The inline tables of a paragraph that holds more than one table alone (rule B11).
fn tables_in_text(para: &Paragraph) -> impl Iterator<Item = &Table> {
    let alone = crate::lineseg::inline_table_anchor(para).is_some();
    para.controls
        .iter()
        .filter_map(move |control| match control {
            Control::Table(table) => (!alone
                && (table.placement.as_ref()).is_some_and(|placement| placement.treat_as_char))
            .then_some(table),
            _ => None,
        })
}

/// Where the paragraph after `para` starts (#1005): the line spacing after its last line, whose
/// text band ends at `band_end`. An object that takes room in the text, and what
/// [`needs_text_band`], end at `bottom`, and the next paragraph never starts above that. Saved lines
/// (no `keep_clear`) leave room only for a table that is not among the text ([`saved_end`] counts one
/// that is) or for the floating objects they are placed around.
fn next_paragraph_top(
    doc: &Document,
    para: &Paragraph,
    band_end: f32,
    bottom: f32,
    past_band: f32,
    keep_clear: bool,
) -> f32 {
    let next = band_end + past_band;
    let tables = (para.controls.iter()).filter(|control| matches!(control, Control::Table(_)));
    if !keep_clear
        && tables.count() == tables_in_text(para).count()
        && !needs_text_band(doc, para, keep_clear)
    {
        return next;
    }
    if past_band == 0.0 {
        return bottom;
    }
    if bottom > band_end || needs_text_band(doc, para, keep_clear) {
        bottom.max(next)
    } else {
        next
    }
}

/// The size of the largest text of a paragraph, in points.
#[derive(Clone, Copy, Default)]
struct TextSize {
    /// As drawn. The preview puts the first baseline 1.2 times this below the top of the line.
    drawn: f32,
    /// Without its relative size. Saved lines put the baseline 0.85 times this below the top.
    stored: f32,
}

/// The text that a line spacing below 160 percent lets the next paragraphs run into (#1005).
#[derive(Clone, Copy, Default)]
struct TightText {
    /// The page and the column of the text. It bounds nothing elsewhere.
    place: (usize, usize),
    /// The lowest end of a text band there, with the space after its paragraph.
    band_end: f32,
    /// The text size of the last paragraph that draws text, `drawn` 0 when it is not set tight.
    size: TextSize,
    /// A page and the lowest end there of a text band in any column, without the space after its
    /// paragraph.
    lowest: (usize, f32),
    /// `lowest` above the column region of the text. It bounds only what paints over those
    /// letters, in every column.
    above: (usize, f32),
}

impl TightText {
    /// The same text seen from `place`.
    fn at(self, place: (usize, usize)) -> Self {
        if self.place == place {
            self
        } else {
            Self {
                place,
                lowest: self.lowest,
                above: self.above,
                ..Self::default()
            }
        }
    }

    /// The text above a column region that opens here. Text in the region starts where the region
    /// puts it.
    fn above_columns(self) -> Self {
        Self {
            lowest: self.lowest,
            above: self.lowest,
            ..Self::default()
        }
    }

    /// Adds a paragraph. `size` is `None` when it draws no text.
    /// `space_after` is the part of `band_end` below its letters. `loose` text
    /// ([`is_loosely_spaced`]) bounds no column region below it.
    fn add(
        &mut self,
        place: (usize, usize),
        band_end: f32,
        space_after: f32,
        size: Option<TextSize>,
        loose: bool,
    ) {
        *self = self.at(place);
        self.band_end = self.band_end.max(band_end);
        if self.lowest.0 != place.0 {
            self.lowest = (place.0, 0.0);
        }
        if !loose {
            self.lowest.1 = self.lowest.1.max(band_end - space_after);
        }
        self.size = size.unwrap_or(self.size);
    }

    fn clear_of(self, place: (usize, usize), top: f32) -> f32 {
        top.max(self.at(place).band_end)
    }

    /// Where `para` starts when the line spacing puts it at `top`. What paints over the letters
    /// above starts below their band. Smaller text starts lower by the part of the size difference
    /// that the preview puts above its first baseline and saved lines do not ([`TextSize`]), so the
    /// two baselines are as far apart as in saved lines.
    fn next_top(
        &self,
        doc: &Document,
        para: &Paragraph,
        leads: &[bool],
        place: (usize, usize),
        top: f32,
        keep_clear: bool,
    ) -> f32 {
        let text = self.at(place);
        let above = if text.above.0 == place.0 {
            text.above.1
        } else {
            0.0
        };
        let band_end = text.band_end.max(above);
        if top >= band_end {
            return top;
        }
        if needs_text_band(doc, para, keep_clear) {
            return band_end;
        }
        if top >= text.band_end || !keep_clear {
            return top;
        }
        match largest_text_size(doc, para, leads) {
            Some(size) if text.size.drawn > 0.0 => {
                let lower =
                    (text.size.drawn - size.drawn) * 1.2 - (text.size.stored - size.stored) * 0.85;
                (top + lower.max(0.0)).min(text.band_end)
            }
            _ => top,
        }
    }
}

/// Whether a one-based border fill paints a background or a visible border.
fn paints_box(doc: &Document, border_fill_id: u16) -> bool {
    (border_fill_id as usize)
        .checked_sub(1)
        .and_then(|index| doc.header.border_fills.get(index))
        .is_some_and(|fill| {
            fill.sides.iter().any(|side| side.is_visible())
                || bg_fill_item(fill, 0.0, 0.0, 1.0, 1.0).is_some()
        })
}

/// Whether a paragraph draws something other than text over its whole text band: shading or a
/// border, of its own or of its letters, or an object that takes room in the text. It would cover
/// the letters of a tight line above, and the text below would run into it.
/// Saved lines (no `keep_clear`) leave room only for the floating objects that they are placed
/// around.
fn needs_text_band(doc: &Document, para: &Paragraph, keep_clear: bool) -> bool {
    let boxed = || {
        doc.header
            .para_shapes
            .get(para.para_shape.0 as usize)
            .is_some_and(|shape| paints_box(doc, shape.border_fill_id))
    };
    (keep_clear && (boxed() || shades_letters(doc, para)))
        || ((keep_clear || crate::lineseg::hosts_floating_body_object(para))
            && para.controls.iter().any(crate::gso::takes_flow_space)
            && !(keep_clear && omits_its_picture(doc, para)))
}

/// Whether the only object of `para` is a picture that text is laid around and whose data is missing:
/// nothing is drawn for it, and it takes no room (#989).
fn omits_its_picture(doc: &Document, para: &Paragraph) -> bool {
    crate::gso::text_float(para).is_some_and(|float| {
        matches!(&para.controls[float.control_index], Control::Picture(picture)
            if doc.resolve_bin(&picture.bin_ref).is_none())
    })
}

/// For each tab of `para`, whether it goes to a stop with a leader when the text is wrapped in
/// `column` (left edge, width). Empty when no stop has a leader, and when the paragraph shows other
/// text: [`largest_text_size`] asks for a leader only where nothing else shows.
// ponytail: an inline table in the text has no width here, so a tab after one can be taken for a tab
// to another stop; to be exact, take the stops from the wrap that is drawn.
#[allow(clippy::too_many_arguments)]
fn tab_leads(
    doc: &Document,
    store: &mut FontStore,
    page: &PageList,
    para: &Paragraph,
    column: (f32, f32),
    marker: Option<&str>,
    notes: &[Note],
    numbers: &PageNumberState,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<bool> {
    let seen = without_hidden_number(para, numbers);
    if !para.chars.iter().any(is_tab) || largest_text_size(doc, &seen, &[]).is_some() {
        return Vec::new();
    }
    let tabs = crate::tab::tab_stops(doc, para);
    if tabs.iter().all(|stop| stop.fill == 0) {
        return Vec::new();
    }
    let mut trial = warnings.scratch();
    trial.tab_leads = Some(Vec::new());
    wrap_body(
        store,
        doc,
        page,
        para,
        (column.0, 0.0),
        column.1,
        marker,
        notes,
        numbers,
        true,
        None,
        &tabs,
        None,
        &mut trial,
    );
    warnings.absorb_budget(&trial);
    trial.tab_leads.unwrap_or_default()
}

fn is_tab(ch: &HwpChar) -> bool {
    matches!(ch, HwpChar::InlineCtrl { code: 9, .. })
}

/// The shape of every character that a paragraph draws as text, with the script that decides its
/// size. An object, a bookmark or a section definition in the text draws none, and a tab only when
/// it goes to a stop with a leader (`leads`, [`tab_leads`]).
fn drawn_text<'a>(
    doc: &'a Document,
    para: &'a Paragraph,
    leads: &'a [bool],
) -> impl Iterator<Item = (&'a HwpChar, &'a hwp_model::CharShape, usize)> {
    use crate::shape::{lang_slot_of, shape_id_at};
    use hwp_model::ctrl_char::{FW_SPACE, HYPHEN, NB_SPACE};
    let mut leads = leads.iter();
    let mut at = 0;
    para.chars.iter().filter_map(move |ch| {
        let start = at;
        at += ch.wchar_width();
        let script = match ch {
            tab if is_tab(tab) => leads
                .next()
                .is_some_and(|&lead| lead)
                .then(|| lang_slot_of(' '))?,
            HwpChar::Text(c) => lang_slot_of(*c),
            HwpChar::CharCtrl(HYPHEN | NB_SPACE | FW_SPACE) => lang_slot_of(' '),
            // The mark of a note and an automatic number.
            HwpChar::ExtCtrl { code: 17 | 18, .. } => lang_slot_of('1'),
            _ => return None,
        };
        let shape = doc
            .header
            .char_shapes
            .get(shape_id_at(para, start) as usize)?;
        Some((ch, shape, script))
    })
}

/// `para` as the page shows it: a PAGE field that the page hides draws nothing (#1005).
fn without_hidden_number<'a>(para: &'a Paragraph, numbers: &PageNumberState) -> Cow<'a, Paragraph> {
    let mut seen = Cow::Borrowed(para);
    if numbers.visible_number().is_none() {
        for (at, ch) in para.chars.iter().enumerate() {
            if let HwpChar::ExtCtrl {
                code: 18,
                ctrl_index: Some(index),
                ..
            } = ch
                && crate::shape::page_auto_control(para, *index as usize).is_some()
                && let HwpChar::ExtCtrl { code, .. } = &mut seen.to_mut().chars[at]
            {
                // The code of a control that draws nothing in the text, just as wide.
                *code = 21;
            }
        }
    }
    seen
}

/// Whether letters of a paragraph have a background or a border of their own.
fn shades_letters(doc: &Document, para: &Paragraph) -> bool {
    drawn_text(doc, para, &[])
        .any(|(_, shape, _)| shape.has_shade() || paints_box(doc, shape.border_fill_id))
}

/// The size in points that the first baseline of a paragraph follows, its largest text, or `None`
/// for a paragraph that shows none. A tab leader and the line under or through spaces show.
fn largest_text_size(doc: &Document, para: &Paragraph, leads: &[bool]) -> Option<TextSize> {
    let blank = |ch: &HwpChar| match ch {
        HwpChar::Text(c) => c.is_whitespace(),
        HwpChar::CharCtrl(code) => *code != hwp_model::ctrl_char::HYPHEN,
        _ => false,
    };
    let ruled = |shape: &hwp_model::CharShape| shape.has_underline() || shape.has_strike();
    if drawn_text(doc, para, leads).all(|(ch, shape, _)| blank(ch) && !ruled(shape)) {
        return None;
    }
    // A leader alone is drawn on the line of the paragraph's own size ([`own_size`]).
    drawn_text(doc, para, leads)
        .filter(|(ch, ..)| !is_tab(ch))
        .map(|(_, shape, script)| {
            let base = if shape.base_size > 0 {
                shape.base_size
            } else {
                1000
            };
            let raised = if shape.is_superscript() || shape.is_subscript() {
                0.65
            } else {
                1.0
            };
            let stored = base as f32 / 100.0;
            TextSize {
                drawn: stored * (f32::from(shape.rel_sizes[script].max(1)) / 100.0) * raised,
                stored,
            }
        })
        .reduce(|a, b| if b.drawn > a.drawn { b } else { a })
        .or_else(|| {
            let own = crate::lineseg::paragraph_metrics(doc, para).height as f32 / 100.0;
            Some(TextSize {
                drawn: own,
                stored: own,
            })
        })
}

/// Draw one page fragment of a paragraph background/border (ParaShape.border_fill_id -> BorderFill).
/// This is the paragraph equivalent of the cell background pass. Insert its background Rect at
/// insert_idx (the paragraph text start on this page), behind text, then overlay border lines.
/// left/width already account for paragraph geometry and column offset. For a paragraph crossing
/// pages, omit the boundary-facing borders via draw_top/draw_bottom=false (GC-9).
/// `#[must_use]`: the return value is the insert count every caller has to hand to
/// `SegmentRecorder::items_inserted`. Dropping it silently misattributes every item recorded
/// after the insert on that page, so the compiler is made to object to a call that ignores it.
#[must_use]
#[allow(clippy::too_many_arguments)]
fn draw_para_bg_slice(
    doc: &Document,
    page: &mut PageList,
    para: &Paragraph,
    left: f32,
    width: f32,
    insert_idx: usize,
    top: f32,
    bottom: f32,
    draw_top: bool,
    draw_bottom: bool,
    warnings: &mut RenderIssueAccumulator,
) -> usize {
    // How many items were *inserted* at `insert_idx` rather than appended. The caller feeds it
    // to `SegmentRecorder::items_inserted`, because an insert shifts every later recorded index
    // on this page; appends do not.
    let mut inserted = 0usize;
    if bottom <= top || width <= 0.0 {
        return inserted;
    }
    let Some(ps) = doc.header.para_shapes.get(para.para_shape.0 as usize) else {
        return inserted;
    };
    // border_fill_id is one-based; zero means no reference.
    let Some(idx) = (ps.border_fill_id as usize).checked_sub(1) else {
        return inserted;
    };
    let Some(bf) = doc.header.border_fills.get(idx) else {
        return inserted;
    };
    // Insert the background behind text.
    if let Some(item) = bg_fill_item(bf, left, top, width, bottom - top) {
        let ins = insert_idx.min(page.items.len());
        if !warnings.charge_display_items(1) {
            return inserted;
        }
        page.items.insert(ins, item);
        inserted += 1;
    }
    // Left and right are always visible; page-split slices suppress internal top/bottom edges.
    let items = crate::border::border_rectangle_items(
        left,
        top,
        left + width,
        bottom,
        &bf.sides,
        [true, true, draw_top, draw_bottom],
    );
    if !warnings.charge_display_items(items.len()) {
        return inserted;
    }
    page.items.extend(items);
    inserted
}

fn para_geometry(doc: &Document, para: &Paragraph) -> ParaGeom {
    // IR PARA_SHAPE margins/indent/spacing use twice HWPUNIT, matching HWP5 storage.
    // Measured HWPX reader rule: OWPML left=1500 becomes HWP5 ml=3000; see read/header.rs.
    // Convert to pt by dividing by 200.
    match doc.header.para_shapes.get(para.para_shape.0 as usize) {
        Some(p) => ParaGeom {
            left: (p.margin_left as f32 / 200.0).max(0.0),
            right: (p.margin_right as f32 / 200.0).max(0.0),
            // Preserve negative hanging indent; apply it only to the first line and clamp at the page left edge.
            first_indent: p.indent as f32 / 200.0,
            spacing_top: (p.spacing_top as f32 / 200.0).max(0.0),
            spacing_bottom: (p.spacing_bottom as f32 / 200.0).max(0.0),
        },
        None => ParaGeom::default(),
    }
}

/// Collapses the ordinary spaces that end a line to zero advance. Hangul keeps an overflowing
/// space at the line end (rule B12, #643) where it is invisible, so alignment and drawing use the
/// line without its width: otherwise right and center alignment push the visible text past the
/// edge. The glyphs stay, so the line's source character range keeps covering the space.
fn trim_trailing_spaces(items: &mut [InlineItem]) {
    for item in items.iter_mut().rev() {
        let InlineItem::Run(run) = item else {
            return;
        };
        let sources = crate::shape::glyph_source_sequences(run);
        let mut keep = run.glyphs.len();
        while keep > 0 && crate::shape::source_is_space(run, &sources[keep - 1]) {
            keep -= 1;
        }
        for g in &mut run.glyphs[keep..] {
            g.x_advance = 0.0;
        }
        run.width_pt = run.glyphs.iter().map(|g| g.x_advance).sum();
        if keep > 0 {
            return;
        }
    }
}

/// Measure the saved line without its terminating breaks, preserving them for placement.
fn fit_cached_equations(items: &mut [InlineItem], ascent: f32, descent: f32) {
    for item in items {
        if let InlineItem::Equation(equation) = item {
            equation.fit_saved_line(ascent, descent);
        }
    }
}

fn cached_line_width(
    items: &mut [InlineItem],
    tabs: &[TabStop],
    has_next_line: bool,
    inset: Option<f32>,
) -> f32 {
    let visible_len = items
        .iter()
        .rposition(|item| !matches!(item, InlineItem::LineBreak(_)))
        .map_or(0, |last| last + 1);
    let ends_with_break = visible_len < items.len();
    let visible = &mut items[..visible_len];
    if has_next_line || ends_with_break {
        trim_trailing_spaces(visible);
    }
    items_width(visible, tabs, inset)
}

/// Whether a line of `para` is wider than a list `width` HWPUNIT wide leaves for it. Line breaking
/// prevents that except for a glyph wider than the line and in a very narrow list, whose lines
/// Hangul breaks as if it were wider (#879).
pub(crate) fn text_leaves_list_sideways(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    width: i32,
    warnings: &mut RenderIssueAccumulator,
) -> bool {
    let tabs = crate::tab::tab_stops(doc, para);
    let (first, rest) = line_indents(&para_geometry(doc, para), 0.0);
    para.line_segs.iter().enumerate().any(|(i, seg)| {
        let next = para.line_segs.get(i + 1).map(|next| next.text_start);
        let range = (seg.text_start, next.unwrap_or(u32::MAX));
        let mut items = crate::shape::shape_range(store, doc, para, range, warnings);
        let room = seg.seg_width.min(width) as f32 / 100.0 - if i == 0 { first } else { rest };
        // The spaces that end a line are invisible, on the last line too.
        cached_line_width(&mut items, &tabs, true, None) > room.max(1.0) + 0.05
    })
}

/// Natural width of one line, from its start. `inset` names that start: `None` when the line
/// keeps its own origin, `Some(distance)` when it is the measured first line `distance` pt from
/// the column's left edge, so a tab lands where placement puts it (#898).
///
/// A forced break inside the stored line starts its next line on that line's own origin, so the
/// inset is cleared there, as `place_wrapped` and `lineseg::synthesized_line_starts` clear the
/// edge at the same break. Keeping it would place a tab after the break short by the first line's
/// inset, since only a left stop is measured from the column edge; a right, centre or decimal
/// stop, and the default grid, are measured from the line start and do not move.
fn items_width(items: &[InlineItem], tabs: &[TabStop], mut inset: Option<f32>) -> f32 {
    let mut x = 0.0f32;
    let mut idx = 0usize;
    while idx < items.len() {
        match &items[idx] {
            InlineItem::Run(run) => x += run.width_pt,
            InlineItem::Equation(eq) => x += eq.width,
            InlineItem::Table { width, .. } => x += width,
            InlineItem::Tab => {
                x = cached_tab_advance(tabs, x, &items[idx + 1..], 0, 0, inset).0;
            }
            InlineItem::LineBreak(_) => {
                x = 0.0; // Start a new line, on its own origin.
                inset = None;
            }
        }
        idx += 1;
    }
    x
}

/// The text size of a paragraph, which its list marker takes too. Without text the line can be as
/// tall as a picture, so this is the paragraph's own size.
fn own_size(doc: &Document, para: &Paragraph, items: &[InlineItem]) -> f32 {
    items_max_size(items)
        .unwrap_or_else(|| crate::lineseg::paragraph_metrics(doc, para).height as f32 / 100.0)
}

/// The box each glyph of `run` paints, `[x0, y0, x1, y1]` from its pen position and baseline with
/// y down: slant, stroke, relief and shadow included (#989). `None` for a glyph without an outline,
/// and for a space, which a font without one draws as its missing glyph.
fn painted_glyphs(run: &crate::shape::ShapedRun) -> Vec<Option<[f32; 4]>> {
    let Ok(face) = rustybuzz::ttf_parser::Face::parse(&run.font.data, run.font.index) else {
        return vec![None; run.glyphs.len()];
    };
    // The painters' values, in parts of the text size (`svg.rs`, `pdf.rs`). They narrow or widen
    // the outline first and slant it after that.
    let slant: f32 = if run.italic { 0.2126 } else { 0.0 };
    let stroke: f32 = match (run.outline, run.bold) {
        (true, _) => 0.0125,
        (false, true) => 0.0225,
        (false, false) => 0.0,
    };
    let side = stroke * run.x_scale.hypot(slant).max(1.0);
    let upem = f32::from(face.units_per_em());
    let size = run.size_pt;
    let relief = |on: bool, part: f32| on.then_some((part * size, part * size));
    let copies = [
        relief(run.emboss, -0.05),
        relief(run.engrave, 0.05),
        run.shadow.map(|_| run.shadow_offset()),
    ];
    run.glyphs
        .iter()
        .zip(crate::shape::glyph_source_sequences(run))
        .map(|(glyph, source)| {
            if !source.is_empty() && source.chars().all(char::is_whitespace) {
                return None;
            }
            let ink = face.glyph_bounding_box(rustybuzz::ttf_parser::GlyphId(glyph.id))?;
            let part = |units: i16| f32::from(units) / upem;
            let edge = |x: i16, y: i16| part(x) * run.x_scale + slant * part(y);
            let own = [
                glyph.x_offset + (edge(ink.x_min, ink.y_min) - side) * size,
                -glyph.y_offset - (part(ink.y_max) + stroke) * size,
                glyph.x_offset + (edge(ink.x_max, ink.y_max) + side) * size,
                -glyph.y_offset - (part(ink.y_min) - stroke) * size,
            ];
            Some(copies.iter().flatten().fold(own, |all, &(dx, dy)| {
                [
                    all[0].min(own[0] + dx),
                    all[1].min(own[1] + dy),
                    all[2].max(own[2] + dx),
                    all[3].max(own[3] + dy),
                ]
            }))
        })
        .collect()
}

/// The painted glyph boxes of a display item, on the page.
fn glyph_boxes(item: &Item) -> Vec<[f32; 4]> {
    let Item::Glyphs { x, y, run } = item else {
        return Vec::new();
    };
    let mut pen = *x;
    run.glyphs
        .iter()
        .zip(painted_glyphs(run))
        .filter_map(|(glyph, ink)| {
            let at = pen;
            pen += glyph.x_advance;
            ink.map(|[x0, y0, x1, y1]| [at + x0, y + y0, at + x1, y + y1])
        })
        .collect()
}

/// The top and bottom of the glyphs among `items`; an empty range without any.
fn glyph_span(items: &[Item]) -> (f32, f32) {
    items.iter().flat_map(glyph_boxes).fold(
        (f32::INFINITY, f32::NEG_INFINITY),
        |(top, bottom), [_, y0, _, y1]| (top.min(y0), bottom.max(y1)),
    )
}

/// Whether two boxes share more than `slack` in both directions.
fn meets(a: [f32; 4], b: [f32; 4], slack: f32) -> bool {
    a[0] + slack < b[2] && b[0] + slack < a[2] && a[1] + slack < b[3] && b[1] + slack < a[3]
}

/// Whether `item` paints inside `area`: letters by their outlines, other items by their bounds,
/// which may take half a point more than they paint.
fn paints_in(item: &Item, area: [f32; 4]) -> bool {
    if matches!(item, Item::Glyphs { .. }) {
        return glyph_boxes(item).iter().any(|&ink| meets(ink, area, 0.05));
    }
    crate::item_bounds(item).is_some_and(|(x0, y0, x1, y1)| meets([x0, y0, x1, y1], area, 0.5))
}

fn items_max_size(items: &[InlineItem]) -> Option<f32> {
    items
        .iter()
        .filter_map(|i| match i {
            InlineItem::Run(r) => Some(r.size_pt),
            InlineItem::Tab
            | InlineItem::LineBreak(_)
            | InlineItem::Equation(_)
            | InlineItem::Table { .. } => None,
        })
        .reduce(f32::max)
}

/// Places a glyph run together with underline, strike, emphasis, border, and background.
/// Decoration metrics are initial values pending U5 measurements.
pub(crate) fn push_run(
    page: &mut PageList,
    x: f32,
    y: f32,
    run: crate::shape::ShapedRun,
    border_fills: &[BorderFill],
    warnings: &mut RenderIssueAccumulator,
) {
    let w = run.width_pt;
    let em = run.size_pt;

    // GG-22 character border/background references are one-based. Emit the
    // background before Glyphs, using the same ordering as paragraph backgrounds.
    // The run box metrics are placeholders pending Hancom verification.
    let bf = if run.border_fill_id > 0 {
        border_fills.get(run.border_fill_id as usize - 1)
    } else {
        None
    };
    let box_top = y - em * 0.80;
    let box_bottom = y + em * 0.25;
    let bg_item = bf.and_then(|bf| bg_fill_item(bf, x, box_top, w, box_bottom - box_top));

    let decor_w = em * 0.05; // Initial underline/strike width pending U5 measurements.
    let ul_color = if run.underline_color == 0xFFFF_FFFF {
        run.color
    } else {
        run.underline_color
    };
    // Kind 1 is below the text; kind 3 uses the provisional ascent boundary.
    let underline_y = match run.underline_kind {
        1 => Some(y + em * 0.10),
        3 => Some(y - em * 0.80),
        _ => None,
    };
    let emphasis_centers = emphasis_centers(&run, x);
    let emphasis_count = emphasis_centers
        .len()
        .saturating_mul(emphasis_mark_count(run.emphasis));
    let underline_count = underline_y
        .map(|_| crate::border::decor_stroke_count(run.underline_shape))
        .unwrap_or(0);
    let strike_count =
        usize::from(run.strike) * crate::border::decor_stroke_count(run.strike_shape);
    let border_count = bf
        .map(|fill| {
            crate::border::border_rectangle_item_count(
                x,
                box_top,
                x + w,
                box_bottom,
                &fill.sides,
                [true; 4],
            )
        })
        .unwrap_or(0);
    let total_items = 1usize
        .saturating_add(usize::from(bg_item.is_some()))
        .saturating_add(underline_count)
        .saturating_add(strike_count)
        .saturating_add(emphasis_count)
        .saturating_add(border_count);
    if !warnings.charge_display_items(total_items) {
        return;
    }

    let mut decor = Vec::with_capacity(
        underline_count
            .saturating_add(strike_count)
            .saturating_add(emphasis_count),
    );
    if let Some(ly) = underline_y {
        decor.extend(decor_line_items(
            x,
            ly,
            w,
            run.underline_shape,
            decor_w,
            ul_color,
        ));
    }
    if run.strike {
        decor.extend(decor_line_items(
            x,
            y - em * 0.25,
            w,
            run.strike_shape,
            decor_w,
            run.color,
        ));
    }
    decor.extend(emphasis_items(
        run.emphasis,
        emphasis_centers,
        y,
        em,
        run.color,
    ));
    debug_assert_eq!(decor.len(), underline_count + strike_count + emphasis_count);

    if let Some(item) = bg_item {
        page.items.push(item);
    }
    page.items.push(Item::Glyphs { x, y, run });

    // Draw the character border above glyphs, matching paragraph border ordering.
    if let Some(bf) = bf {
        let items = crate::border::border_rectangle_items(
            x,
            box_top,
            x + w,
            box_bottom,
            &bf.sides,
            [true; 4],
        );
        debug_assert_eq!(items.len(), border_count);
        page.items.extend(items);
    }
    page.items.extend(decor);
}

/// Builds one underline or strike decoration from a zero-based decoration code.
/// Wave codes 11 and 12 emit cubic Bezier paths.
fn decor_line_items(x: f32, y: f32, w: f32, code: u8, width_pt: f32, color: u32) -> Vec<Item> {
    match crate::border::decor_is_wave(code) {
        0 => crate::border::decor_strokes(code, width_pt, color)
            .into_iter()
            .map(|(off, stroke)| Item::Path {
                commands: vec![PathCmd::MoveTo(x, y + off), PathCmd::LineTo(x + w, y + off)],
                fill: None,
                stroke: Some(stroke),
                rule: FillRule::NonZero,
            })
            .collect(),
        waves => {
            // Use the stroke width as amplitude and place a second DoubleWave
            // path 2.5 widths lower. These are provisional visual metrics.
            let amp = width_pt;
            let half_len = (width_pt * 3.5).max(0.9); // About 0.175em at a 0.05em width.
            (0..waves)
                .map(|i| {
                    let dy = f32::from(i) * width_pt * 2.5;
                    Item::Path {
                        commands: wave_commands(x, y + dy, x + w, half_len, amp),
                        fill: None,
                        stroke: Some(Stroke::solid(color, width_pt)),
                        rule: FillRule::NonZero,
                    }
                })
                .collect()
        }
    }
}

/// Builds a wave path from `(x, y)` to `(end, y)` in cubic half-wavelengths.
/// Control height `amp / 0.75` makes the midpoint displacement equal `amp`.
fn wave_commands(mut x: f32, y: f32, end: f32, half_len: f32, amp: f32) -> Vec<PathCmd> {
    let k = amp / 0.75;
    let mut cmds = vec![PathCmd::MoveTo(x, y)];
    let mut up = true;
    while x < end - 1e-3 {
        let seg = half_len.min(end - x);
        let cy = if up { y - k } else { y + k };
        cmds.push(PathCmd::CubicTo(
            x + seg * 0.5,
            cy,
            x + seg * 0.5,
            cy,
            x + seg,
            y,
        ));
        x += seg;
        up = !up;
    }
    cmds
}

/// Approximates a circle with four cubic Bezier segments.
fn circle_commands(cx: f32, cy: f32, r: f32) -> Vec<PathCmd> {
    const KAPPA: f32 = 0.5523; // Standard circle-to-Bezier approximation.
    let k = r * KAPPA;
    vec![
        PathCmd::MoveTo(cx + r, cy),
        PathCmd::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        PathCmd::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        PathCmd::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        PathCmd::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        PathCmd::Close,
    ]
}

// GG-8 emphasis metrics are U5-style placeholders pending Hancom verification.
const EMPHASIS_DOT_R: f32 = 0.05;
const EMPHASIS_SMALL_R: f32 = 0.035;
const EMPHASIS_ABOVE: f32 = 0.95;
const EMPHASIS_BELOW: f32 = 0.30;
const EMPHASIS_HALF: f32 = 0.08;
const EMPHASIS_LIFT: f32 = 0.04;
const EMPHASIS_STROKE: f32 = 0.025;

/// Returns the centers of emphasis marks, excluding whitespace glyphs.
/// Synthetic runs without glyphs distribute marks evenly across the run width.
fn emphasis_centers(run: &crate::shape::ShapedRun, x: f32) -> Vec<f32> {
    let mut centers = Vec::new();
    if run.emphasis == 0 {
        return centers;
    }
    if run.glyphs.is_empty() {
        let n = run.text.chars().filter(|c| !c.is_whitespace()).count();
        if n > 0 && run.width_pt > 0.0 {
            let step = run.width_pt / n as f32;
            centers.extend((0..n).map(|i| x + step * (i as f32 + 0.5)));
        }
    } else {
        let sources = crate::shape::glyph_source_sequences(run);
        let mut pen = x;
        for (i, g) in run.glyphs.iter().enumerate() {
            let cx = pen + g.x_offset + g.x_advance * 0.5;
            pen += g.x_advance;
            let blank = sources
                .get(i)
                .is_none_or(|s| s.chars().all(|c| c.is_whitespace()));
            if !blank {
                centers.push(cx);
            }
        }
    }
    centers
}

fn emphasis_mark_count(kind: u8) -> usize {
    match kind {
        6 => 2,
        1..=12 => 1,
        _ => 0,
    }
}

fn emphasis_items(kind: u8, centers: Vec<f32>, y: f32, em: f32, color: u32) -> Vec<Item> {
    let cy = if kind == 12 {
        y + em * EMPHASIS_BELOW
    } else {
        y - em * EMPHASIS_ABOVE
    };
    let mut items = Vec::with_capacity(centers.len().saturating_mul(emphasis_mark_count(kind)));
    for cx in centers {
        items.extend(emphasis_mark(kind, cx, cy, em, color));
    }
    items
}

/// Builds one emphasis mark using hwplib `EmphasisSort` ordering.
/// Accent forms 7 through 11 use short line or curve approximations.
fn emphasis_mark(kind: u8, cx: f32, cy: f32, em: f32, color: u32) -> Vec<Item> {
    let dot_r = em * EMPHASIS_DOT_R;
    let small_r = em * EMPHASIS_SMALL_R;
    let half = em * EMPHASIS_HALF;
    let lift = em * EMPHASIS_LIFT;
    let sw = em * EMPHASIS_STROKE;
    let filled = |cmds: Vec<PathCmd>| Item::Path {
        commands: cmds,
        fill: Some(Fill::Solid(color)),
        stroke: None,
        rule: FillRule::NonZero,
    };
    let stroked = |cmds: Vec<PathCmd>| Item::Path {
        commands: cmds,
        fill: None,
        stroke: Some(Stroke::solid(color, sw)),
        rule: FillRule::NonZero,
    };
    match kind {
        // 1 DOT_ABOVE: filled circle.
        1 => vec![filled(circle_commands(cx, cy, dot_r))],
        // 2 RING_ABOVE: outlined circle.
        2 => vec![stroked(circle_commands(cx, cy, dot_r))],
        // 3 TILDE: one short wave.
        3 => vec![stroked(wave_commands(
            cx - half * 1.2,
            cy,
            cx + half * 1.2,
            half * 1.2,
            lift,
        ))],
        // 4 CARON: two segments meeting below.
        4 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half, cy - lift),
            PathCmd::LineTo(cx, cy + lift),
            PathCmd::LineTo(cx + half, cy - lift),
        ])],
        // 5 SIDE: smaller filled dot.
        5 => vec![filled(circle_commands(cx, cy, small_r))],
        // 6 COLON: two vertical dots.
        6 => vec![
            filled(circle_commands(cx, cy - small_r * 1.6, small_r)),
            filled(circle_commands(cx, cy + small_r * 1.6, small_r)),
        ],
        // 7 GRAVE_ACCENT: short backslash segment.
        7 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half * 0.7, cy - lift),
            PathCmd::LineTo(cx + half * 0.7, cy + lift),
        ])],
        // 8 ACUTE_ACCENT: short slash segment.
        8 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half * 0.7, cy + lift),
            PathCmd::LineTo(cx + half * 0.7, cy - lift),
        ])],
        // 9 CIRCUMFLEX: two segments meeting above.
        9 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half, cy + lift),
            PathCmd::LineTo(cx, cy - lift),
            PathCmd::LineTo(cx + half, cy + lift),
        ])],
        // 10 MACRON: short horizontal segment.
        10 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half, cy),
            PathCmd::LineTo(cx + half, cy),
        ])],
        // 11 HOOK_ABOVE: short curve approximation.
        11 => vec![stroked(vec![
            PathCmd::MoveTo(cx - half * 0.5, cy - lift),
            PathCmd::CubicTo(
                cx + half,
                cy - lift,
                cx + half * 0.8,
                cy + lift,
                cx,
                cy + lift,
            ),
        ])],
        // 12 DOT_BELOW: filled dot below the text.
        12 => vec![filled(circle_commands(cx, cy, dot_r))],
        _ => Vec::new(),
    }
}

#[derive(Clone, Copy, Default)]
struct CachedEquationLine {
    grows: bool,
    measured_ascent: f32,
    measured_descent: f32,
    overflows: bool,
}

impl CachedEquationLine {
    fn ascent(self, seg: &hwp_model::LineSeg) -> f32 {
        let stored = seg.baseline_gap as f32 / 100.0;
        if self.grows {
            stored.max(self.measured_ascent)
        } else {
            stored
        }
    }

    fn height(self, seg: &hwp_model::LineSeg) -> f32 {
        let stored = seg.line_height as f32 / 100.0;
        if self.grows {
            self.ascent(seg) + (stored - seg.baseline_gap as f32 / 100.0).max(self.measured_descent)
        } else {
            stored
        }
    }
}

/// Measure a saved line's inline equations without altering its stored record. Text shaping
/// here is only a preflight: the drawing pass resolves any page-dependent numbers later.
fn measure_cached_equation_lines(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    tabs: &[TabStop],
) -> Vec<CachedEquationLine> {
    let geom = para_geometry(doc, para);
    let (first, rest) = line_indents(&geom, 0.0);
    // #898 measures a tab stop from the column edge on a left-aligned or justified paragraph's
    // first line only; every other line keeps the line-start origin.
    let measured_first_line = measured_from_cell_edge(doc, para);
    let mut scratch = RenderIssueAccumulator::new();
    para.line_segs
        .iter()
        .enumerate()
        .map(|(index, seg)| {
            let end = para
                .line_segs
                .get(index + 1)
                .map_or_else(|| para.wchar_len(), |next| next.text_start);
            let mut items = shape_range_page(
                store,
                doc,
                para,
                (seg.text_start, end),
                &std::collections::HashMap::new(),
                None,
                true,
                &mut scratch,
            );
            let mut line = CachedEquationLine::default();
            let mut has_equation = false;
            for item in &items {
                if let InlineItem::Equation(eq) = item {
                    has_equation = true;
                    line.measured_ascent = line.measured_ascent.max(eq.ascent);
                    line.measured_descent = line.measured_descent.max(eq.descent);
                }
            }
            if has_equation {
                line.grows =
                    line.measured_ascent + line.measured_descent > seg.line_height as f32 / 100.0;
                let inset = if index == 0 { first } else { rest };
                let width = (seg.seg_width as f32 / 100.0 - inset).max(1.0);
                // `Some` marks the measured first line even when it starts on the edge.
                let tab_inset = (index == 0 && measured_first_line)
                    .then(|| seg.col_start as f32 / 100.0 + first);
                line.overflows = cached_line_width(
                    &mut items,
                    tabs,
                    index + 1 < para.line_segs.len(),
                    tab_inset,
                ) > width + 0.01;
            }
            line
        })
        .collect()
}

type ProjectedCellLines = Vec<Vec<hwp_model::LineSeg>>;

#[derive(Default, Clone, Copy)]
struct CachedEquationFlow {
    active: bool,
    shift: f32,
    previous: Option<(i32, f32, f32)>,
    after_cacheless: bool,
}

impl CachedEquationFlow {
    /// Moves the flow when it suppresses the page start of `line`, and returns the height the
    /// line cannot start above.
    fn place(
        &mut self,
        line: &hwp_model::LineSeg,
        reset: bool,
        first: bool,
        stored_top: f32,
        content_bottom: f32,
        paragraph_top: f32,
    ) -> f32 {
        let suppressed = reset && self.active && line.flags & 0x3 == 0;
        if suppressed {
            self.shift =
                content_bottom + self.gap_before(line, true, first, paragraph_top) - stored_top;
        }
        content_bottom
            + if self.active && self.after_cacheless && first && !suppressed {
                paragraph_top
            } else {
                0.0
            }
    }

    fn finish_line(&mut self, line: &hwp_model::LineSeg, paragraph_bottom: f32) {
        self.after_cacheless = false;
        self.previous = Some((
            line.v_pos.saturating_add(line.line_height),
            (line.line_spacing as f32 / 100.0).max(0.0),
            paragraph_bottom,
        ));
    }

    fn gap_before(
        &self,
        line: &hwp_model::LineSeg,
        reset: bool,
        first: bool,
        paragraph_top: f32,
    ) -> f32 {
        let Some((end, gap, previous_bottom)) = self.previous else {
            return 0.0;
        };
        if reset {
            // Suppressing an old automatic page start joins two lines that had no stored
            // page-relative gap. For different paragraphs include their paragraph spacing.
            gap + if first {
                previous_bottom + paragraph_top
            } else {
                0.0
            }
        } else {
            line.v_pos.saturating_sub(end).max(0) as f32 / 100.0
        }
    }
}

#[cfg(test)]
mod cached_equation_flow_tests {
    use super::*;

    fn fixed_items(
        before: bool,
        after: bool,
        equation_width: f32,
        first_indent: f32,
        align: Option<f32>,
    ) -> (PageList, Vec<WrappedLine>) {
        let mut items = Vec::new();
        if before {
            items.push(super::tab_width_tests::dummy_glyph_run_with_widths(
                "B",
                &[8.0],
            ));
        }
        items.push(InlineItem::Equation(Box::new(
            crate::equation::EqBox::test_box(equation_width),
        )));
        if after {
            // The following no-break space may not attach a text run to an over-wide equation.
            items.push(super::tab_width_tests::dummy_glyph_run_with_widths(
                " A",
                &[2.0, 4.0],
            ));
        }
        let mut page = PageList {
            width_pt: 100.0,
            height_pt: 100.0,
            items: Vec::new(),
        };
        let mut lines = Vec::new();
        place_wrapped(
            &mut page,
            items,
            10.0,
            None,
            14.0,
            30.0,
            16.0,
            false,
            &[],
            first_indent,
            &[],
            Some(&mut lines),
            &mut RenderIssueAccumulator::new(),
            align,
        );
        (page, lines)
    }

    fn equation_rule(page: &PageList) -> (f32, f32, f32) {
        page.items
            .iter()
            .find_map(|item| {
                let Item::Path { commands, .. } = item else {
                    return None;
                };
                match commands.as_slice() {
                    [PathCmd::MoveTo(left, y), PathCmd::LineTo(right, _)] => {
                        Some((*left, *right, *y))
                    }
                    _ => None,
                }
            })
            .expect("natural equation rule")
    }

    #[test]
    fn overwide_equation_owns_an_unscaled_line_and_preserves_following_text() {
        for align in [None, Some(0.5), Some(1.0)] {
            let (page, lines) = fixed_items(true, true, 45.0, 0.0, align);
            assert_eq!(equation_rule(&page), (10.0, 55.0, lines[1].baseline));
            assert_eq!(
                lines.len(),
                3,
                "leading text, equation, and trailing text each own a line"
            );
            let baselines: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { y, .. } => Some(*y),
                    _ => None,
                })
                .collect();
            assert_eq!(baselines, [lines[0].baseline, lines[2].baseline]);
        }
    }

    #[test]
    fn overwide_first_item_does_not_leave_a_blank_line() {
        let (page, lines) = fixed_items(false, true, 45.0, 0.0, Some(1.0));
        assert_eq!(lines.len(), 2);
        assert_eq!(equation_rule(&page), (10.0, 55.0, lines[0].baseline));
        assert!(!page.items.is_empty());
    }

    #[test]
    fn equation_fits_on_a_fresh_line_when_the_current_line_is_narrower() {
        for indent in [0.0, 10.0] {
            let (page, lines) = fixed_items(true, false, 25.0, indent, None);
            assert_eq!(lines.len(), 2);
            assert_eq!(equation_rule(&page), (10.0, 35.0, lines[1].baseline));
        }
    }

    fn cell_equation(inline: bool, width: i32, height: i32) -> Control {
        Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"eqed",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: Some(Box::new(hwp_model::Equation {
                script: "matrix{Q & Q # Q & Q # Q & Q}".into(),
                inline,
                width,
                height,
                ..hwp_model::Equation::authored()
            })),
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    fn source_paragraph(pattern: &[bool], script: &str) -> Paragraph {
        let mut para = Paragraph::default();
        for &equation in pattern {
            if equation {
                let mut control = cell_equation(true, 0, 0);
                if let Control::Generic(g) = &mut control {
                    g.equation.as_mut().unwrap().script = script.into();
                }
                para.chars.push(HwpChar::ExtCtrl {
                    code: 11,
                    ctrl_id: *b"eqed",
                    payload: vec![0; 12],
                    ctrl_index: Some(para.controls.len() as u32),
                });
                para.controls.push(control);
            } else {
                para.chars.push(HwpChar::Text('i'));
            }
        }
        para
    }

    /// A measured first line can start on the column edge: a hanging paragraph with no left
    /// margin gives `margin_left - indent` = 60 pt as its automatic stop, and an inset of zero on
    /// the measured line. The width estimate that decides whether a saved line with an inline
    /// equation reflows keeps that stop, so a line drawn between the 40 pt grid and the 60 pt stop
    /// overflows the saved width.
    #[test]
    fn measured_equation_line_with_zero_inset_keeps_the_automatic_stop() {
        let mut doc = hwp_convert::from_markdown("i");
        doc.header.tab_defs.clear();
        doc.header.tab_stops = vec![hwp_model::TabDef {
            attr: 1, // autoTabLeft, no declared stops
            items: Vec::new(),
        }];
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape.margin_left = 0;
        shape.indent = -12000; // -60 pt, a hanging indent
        shape.margin_right = 0;
        shape.tab_def_id = 0;
        doc.header.para_shapes.push(shape);
        let line_shape = hwp_model::ParaShapeId((doc.header.para_shapes.len() - 1) as u16);

        let mut para = source_paragraph(&[true], "matrix{Q & Q # Q & Q # Q & Q}");
        para.para_shape = line_shape;
        para.chars.insert(
            0,
            HwpChar::InlineCtrl {
                code: hwp_model::ctrl_char::TAB,
                payload: vec![0; 12],
            },
        );

        // The equation's width comes from the shaper, so the saved width is set 10 pt above the
        // text after the tab: one stop past the 40 pt grid and 10 pt short of the 60 pt one.
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let items = shape_range_page(
            &mut fonts,
            &doc,
            &para,
            (0, para.wchar_len()),
            &std::collections::HashMap::new(),
            None,
            true,
            &mut RenderIssueAccumulator::new(),
        );
        assert!(
            items
                .iter()
                .any(|item| matches!(item, InlineItem::Equation(_))),
            "the inline equation must be measured as an equation box"
        );
        let content: f32 = items
            .iter()
            .map(|item| match item {
                InlineItem::Equation(eq) => eq.width,
                InlineItem::Run(run) => run.width_pt,
                _ => 0.0,
            })
            .sum();
        assert!(content > 0.0, "the measured items must have a width");
        para.line_segs = vec![hwp_model::LineSeg {
            text_start: 0,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: ((content + 50.0) * 100.0).round() as i32,
            flags: 0,
        }];

        let tabs = crate::tab::tab_stops(&doc, &para);
        let lines = measure_cached_equation_lines(&mut fonts, &doc, &para, &tabs);
        assert!(
            lines[0].overflows,
            "the automatic stop 60 pt from the column edge overflows the saved line; the 40 pt \
             grid would leave 10 pt to spare"
        );
    }

    // Keep these boundaries independent of the host fonts. The isolated layout
    // face gives each A a 5.4 pt advance at 10 pt. A spacer leaves 24 pt for
    // the kept paragraph, enough for one line but not two.
    fn keep_boundary(width: i32, space_after: i32, flags: u32, letters: usize) -> Document {
        let mut doc = hwp_convert::from_markdown("A");
        let first = &mut doc.sections[0].paragraphs[0];
        let Control::SectionDef(def) = &mut first.controls[0] else {
            panic!("missing page setup");
        };
        let page = def.page.as_mut().unwrap();
        page.width.0 = page.margin_left.0 + width + page.margin_right.0;
        page.height.0 = page.margin_top.0
            + page.margin_header.0
            + 9000
            + page.margin_bottom.0
            + page.margin_footer.0;
        doc.header.char_shapes[0].base_size = 1000;
        let mut spacer = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        spacer.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
        doc.header.para_shapes.push(hwp_model::ParaShape {
            spacing_bottom: space_after * 200,
            line_spacing: 160,
            ..Default::default()
        });
        let kept = Paragraph {
            para_shape: hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16),
            chars: vec![HwpChar::Text('A'); letters],
            ..Default::default()
        };
        doc.header.para_shapes.push(hwp_model::ParaShape {
            attr1: flags,
            line_spacing: 160,
            ..Default::default()
        });
        spacer.controls = std::mem::take(&mut first.controls);
        doc.sections[0].paragraphs = vec![spacer, kept];
        doc
    }

    fn kept_position(doc: &mut Document) -> (usize, f32) {
        let mut fonts = crate::fonts::tests::isolated_layout_font(doc);
        let (_, map) =
            layout_document_with_segments(doc, &mut fonts, &mut RenderIssueAccumulator::new());
        let index = doc.sections[0]
            .paragraphs
            .iter()
            .position(|p| keep_flags(doc, p) != (false, false))
            .unwrap();
        let id = crate::segment_id::paragraph_id(
            &crate::segment_id::SegmentPath {
                section: 0,
                indices: vec![index],
            },
            &doc.sections[0].paragraphs[index],
        );
        let row = map.rows.iter().find(|r| r.id == id).unwrap();
        (row.page, row.bbox.unwrap().x0)
    }

    fn keep_anchor(doc: &mut Document, code: u16, control: Control) {
        let para = &mut doc.sections[0].paragraphs[1];
        para.chars.push(HwpChar::ExtCtrl {
            code,
            ctrl_id: control.ctrl_id(),
            payload: vec![0; 12],
            ctrl_index: Some(para.controls.len() as u32),
        });
        para.controls.push(control);
    }

    fn floating_picture(doc: &mut Document) -> Control {
        doc.bin_streams.push(hwp_model::BinStream {
            name: "img".into(),
            data: vec![0; 8],
        });
        Control::Picture(hwp_model::Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(6000),
            height: HwpUnit(5000),
            treat_as_char: false,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: Some(hwp_model::GsoPlacement {
                vert_rel_to: 2,
                horz_rel_to: 3,
                width: 6000,
                height: 5000,
                text_wrap: hwp_model::TextWrap::InFrontOfText,
                ..Default::default()
            }),
            caption: None,
            bin_ref: hwp_model::BinRef::ItemRef("img".into()),
            extras: Vec::new(),
        })
    }

    /// #880: a paragraph that holds only a floating picture is as tall as an empty one, but its
    /// line has to fit the page: 8 pt are left for a line of 10 pt. Past a column break the
    /// picture has no measured anchor and starts at the line.
    #[test]
    fn a_picture_paragraph_that_does_not_fit_moves_to_the_next_page() {
        for (flags, column_break) in [(0, false), (0, true), (1 << 17, false), (1 << 17, true)] {
            let mut doc = keep_boundary(10000, 66, flags, 0);
            let picture = floating_picture(&mut doc);
            keep_anchor(&mut doc, 11, picture);
            doc.sections[0].paragraphs.push(Paragraph {
                chars: vec![HwpChar::Text('A')],
                ..Default::default()
            });
            if column_break {
                doc.sections[0].paragraphs[0].header.break_type |= 0x08;
            }
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let list = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
            let drawn: Vec<_> = list
                .pages
                .iter()
                .enumerate()
                .flat_map(|(at, page)| page.items.iter().map(move |item| (at, page, item)))
                .filter_map(|(at, page, item)| match item {
                    Item::Image { y, h, .. } => Some((at, y + h <= page.height_pt)),
                    _ => None,
                })
                .collect();
            assert_eq!(
                drawn,
                [(1, true)],
                "keep flags {flags:#x}, column break {column_break}"
            );
        }
    }

    /// #880: a listed paragraph that holds only a floating picture takes its number with and
    /// without a saved line cache. An empty listed paragraph takes none without one.
    #[test]
    fn a_listed_picture_paragraph_takes_its_number_in_both_passes() {
        let markers = |picture: bool, cached: bool| {
            let mut doc = hwp_convert::from_markdown("1. A\n2. B\n3. A");
            let shapes = &doc.header.para_shapes;
            let listed: Vec<usize> = (0..doc.sections[0].paragraphs.len())
                .filter(|&at| {
                    let para = &doc.sections[0].paragraphs[at];
                    shapes[para.para_shape.0 as usize].head_type() == 2
                })
                .collect();
            assert_eq!(listed.len(), 3);
            let control = floating_picture(&mut doc);
            let blank = &mut doc.sections[0].paragraphs[listed[1]];
            blank.chars.clear();
            if picture {
                blank.chars.push(HwpChar::ExtCtrl {
                    code: 11,
                    ctrl_id: control.ctrl_id(),
                    payload: vec![0; 12],
                    ctrl_index: Some(blank.controls.len() as u32),
                });
                blank.controls.push(control);
            }
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            if cached {
                let mut warnings = RenderIssueAccumulator::new();
                crate::lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut warnings);
            }
            layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new())
                .pages
                .iter()
                .flat_map(|page| &page.items)
                .filter_map(|item| match item {
                    Item::Glyphs { run, .. } if run.text.contains('.') => {
                        Some(run.text.trim().to_string())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for cached in [false, true] {
            assert_eq!(
                markers(true, cached),
                ["1.", "2.", "3."],
                "cached: {cached}"
            );
        }
        assert_eq!(markers(false, false), ["1.", "2."]);
    }

    #[test]
    fn keep_flow_picture_and_caption_bind_the_following_paragraph() {
        // 64 pt remain. The 42 pt picture fits with the next line until
        // a caption occupies the space between them.
        let mut doc = keep_boundary(10000, 10, 1 << 17, 0);
        doc.bin_streams.push(hwp_model::BinStream {
            name: "img".into(),
            data: vec![0; 8],
        });
        keep_anchor(
            &mut doc,
            11,
            Control::Picture(hwp_model::Picture {
                instance_id: None,
                common_data: Vec::new(),
                width: HwpUnit(6000),
                height: HwpUnit(4200),
                treat_as_char: true,
                z_order: 0,
                vert_offset: 0,
                horz_offset: 0,
                description: None,
                crop: None,
                flip: 0,
                rotation: None,
                brightness: 0,
                contrast: 0,
                effect_flags: 0,
                effects_raw: Vec::new(),
                placement: None,
                caption: Some(Caption {
                    side: CaptionSide::Bottom,
                    direction: hwp_model::CaptionDirection::Horizontal,
                    gap: 200,
                    width: None,
                    last_width: 0,
                    paragraphs: vec![Paragraph {
                        chars: vec![HwpChar::Text('A')],
                        ..Default::default()
                    }],
                }),
                bin_ref: hwp_model::BinRef::ItemRef("img".into()),
                extras: Vec::new(),
            }),
        );
        doc.sections[0].paragraphs.push(Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        });
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let (_, map) =
            layout_document_with_segments(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
        let pages: Vec<_> = map
            .rows
            .iter()
            .filter(|r| r.kind == "para" && (r.id.ends_with(".0.1") || r.id.ends_with(".0.2")))
            .map(|r| r.page + 1)
            .collect();
        assert_eq!(
            pages,
            [2, 2],
            "the captioned picture must move with the next paragraph"
        );
        let picture = |doc: &mut Document, height, side| {
            let Control::Picture(pic) = &mut doc.sections[0].paragraphs[1].controls[0] else {
                unreachable!()
            };
            pic.height = HwpUnit(height);
            pic.caption.as_mut().unwrap().side = side;
        };
        picture(&mut doc, 4200, CaptionSide::Left);
        assert_eq!(
            kept_position(&mut doc).0,
            0,
            "a side caption takes no extra height"
        );
        picture(&mut doc, 7000, CaptionSide::Top);
        assert_eq!(oversized_keep_group(&doc, &mut fonts), Some((0, 1)));
    }

    fn keep_number(id: [u8; 4]) -> Control {
        Control::Generic(hwp_model::GenericControl {
            ctrl_id: id,
            data: vec![0; 12],
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    #[test]
    fn keep_flow_measurement_leaves_the_draw_pass_unchanged() {
        // This group fits in place. Switching on the lookahead must not
        // consume list numbers, note marks, page numbers or output slots.
        let mut doc = keep_boundary(20000, 0, 2 << 23, 3);
        doc.header.properties.start_numbers[0] = 100;
        keep_anchor(&mut doc, 17, keep_number(*b"fn  "));
        keep_anchor(&mut doc, 18, keep_number(*b"atno"));
        let following = doc.sections[0].paragraphs[1].clone();
        // A truncated text box issues one warning every time it is drawn.
        let Control::Generic(mut invalid) = keep_number(*b"gso ") else {
            unreachable!()
        };
        invalid.paragraph_lists.push(hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: Vec::new(),
        });
        keep_anchor(&mut doc, 11, Control::Generic(invalid));
        doc.sections[0].paragraphs.push(following);

        let draw = |doc: &mut Document| {
            let mut fonts = crate::fonts::tests::isolated_layout_font(doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (list, map) = layout_document_with_segments(doc, &mut fonts, &mut warnings);
            let charged = warnings.display_items_charged();
            let text: Vec<_> = list
                .pages
                .iter()
                .flat_map(|p| &p.items)
                .filter_map(|item| match item {
                    Item::Glyphs { x, y, run } => Some((*x, *y, run.text.clone())),
                    _ => None,
                })
                .collect();
            let anchors = synthesized_body_anchors(doc, &mut fonts, &mut warnings);
            assert!(anchors.section_complete(0));
            let slots: Vec<_> = (0..doc.sections[0].paragraphs.len())
                .map(|i| {
                    let anchor = anchors.slot(0, i).unwrap();
                    (anchor.v_pos, anchor.starts_page)
                })
                .collect();
            (
                warnings.finish(),
                charged,
                text,
                map,
                slots,
                fonts.issues.finish(),
            )
        };
        let baseline = draw(&mut doc);
        assert!(baseline.0.issues.iter().any(|issue| {
            issue.code == RenderIssueCode::TextBoxGeometryInvalidOmitted && issue.count == 1
        }));
        doc.header.para_shapes.last_mut().unwrap().attr1 |= 1 << 17;
        assert_eq!(draw(&mut doc), baseline);
    }

    #[test]
    fn keep_flow_note_mark_wraps_the_kept_line() {
        // The ten letters take 54 of 55 pt. Either note mark forces a
        // second line. Empty note bodies isolate the mark's own advance.
        for id in [*b"fn  ", *b"en  "] {
            let mut doc = keep_boundary(5500, 46, 1 << 18, 10);
            assert_eq!(kept_position(&mut doc).0, 0);
            keep_anchor(&mut doc, 17, keep_number(id));
            assert_eq!(
                kept_position(&mut doc).0,
                1,
                "the note marker must take part in wrapping"
            );
        }
    }

    #[test]
    fn keep_flow_wraps_the_visible_page_number() {
        let mut doc = keep_boundary(10000, 46, 1 << 18, 17);
        keep_anchor(&mut doc, 18, keep_number(*b"atno"));
        doc.header.properties.start_numbers[0] = 100;
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "the three-digit page number adds a second line"
        );
        doc.header.properties.start_numbers[0] = 1;
        assert_eq!(kept_position(&mut doc).0, 0, "a single digit still fits");
    }

    #[test]
    fn keep_flow_counts_only_an_in_flow_equation_box() {
        let mut doc = keep_boundary(10000, 46, 1 << 18, 1);
        keep_anchor(&mut doc, 11, cell_equation(true, 2000, 4000));
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "the sized inline box exceeds the remaining height"
        );
        doc.sections[0].paragraphs[1].controls[0] = cell_equation(false, 2000, 4000);
        assert_eq!(
            kept_position(&mut doc).0,
            0,
            "a floating equation consumes no line height"
        );
    }

    fn keep_columns(count: u16) -> hwp_model::ColumnDef {
        hwp_model::ColumnDef {
            count,
            kind: 0,
            direction: 0,
            same_width: true,
            gap: 1000,
            widths: Vec::new(),
            gaps: Vec::new(),
            divider: None,
        }
    }

    fn keep_saved_line(v_pos: i32, seg_width: i32, flags: u32) -> hwp_model::LineSeg {
        hwp_model::LineSeg {
            text_start: 0,
            v_pos,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width,
            flags,
        }
    }

    pub(super) fn column_control(columns: hwp_model::ColumnDef) -> Control {
        Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"cold",
            column_def: Some(columns),
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    /// #1005: without saved lines a paragraph takes its own line spacing, in one column and above a
    /// column change, so the next one starts where the synthesized lines put it. At 160 percent the
    /// distance is Hangul's (design doc 07, G1 body spacing evidence); the other values follow the
    /// same sum of text size, line spacing and paragraph spacing.
    #[test]
    fn a_paragraph_without_saved_lines_advances_by_its_line_spacing() {
        // Line spacing kind, stored value, line advance of 10 pt text in HWPUNIT.
        for (kind, value, advance) in [
            (0, 100, 1000),
            (0, 130, 1300),
            (0, 160, 1600),
            (0, 200, 2000),
            (1, 1600, 800),
            (1, 4000, 2000),
            (2, 600, 1300),
            (3, 1000, 1000),
            (3, 3000, 1500),
        ] {
            for columns in [1, 2] {
                let mut doc = hwp_convert::from_markdown("A\n\nA\n\nA\n\nA\n\nA");
                for shape in &mut doc.header.para_shapes {
                    shape.line_spacing_type = kind;
                    shape.line_spacing = value;
                    shape.spacing_top = 200;
                    shape.spacing_bottom = 400;
                }
                let paras = &mut doc.sections[0].paragraphs;
                assert_eq!(paras.len(), 5);
                for para in paras.iter_mut() {
                    para.line_segs.clear();
                }
                if columns == 2 {
                    paras[0].controls.push(column_control(keep_columns(1)));
                    paras[3].controls.push(column_control(keep_columns(2)));
                }
                let case = format!("kind {kind}, value {value}, columns {columns}");
                // The first three share a column. The space between two paragraphs is 1 + 2.
                let drawn = drawn_baselines(&mut doc);
                for pair in drawn[..3].windows(2) {
                    let step = pair[1].1 - pair[0].1;
                    let want = advance as f32 / 100.0 + 3.0;
                    assert!(
                        (step - want).abs() < 0.05,
                        "{case}: {step} drawn, {want} saved"
                    );
                }
                let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                let mut warnings = crate::RenderIssueAccumulator::new();
                let anchors = synthesized_body_anchors(&doc, &mut store, &mut warnings);
                let preview = (0..5)
                    .map(|at| anchors.slot(0, at).expect("anchor").v_pos)
                    .collect::<Vec<_>>();
                crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                let saved = doc.sections[0]
                    .paragraphs
                    .iter()
                    .map(|para| para.line_segs[0].v_pos)
                    .collect::<Vec<_>>();
                assert_eq!(preview, saved, "{case}");
                for pair in preview[..3].windows(2) {
                    assert_eq!(pair[1] - pair[0], advance + 300, "{case}");
                }
            }
        }
    }

    /// `count` one-line paragraphs of 10 pt text without saved lines, without space around them,
    /// at `percent` line spacing, on a page with no margins and a body of `height` points.
    fn spaced_lines(count: usize, percent: i32, height: i32) -> Document {
        let mut doc = hwp_convert::from_markdown(&vec!["A"; count].join("\n\n"));
        for shape in &mut doc.header.para_shapes {
            shape.line_spacing_type = 0;
            shape.line_spacing = percent;
            shape.spacing_top = 0;
            shape.spacing_bottom = 0;
        }
        let paras = &mut doc.sections[0].paragraphs;
        assert_eq!(paras.len(), count);
        for para in paras.iter_mut() {
            para.line_segs.clear();
        }
        let Control::SectionDef(def) = &mut paras[0].controls[0] else {
            panic!("the first control defines the section");
        };
        let page = def.page.as_mut().expect("page");
        for margin in [
            &mut page.margin_top,
            &mut page.margin_bottom,
            &mut page.margin_header,
            &mut page.margin_footer,
        ] {
            margin.0 = 0;
        }
        page.height.0 = height * 100;
        doc
    }

    /// Gives the paragraphs in `range` a copy of their paragraph shape changed by `change`.
    fn reshape(
        doc: &mut Document,
        range: std::ops::Range<usize>,
        change: impl Fn(&mut hwp_model::ParaShape),
    ) {
        for at in range {
            let para = &mut doc.sections[0].paragraphs[at];
            let mut shape = doc.header.para_shapes[para.para_shape.0 as usize].clone();
            change(&mut shape);
            para.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
            doc.header.para_shapes.push(shape);
        }
    }

    /// The first-line positions of the preview of a document without saved lines.
    fn preview_positions(doc: &mut Document) -> Vec<(i32, bool)> {
        let mut store = crate::fonts::tests::isolated_layout_font(doc);
        let mut warnings = crate::RenderIssueAccumulator::new();
        let anchors = synthesized_body_anchors(doc, &mut store, &mut warnings);
        (0..doc.sections[0].paragraphs.len())
            .map(|at| anchors.slot(0, at).expect("anchor"))
            .map(|anchor| (anchor.v_pos, anchor.starts_page))
            .collect()
    }

    /// A group kept together is measured with the advance its paragraphs are drawn with.
    #[test]
    fn a_kept_group_is_measured_by_its_line_spacing() {
        // Percent, group size, body height, and whether the group needs the next page after one
        // line: 20 + 9 * 20 + 16 = 216 of 210 points, and 10 + 10 * 10 + 16 = 126 of 180.
        for (percent, group, height, moves) in [(200, 10, 210, true), (100, 11, 180, false)] {
            let mut doc = spaced_lines(group + 1, percent, height);
            reshape(&mut doc, 1..group, |shape| shape.attr1 |= 1 << 17);
            let (_, starts_page) = preview_positions(&mut doc)[1];
            assert_eq!(starts_page, moves, "{percent} percent");
        }
    }

    /// In one column and in two, a kept group stays where it fits with the advance its lines are
    /// drawn with, and else moves as a whole to the next column or page.
    #[test]
    fn a_kept_group_moves_only_when_its_drawn_lines_do_not_fit() {
        for (columns, percent, height) in [1, 2]
            .into_iter()
            .flat_map(|columns| [60, 100, 130, 160, 200].map(|percent| (columns, percent)))
            .flat_map(|(columns, percent)| (60..180).step_by(7).map(move |h| (columns, percent, h)))
        {
            // Two lines, then seven of which the first six are kept with the next.
            let advance = percent as f32 / 10.0;
            let need = 6.0 * advance + 16.0;
            if need > height as f32 {
                continue;
            }
            let mut doc = spaced_lines(9, percent, height);
            reshape(&mut doc, 2..8, |shape| shape.attr1 |= 1 << 17);
            let first = &mut doc.sections[0].paragraphs[0];
            first.controls.push(column_control(keep_columns(columns)));
            let drawn = drawn_baselines(&mut doc);
            let top = if 2.0 * advance + need <= height as f32 {
                2.0 * advance
            } else {
                0.0
            };
            for (line, at) in drawn[2..].iter().enumerate() {
                let expected = top + 12.0 + line as f32 * advance;
                assert!(
                    (at.1 - expected).abs() < 0.1,
                    "{columns} columns, {percent} percent, {height}: {drawn:?}"
                );
            }
        }
    }

    /// The page and the baseline of the first letter of every paragraph with text, as drawn.
    fn drawn_baselines(doc: &mut Document) -> Vec<(usize, f32)> {
        let mut store = crate::fonts::tests::isolated_layout_font(doc);
        let mut warnings = crate::RenderIssueAccumulator::new();
        layout_document(doc, &mut store, &mut warnings)
            .pages
            .iter()
            .enumerate()
            .flat_map(|(at, page)| page.items.iter().map(move |item| (at, item)))
            .filter_map(|(at, item)| match item {
                Item::Glyphs { y, run, .. } if run.text.starts_with('A') => Some((at, *y)),
                _ => None,
            })
            .collect()
    }

    /// Gives the letters of paragraph `at` a copy of their character shape changed by `change`.
    fn restyle(doc: &mut Document, at: usize, change: impl Fn(&mut hwp_model::CharShape)) {
        let para = &mut doc.sections[0].paragraphs[at];
        let id = para.char_shape_runs.first().map_or(0, |run| run.1.0);
        let mut shape = doc.header.char_shapes[id as usize].clone();
        change(&mut shape);
        let id = hwp_model::CharShapeId(doc.header.char_shapes.len() as u16);
        para.char_shape_runs = vec![(0, id)];
        doc.header.char_shapes.push(shape);
    }

    fn shading() -> hwp_model::BorderFill {
        hwp_model::BorderFill {
            fill_type: 1,
            bg_color: Some(0x00CC_CCCC),
            ..Default::default()
        }
    }

    /// Puts `fill` behind or around the paragraphs in `range`.
    fn paint(doc: &mut Document, range: std::ops::Range<usize>, fill: hwp_model::BorderFill) {
        doc.header.border_fills.push(fill);
        let id = doc.header.border_fills.len() as u16;
        reshape(doc, range, |shape| shape.border_fill_id = id);
    }

    /// A floating picture with the given text wrap.
    fn layered_picture(doc: &mut Document, wrap: hwp_model::TextWrap) -> Control {
        let mut picture = floating_picture(doc);
        let Control::Picture(pic) = &mut picture else {
            panic!("a picture");
        };
        pic.placement.as_mut().expect("placement").text_wrap = wrap;
        picture
    }

    /// Text set closer than its line box keeps the whole box next to a paragraph that paints a
    /// background or a border, of its own or of its letters, or holds an object in the flow, so
    /// that neither covers a letter. A picture in front of or behind the text takes no room and
    /// changes nothing.
    #[test]
    fn tight_text_stays_clear_of_what_the_next_paragraph_paints() {
        // How much closer the baselines are at 100 than at 160 percent, before and after the
        // changed paragraph.
        let closer = |change: &dyn Fn(&mut Document)| {
            let gaps = |percent| {
                let mut doc = spaced_lines(3, percent, 500);
                change(&mut doc);
                let at = drawn_baselines(&mut doc);
                assert_eq!(at.len(), 3);
                [at[1].1 - at[0].1, at[2].1 - at[1].1]
            };
            let (loose, tight) = (gaps(160), gaps(100));
            [loose[0] - tight[0], loose[1] - tight[1]].map(|gap| (gap * 100.0).round() as i32)
        };
        let line = hwp_model::BorderLine {
            line_type: 1,
            width: 1,
            color: 0,
        };
        let border = hwp_model::BorderFill {
            sides: [line; 4],
            ..Default::default()
        };
        let floating = |wrap: hwp_model::TextWrap| {
            closer(&|doc| {
                let picture = layered_picture(doc, wrap);
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, picture);
            })
        };
        let equation = |control: fn() -> Control| {
            closer(&|doc| keep_anchor(doc, hwp_model::ctrl_char::OBJECT, control()))
        };
        assert_eq!(
            [
                closer(&|_| {}),
                closer(&|doc| paint(doc, 1..2, shading())),
                closer(&|doc| paint(doc, 1..2, border.clone())),
                closer(&|doc| restyle(doc, 1, |shape| shape.shade_color = 0x00CC_CCCC)),
                closer(&|doc| {
                    doc.header.border_fills.push(shading());
                    let id = doc.header.border_fills.len() as u16;
                    restyle(doc, 1, |shape| shape.border_fill_id = id);
                }),
                floating(hwp_model::TextWrap::InFrontOfText),
                floating(hwp_model::TextWrap::BehindText),
                equation(|| cell_equation(true, 2000, 4000)),
                equation(|| cell_equation(true, 2000, 500)),
                equation(small_equation),
            ],
            [
                [600, 600],
                [0, 0],
                [0, 0],
                [0, 0],
                [0, 0],
                [600, 600],
                [600, 600],
                [0, 0],
                [0, 0],
                [0, 0],
            ],
            "plain, shaded, bordered, shaded letters, boxed letters, in front, behind, tall, \
             low and unsized inline equation"
        );
    }

    /// Smaller text after a tight heading is as far from it as the saved lines draw it, whether
    /// or not an empty paragraph stands between them.
    #[test]
    fn smaller_text_under_a_tight_heading_stays_readable() {
        for empty in [false, true] {
            let document = || {
                let mut doc = spaced_lines(3, 100, 500);
                restyle(&mut doc, 0, |shape| shape.base_size = 6000);
                if empty {
                    doc.sections[0].paragraphs[1].chars.clear();
                    restyle(&mut doc, 1, |shape| shape.base_size = 200);
                }
                doc
            };
            let distance = |at: Vec<(usize, f32)>| at[1].1 - at[0].1;
            let drawn = distance(drawn_baselines(&mut document()));
            let mut doc = document();
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let saved = distance(drawn_baselines(&mut doc));
            assert!(saved > 15.0, "{saved}");
            assert!((drawn - saved).abs() < 0.1, "{empty}: {drawn} {saved}");
        }
    }

    /// What is not drawn as text, and text of normal spacing in between, do not lower the text
    /// under a tight heading: a picture behind a blank line, a script size that no letter uses,
    /// and a line at 160 percent.
    #[test]
    fn only_drawn_text_right_under_a_tight_heading_is_lowered() {
        // 24 and 16 points down in a `.hwp`; the preview's baseline is 1.2 times the size below
        // the top, so 1.2 * 14 points less.
        let heading = |doc: &mut Document| restyle(doc, 0, |shape| shape.base_size = 2400);
        let mut blank = spaced_lines(3, 100, 500);
        heading(&mut blank);
        reshape(&mut blank, 1..3, |shape| shape.line_spacing = 160);
        blank.sections[0].paragraphs[1].chars.clear();
        let picture = layered_picture(&mut blank, hwp_model::TextWrap::BehindText);
        keep_anchor(&mut blank, hwp_model::ctrl_char::OBJECT, picture);

        let mut scripts = spaced_lines(2, 100, 500);
        restyle(&mut scripts, 1, |shape| {
            shape.rel_sizes = [10, 100, 10, 10, 10, 10, 10]
        });

        let mut normal = spaced_lines(3, 100, 500);
        restyle(&mut normal, 0, |shape| shape.base_size = 6000);
        reshape(&mut normal, 1..2, |shape| shape.line_spacing = 160);
        let last_gap = |doc: &mut Document| {
            let at = drawn_baselines(doc);
            let [.., (_, above), (_, last)] = at[..] else {
                panic!("two lines of text");
            };
            ((last - above) * 10.0).round() as i32
        };
        assert_eq!(
            [blank, scripts, normal].map(|mut doc| last_gap(&mut doc)),
            [232, 100, 160]
        );
    }

    /// The text above a kept group lowers its first paragraph once, and does not count against a
    /// page of its own.
    #[test]
    fn a_kept_group_under_a_tight_heading_is_measured_once() {
        // 60 points for the heading, then 17.5 lower 41 lines of 16 points: 733.5 points.
        let mut doc = spaced_lines(42, 160, 740);
        restyle(&mut doc, 0, |shape| shape.base_size = 6000);
        reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
        reshape(&mut doc, 1..41, |shape| shape.attr1 |= 1 << 17);
        let first = drawn_baselines(&mut doc)[1].0;

        // A blank first line leaves the 17.5 points to the line after it: 673.5 here, and 656 of
        // 660 on the next page.
        doc.sections[0].paragraphs[1].chars.clear();
        let Control::SectionDef(def) = &mut doc.sections[0].paragraphs[0].controls[0] else {
            panic!("the first control defines the section");
        };
        def.page.as_mut().expect("page").height.0 = 66000;
        assert_eq!([first, drawn_baselines(&mut doc)[1].0], [0, 1]);
    }

    /// An empty paragraph that is not high enough to pass the band of a tight heading leaves the
    /// rest of it to the shaded paragraph after it.
    #[test]
    fn a_blank_spacer_does_not_end_the_band_of_a_tight_heading() {
        let mut doc = spaced_lines(3, 100, 500);
        restyle(&mut doc, 0, |shape| shape.base_size = 2400);
        doc.sections[0].paragraphs[1].chars.clear();
        restyle(&mut doc, 1, |shape| shape.base_size = 200);
        paint(&mut doc, 2..3, shading());
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let (top, _) = first_stroke(&doc, &mut store);
        assert!((top - 24.0 * 1.6).abs() < 0.1, "{top}");
    }

    /// A group kept together is measured with the distance that its boxes are drawn with.
    #[test]
    fn a_kept_group_counts_the_bands_its_boxes_keep() {
        // One line and eleven of 16 points are 192 of 180, without boxes 10 + 10 * 10 + 16 = 126.
        for shaded in [false, true] {
            let mut doc = spaced_lines(12, 100, 180);
            if shaded {
                paint(&mut doc, 1..12, shading());
            }
            reshape(&mut doc, 1..11, |shape| shape.attr1 |= 1 << 17);
            assert_eq!(drawn_baselines(&mut doc)[1].0, usize::from(shaded));
        }
    }

    /// The first stroke on the first page: a note separator or a column divider.
    fn first_stroke(doc: &Document, store: &mut FontStore) -> (f32, f32) {
        let mut warnings = crate::RenderIssueAccumulator::new();
        let list = layout_document(doc, store, &mut warnings);
        let (_, top, _, bottom) = list.pages[0]
            .items
            .iter()
            .find(|item| matches!(item, Item::Path { .. } | Item::Rect { .. }))
            .and_then(crate::item_bounds)
            .expect("a stroke");
        (top, bottom)
    }

    /// The endnote separator keeps its distance from the last text line, however tight that
    /// line is set: only the line before it is 6 points shorter at 100 than at 160 percent.
    #[test]
    fn the_endnote_separator_stays_below_the_last_tight_line() {
        let top = |percent| {
            let mut doc = spaced_lines(2, percent, 500);
            keep_anchor(
                &mut doc,
                hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
                keep_number(*b"en  "),
            );
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            first_stroke(&doc, &mut store).0
        };
        let step = top(160) - top(100);
        assert!((step - 6.0).abs() < 0.1, "the separator moved by {step}");
    }

    /// The columns after a switch start as far below a tight line as the saved lines say.
    #[test]
    fn columns_after_a_switch_start_where_the_saved_lines_start_them() {
        for percent in [100, 130, 160, 200] {
            let mut doc = spaced_lines(5, percent, 500);
            let mut two = keep_columns(2);
            two.divider = Some(hwp_model::BorderLine {
                line_type: 1,
                width: 1,
                color: 0,
            });
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            paras[3].controls.push(column_control(two));
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let preview = first_stroke(&doc, &mut store).0;
            let mut warnings = crate::RenderIssueAccumulator::new();
            crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let saved = first_stroke(&doc, &mut store).0;
            assert!(
                (preview - saved).abs() < 0.1,
                "{percent} percent: columns from {preview}, saved {saved}"
            );
        }
    }

    /// A table of one cell, 28 points high, that stands in the line without margins.
    fn low_inline_table() -> Control {
        let doc = hwp_convert::from_markdown("| A |\n|---|\n| A |");
        let mut control = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|para| &para.controls)
            .find(|control| matches!(control, Control::Table(_)))
            .expect("a table")
            .clone();
        let Control::Table(table) = &mut control else {
            panic!("a table");
        };
        table.rows = 1;
        table.row_cell_counts.truncate(1);
        table.cells.truncate(1);
        table.inner_margins = [0; 4];
        table.cells[0].margins = [0; 4];
        table.cells[0].height = HwpUnit(2800);
        table.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            width: table.cells[0].width.0,
            height: 2800,
            ..Default::default()
        });
        control
    }

    /// The text above a change of columns does not push down what comes after it.
    #[test]
    fn a_column_region_forgets_the_tight_text_above_it() {
        let mut doc = spaced_lines(3, 160, 500);
        reshape(&mut doc, 0..1, |shape| {
            shape.line_spacing = 100;
            shape.spacing_bottom = 7200;
        });
        restyle(&mut doc, 2, |shape| shape.shade_color = 0x00CC_CCCC);
        let paras = &mut doc.sections[0].paragraphs;
        paras[0].controls.push(column_control(keep_columns(1)));
        paras[1].controls.push(column_control(keep_columns(2)));
        let at = drawn_baselines(&mut doc);
        assert!((at[2].1 - at[1].1 - 16.0).abs() < 0.1, "{at:?}");
    }

    /// What a paragraph of a column region paints stays below the tight text above the region, in
    /// both columns. Its text, and the place where the columns open, do not move (#1005).
    #[test]
    fn a_column_region_keeps_its_shading_off_the_tight_text_above() {
        for (shaded, drawn_shade) in [(None, false), (Some(1), true), (Some(2), true)] {
            let mut doc = spaced_lines(4, 160, 500);
            // The heading advances by 60 and its text band ends at 96.
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
            restyle(&mut doc, 0, |shape| shape.base_size = 6000);
            if let Some(at) = shaded {
                restyle(&mut doc, at, |shape| shape.shade_color = 0x00CC_CCCC);
            }
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            paras[1].controls.push(column_control(keep_columns(2)));
            paras[3].header.break_type |= 0x08;
            let at = drawn_baselines(&mut doc);
            let mut plain = doc.clone();
            for shape in &mut plain.header.char_shapes {
                shape.shade_color = 0xFFFF_FFFF; // none
            }
            let plain = drawn_baselines(&mut plain);
            assert!(
                plain[1].1 - 12.0 < 96.0,
                "the region opens in the band: {plain:?}"
            );
            // The paragraph in the second column shows where the region opens.
            assert_eq!(at[3], plain[3], "{shaded:?}");
            let Some(index) = shaded else { continue };
            assert!(
                drawn_shade && at[index].1 - 12.0 >= 95.99,
                "{shaded:?} {at:?}"
            );
            if index == 2 {
                assert_eq!(at[1], plain[1]);
            }
        }

        // Shaded text that opens the second column, after a break or in the middle of a paragraph.
        for split in [false, true] {
            let mut doc = spaced_lines(3, 160, 200);
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
            restyle(&mut doc, 0, |shape| shape.base_size = 6000);
            restyle(&mut doc, 2, |shape| shape.shade_color = 0x00CC_CCCC);
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            paras[1].controls.push(column_control(keep_columns(2)));
            if split {
                // Ten lines of 16 from 96 on pass the page end at 200.
                let line = [HwpChar::CharCtrl(10), HwpChar::Text('A')];
                paras[2]
                    .chars
                    .extend(std::iter::repeat_n(line, 9).flatten());
            } else {
                paras[2].header.break_type |= 0x08;
            }
            let at = drawn_baselines(&mut doc);
            let first = if split {
                let high = at[2..].windows(2).position(|pair| pair[1].1 < pair[0].1);
                at[3 + high.expect("setup: a second column")]
            } else {
                at[2]
            };
            assert!(at[1].1 - 12.0 < 96.0, "setup: {at:?}");
            assert!((95.99..97.0).contains(&(first.1 - 12.0)), "{split}: {at:?}");
        }

        // The tight text stands in the first of two columns, and one column follows them.
        let mut doc = spaced_lines(3, 160, 500);
        reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
        restyle(&mut doc, 0, |shape| shape.base_size = 6000);
        restyle(&mut doc, 2, |shape| shape.shade_color = 0x00CC_CCCC);
        let paras = &mut doc.sections[0].paragraphs;
        paras[0].controls.push(column_control(keep_columns(2)));
        paras[1].header.break_type |= 0x08;
        paras[2].controls.push(column_control(keep_columns(1)));
        let at = drawn_baselines(&mut doc);
        assert!((at[1].1 - 12.0).abs() < 0.1, "setup: {at:?}");
        assert!(at[2].1 - 12.0 >= 95.99, "{at:?}");
    }

    /// A loose line spacing above a column region moves nothing in the region, also what is painted
    /// over the letters: the region opens where it does at 160 percent (#1005).
    #[test]
    fn a_loose_line_above_a_column_region_moves_nothing_in_it() {
        for shaded in [None, Some(1), Some(2)] {
            let at = [160, 200, 300].map(|percent| {
                let mut doc = spaced_lines(4, 160, 500);
                reshape(&mut doc, 0..1, |shape| shape.line_spacing = percent);
                restyle(&mut doc, 0, |shape| shape.base_size = 3000);
                if let Some(at) = shaded {
                    restyle(&mut doc, at, |shape| shape.shade_color = 0x00CC_CCCC);
                }
                let paras = &mut doc.sections[0].paragraphs;
                paras[0].controls.push(column_control(keep_columns(1)));
                paras[1].controls.push(column_control(keep_columns(2)));
                paras[3].header.break_type |= 0x08;
                drawn_baselines(&mut doc)
            });
            assert!(at[0][1].1 - 12.0 < 48.0, "setup: {at:?}");
            assert_eq!(at[0], at[1], "{shaded:?}");
            assert_eq!(at[0], at[2], "{shaded:?}");
        }
    }

    /// The line of an inline table is not tight, also where the paragraph's own text size needs more
    /// room than the table: shaded text in the columns below starts where plain text does (#1005).
    #[test]
    fn a_short_table_above_a_column_region_moves_nothing_in_it() {
        for percent in [100, 160, 200] {
            let at = [false, true].map(|shaded| {
                let mut doc = spaced_lines(4, 160, 500);
                reshape(&mut doc, 0..1, |shape| shape.line_spacing = percent);
                restyle(&mut doc, 0, |shape| shape.base_size = 4000);
                if shaded {
                    restyle(&mut doc, 1, |shape| shape.shade_color = 0x00CC_CCCC);
                }
                let paras = &mut doc.sections[0].paragraphs;
                paras[0].controls.push(column_control(keep_columns(1)));
                let table = low_inline_table();
                let index = paras[0].controls.len() as u16;
                paras[0].controls.push(table);
                paras[0].chars.retain(|ch| !matches!(ch, HwpChar::Text(_)));
                paras[0].chars.push(HwpChar::ExtCtrl {
                    code: 11,
                    ctrl_id: *b"tbl ",
                    payload: vec![0; 12],
                    ctrl_index: Some(index.into()),
                });
                paras[1].controls.push(column_control(keep_columns(2)));
                paras[3].header.break_type |= 0x08;
                drawn_baselines(&mut doc)
            });
            assert!(at[0][0].1 - 12.0 < 64.0, "setup: {at:?}");
            assert_eq!(at[0], at[1], "{percent}");
        }
    }

    /// Adds a PAGE field at the end of paragraph 1, and a control that hides it to paragraph 0.
    fn page_field(doc: &mut Document, hidden: bool) {
        let control = |id: &[u8; 4], data: Vec<u8>| {
            let Control::Generic(mut control) = column_control(keep_columns(1)) else {
                unreachable!()
            };
            (control.ctrl_id, control.column_def, control.data) = (*id, None, data);
            Control::Generic(control)
        };
        let paras = &mut doc.sections[0].paragraphs;
        if hidden {
            (paras[0].controls).push(control(b"pghd", (1u32 << 5).to_le_bytes().to_vec()));
        }
        let index = paras[1].controls.len() as u32;
        paras[1].chars.push(HwpChar::ExtCtrl {
            code: 18,
            ctrl_id: *b"atno",
            payload: vec![0; 12],
            ctrl_index: Some(index),
        });
        let number = vec![0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
        paras[1].controls.push(control(b"atno", number));
    }

    /// A page number that its page hides draws no text, so a line that holds only one is a blank
    /// line, and shading behind it covers nothing (#1005).
    #[test]
    fn a_hidden_page_number_is_not_tight_text() {
        for kept in [false, true] {
            let at = [(false, false), (true, false), (true, true)].map(|(field, hidden)| {
                let mut doc = spaced_lines(5, 160, 500);
                reshape(&mut doc, 1..2, |shape| shape.line_spacing = 100);
                if kept {
                    reshape(&mut doc, 1..2, |shape| shape.attr1 |= 1 << 17);
                }
                restyle(&mut doc, 1, |shape| shape.base_size = 2400);
                restyle(&mut doc, 2, |shape| shape.shade_color = 0x00CC_CCCC);
                doc.sections[0].paragraphs[1].chars.clear();
                if field {
                    page_field(&mut doc, hidden);
                }
                let at = drawn_baselines(&mut doc);
                at[1].1 - at[0].1
            });
            assert!(
                (at[1] - at[0] - 14.4).abs() < 0.1,
                "setup: a shown number is tight text: {at:?}"
            );
            assert!((at[2] - at[0]).abs() < 0.01, "kept {kept}: {at:?}");
        }
    }

    /// At 160 percent no text size is set tight, whatever its rounding and its relative size: a column region below a heading
    /// opens where it does at 200 percent (#1005).
    #[test]
    fn no_text_size_at_160_percent_counts_as_tight() {
        let mut off = Vec::new();
        let sizes = (1000..=8000).step_by(100).chain((1001..8000).step_by(97));
        let sizes = sizes.map(|size| (size, 100));
        let relative = [33, 80, 95, 130];
        let relative = relative.into_iter().flat_map(|percent| {
            (1001..8000)
                .step_by(211)
                .chain([3633])
                .map(move |size| (size, percent))
        });
        for (size, relative) in sizes.chain(relative) {
            let at = [160, 200, 300].map(|percent| {
                let mut doc = spaced_lines(4, 160, 500);
                reshape(&mut doc, 0..1, |shape| shape.line_spacing = percent);
                restyle(&mut doc, 0, |shape| {
                    (shape.base_size, shape.rel_sizes) = (size, [relative; 7]);
                });
                restyle(&mut doc, 1, |shape| shape.shade_color = 0x00CC_CCCC);
                let paras = &mut doc.sections[0].paragraphs;
                paras[0].controls.push(column_control(keep_columns(1)));
                paras[1].controls.push(column_control(keep_columns(2)));
                paras[3].header.break_type |= 0x08;
                drawn_baselines(&mut doc)
            });
            if at[0] != at[1] || at[0] != at[2] {
                off.push((size, relative, at.map(|at| at[1])));
            }
        }
        assert!(off.is_empty(), "{off:?}");
    }

    /// The line spacing is cut to whole HWPUNIT and the text band is not. The saved lines below count the
    /// cut spacing also in a section with a keep rule, whose positions come from the prepass.
    #[test]
    fn a_keep_rule_that_moves_nothing_keeps_the_saved_lines() {
        let mut off = Vec::new();
        for size in (1000..3000).step_by(7) {
            let saved = [false, true].map(|kept| {
                let mut doc = spaced_lines(5, 160, 500);
                for at in 0..5 {
                    restyle(&mut doc, at, |shape| shape.base_size = size);
                }
                if kept {
                    reshape(&mut doc, 4..5, |shape| shape.attr1 |= 1 << 18);
                }
                let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                let mut warnings = crate::RenderIssueAccumulator::new();
                crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                let paras = doc.sections[0].paragraphs.iter();
                paras
                    .map(|para| para.line_segs[0].v_pos)
                    .collect::<Vec<_>>()
            });
            if saved[0] != saved[1] {
                off.push((size, saved));
            }
        }
        assert!(off.is_empty(), "{} {:?}", off.len(), off.first());
    }

    /// A kept group that opens a column region is measured as it is drawn: the tight
    /// text above the region does not count.
    #[test]
    fn a_kept_group_forgets_the_tight_text_above_a_column_region() {
        let group = |height| {
            let mut doc = spaced_lines(4, 160, height);
            // The title's text band ends at 96 points, below the top of the region.
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 50);
            restyle(&mut doc, 0, |shape| shape.base_size = 6000);
            reshape(&mut doc, 2..3, |shape| shape.attr1 |= 1 << 17);
            restyle(&mut doc, 3, |shape| shape.shade_color = 0x00CC_CCCC);
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            // A switch in the middle of a page is measured below a saved line only (#787).
            paras[1].line_segs = vec![hwp_model::LineSeg {
                text_start: 0,
                v_pos: 2000,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width: 30000,
                flags: 0,
            }];
            paras[2].controls.push(column_control(keep_columns(2)));
            assert!(measured_two_column_switch(&doc.sections[0]).is_some());
            drawn_baselines(&mut doc)
        };
        let drawn = group(500);
        assert!(drawn.iter().all(|at| at.0 == 0), "{drawn:?}");
        // The text band ends 4 points below the last baseline.
        let fits = group((drawn[3].1 + 5.0) as i32);
        assert_eq!(fits, drawn);
    }

    /// In a column region the line of a lone picture is as tall as the picture or the text size,
    /// whichever is more, and the line spacing and the space after follow it (#881).
    #[test]
    fn a_picture_line_in_columns_keeps_its_line_spacing() {
        for percent in [100, 130, 160, 200] {
            for (height, size) in [(500, 1000), (500, 4000), (5000, 1000), (5000, 4000)] {
                for after in [0, 2000] {
                    let mut doc = spaced_lines(3, percent, 700);
                    let paras = &mut doc.sections[0].paragraphs;
                    paras[0].controls.push(column_control(keep_columns(2)));
                    paras[1].chars.clear();
                    let mut control = floating_picture(&mut doc);
                    let Control::Picture(picture) = &mut control else {
                        panic!()
                    };
                    picture.treat_as_char = true;
                    picture.height = HwpUnit(height);
                    let place = picture.placement.as_mut().unwrap();
                    place.treat_as_char = true;
                    place.height = height;
                    keep_anchor(&mut doc, hwp_model::ctrl_char::OBJECT, control);
                    restyle(&mut doc, 1, |shape| shape.base_size = size);
                    reshape(&mut doc, 1..2, |shape| shape.spacing_bottom = after);
                    let at = preview_positions(&mut doc);
                    assert_eq!(
                        at[2].0 - at[1].0,
                        height.max(size) + size * (percent - 100) / 100 + after / 2,
                        "{percent} percent, picture {height}, text {size}, space after {after}"
                    );
                }
            }
        }
    }

    /// A kept group around a table that is lower than its text size is measured as it is saved: it
    /// stays on a page that holds it, and no page change splits it.
    #[test]
    fn a_kept_table_line_is_measured_as_it_is_saved() {
        let group = |percent, height, kept| {
            let mut doc = spaced_lines(3, percent, height);
            doc.sections[0].paragraphs[1].chars.clear();
            keep_anchor(&mut doc, hwp_model::ctrl_char::OBJECT, low_inline_table());
            for at in [1, 2] {
                restyle(&mut doc, at, |shape| shape.base_size = 4000);
            }
            if kept {
                reshape(&mut doc, 1..2, |shape| shape.attr1 |= 1 << 17);
            }
            preview_positions(&mut doc)
        };
        // From the first page height that holds the group.
        for (percent, lowest) in [(100, 93), (200, 133)] {
            let mut whole = 0;
            for height in lowest..220 {
                let free = group(percent, height, false);
                let kept = group(percent, height, true);
                if free.iter().skip(1).all(|at| !at.1) {
                    whole += 1;
                    assert_eq!(kept, free, "{percent} percent, page of {height} points");
                }
                assert!(!kept[2].1, "{percent} percent, {height} points: {kept:?}");
            }
            assert!(
                (1..220 - lowest).contains(&whole),
                "{percent} percent: {whole}"
            );
        }
    }

    /// An empty paragraph between two column regions counts with its own text size, so the second
    /// region starts where the saved lines put it (#1000).
    #[test]
    fn an_empty_paragraph_between_column_regions_counts_its_own_size() {
        // The column definition of the paragraph is in its text or not.
        for (size, in_text) in [600, 1000, 2400]
            .map(|size| [(size, false), (size, true)])
            .concat()
        {
            let mut doc = spaced_lines(3, 160, 500);
            restyle(&mut doc, 1, |shape| shape.base_size = size);
            let paras = &mut doc.sections[0].paragraphs;
            paras[1].chars.clear();
            for at in [0, 2] {
                paras[at].controls.push(column_control(keep_columns(2)));
            }
            let one = column_control(keep_columns(1));
            if in_text {
                keep_anchor(&mut doc, hwp_model::ctrl_char::SECTION_COLUMN_DEF, one);
            } else {
                paras[1].controls.push(one);
            }
            let preview = drawn_baselines(&mut doc)[1].1;
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let saved = drawn_baselines(&mut doc)[1].1;
            // The first baseline of 10 point text is 12 points down here and 8.5 when saved.
            assert!(
                (preview - saved - 3.5).abs() < 0.1,
                "{size} {in_text}: preview {preview}, saved {saved}"
            );
        }
    }

    /// A blank paragraph that carries its column definition in the text has no letters to keep
    /// shading off: shaded text opens the region below it where plain text does.
    #[test]
    fn a_blank_paragraph_between_column_regions_keeps_nothing_below_it() {
        let top = |shade: u32| {
            let mut doc = spaced_lines(3, 200, 500);
            restyle(&mut doc, 1, |shape| shape.base_size = 4000);
            restyle(&mut doc, 2, |shape| shape.shade_color = shade);
            let paras = &mut doc.sections[0].paragraphs;
            paras[1].chars.clear();
            for (at, count) in [(0, 2), (2, 2)] {
                paras[at].controls.push(column_control(keep_columns(count)));
            }
            keep_anchor(
                &mut doc,
                hwp_model::ctrl_char::SECTION_COLUMN_DEF,
                column_control(keep_columns(1)),
            );
            drawn_baselines(&mut doc)[1].1
        };
        assert_eq!(top(0x00CC_CCCC), top(0xFFFF_FFFF));
    }

    /// Shaded text that fits the next column only inside the band of the tight text above the region
    /// goes to a new page.
    #[test]
    fn shaded_text_that_fits_no_column_clear_of_the_band_opens_a_page() {
        for (height, page) in [(127, 1), (129, 0)] {
            let mut doc = spaced_lines(3, 160, height);
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
            restyle(&mut doc, 0, |shape| shape.base_size = 6000);
            restyle(&mut doc, 2, |shape| {
                (shape.base_size, shape.shade_color) = (2000, 0x00CC_CCCC);
            });
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            paras[1].controls.push(column_control(keep_columns(2)));
            // Letters in the second paragraph fill the first column.
            let lines = (height - 72) / 16 - 1;
            for _ in 0..lines {
                paras[1]
                    .chars
                    .extend([HwpChar::CharCtrl(10), HwpChar::Text('A')]);
            }
            let at = drawn_baselines(&mut doc);
            let last = at[at.len() - 1];
            assert_eq!(last.0, page, "{height}: {at:?}");
            assert!(last.1 + 8.0 <= height as f32 + 0.01, "{height}: {at:?}");
        }
    }

    /// A picture moves to the next column only when it fits there below the band of the tight text
    /// above the region.
    #[test]
    fn a_picture_that_fits_no_column_clear_of_the_band_opens_a_page() {
        // The band ends at 96 and the picture is 28.35 high.
        for (height, page) in [(120, 1), (126, 0)] {
            let mut doc = spaced_lines(3, 160, height);
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
            restyle(&mut doc, 0, |shape| shape.base_size = 6000);
            let picture = inline_picture(&mut doc);
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].controls.push(column_control(keep_columns(1)));
            paras[1].controls.push(column_control(keep_columns(2)));
            paras[1]
                .chars
                .extend([HwpChar::CharCtrl(10), HwpChar::Text('A')]);
            paras[2].chars = vec![HwpChar::ExtCtrl {
                code: hwp_model::ctrl_char::OBJECT,
                ctrl_id: picture.ctrl_id(),
                payload: vec![0; 12],
                ctrl_index: Some(0),
            }];
            paras[2].controls = vec![picture];
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            let pages = layout_document(&doc, &mut store, &mut warnings).pages;
            let at = pages.iter().position(|page| {
                (page.items.iter()).any(|item| matches!(item, Item::Image { .. }))
            });
            assert_eq!(at, Some(page), "{height}");
        }
    }

    /// Spaces before a leader are not wrapped again where no text is set tight, and a leader that
    /// spans nothing draws nothing.
    #[test]
    fn leaders_are_measured_only_below_or_in_tight_text() {
        // Sixty spaces in two colors are sixty items.
        for percent in [160, 200] {
            let mut doc = spaced_lines(3, percent, 500);
            lone_tab(&mut doc, &[0, 0, 1]);
            let mut red = doc.header.char_shapes[0].clone();
            red.text_color = 0xFF;
            doc.header.char_shapes.push(red);
            let red = doc.header.char_shapes.len() as u16 - 1;
            let para = &mut doc.sections[0].paragraphs[1];
            para.chars = vec![HwpChar::Text(' '); 60];
            para.chars.push(tab());
            para.char_shape_runs = (0..60)
                .map(|at| {
                    (
                        at,
                        hwp_model::CharShapeId(if at % 2 == 0 { 0 } else { red }),
                    )
                })
                .collect();
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            warnings.set_display_item_limit(115);
            let pages = layout_document(&doc, &mut store, &mut warnings).pages;
            assert!(pages[0].items.len() > 58, "setup: {}", pages[0].items.len());
            assert!(!warnings.display_item_budget_exceeded(), "{percent}");
        }

        // The spaces after the tab are wider than the way to its right stop.
        let last = [0, 1].map(|fill| {
            let mut doc = spaced_lines(3, 160, 500);
            reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
            restyle(&mut doc, 0, |shape| shape.base_size = 2400);
            lone_tab(&mut doc, &[fill]);
            let stop = &mut doc.header.tab_stops[0].items[0];
            (stop.pos, stop.kind) = (2835, 1);
            doc.sections[0].paragraphs[1]
                .chars
                .extend(vec![HwpChar::Text(' '); 10]);
            drawn_baselines(&mut doc).pop().expect("the last line").1
        });
        assert_eq!(last[0], last[1]);
    }

    /// Text with a tab is not wrapped a second time for the leaders, which the display budget pays.
    #[test]
    fn a_leader_beside_letters_is_not_measured_again() {
        let mut doc = spaced_lines(2, 160, 500);
        lone_tab(&mut doc, &[1]);
        doc.sections[0].paragraphs[1].chars.push(HwpChar::Text('A'));
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let leads = |doc: &Document, store: &mut FontStore| {
            tab_leads(
                doc,
                store,
                &PageList {
                    width_pt: 500.0,
                    height_pt: 500.0,
                    items: Vec::new(),
                },
                &doc.sections[0].paragraphs[1],
                (0.0, 400.0),
                None,
                &[],
                &PageNumberState::new(1),
                &mut crate::RenderIssueAccumulator::new(),
            )
        };
        assert!(leads(&doc, &mut store).is_empty());
        doc.sections[0].paragraphs[1].chars.pop();
        assert_eq!(leads(&doc, &mut store), [true]);
    }

    /// A tab leader and underlined spaces are drawn at the baseline, so they go below the letters
    /// of a tight heading as text does.
    #[test]
    fn a_rule_without_letters_stays_below_a_tight_heading() {
        type Change = fn(&mut Document);
        let changes: [Change; 5] = [
            |doc| lone_tab(doc, &[1]),
            |doc| {
                lone_tab(doc, &[1]);
                page_field(doc, true);
            },
            // The same with the control that hides the number in the paragraph of the field.
            |doc| {
                lone_tab(doc, &[1]);
                page_field(doc, true);
                let paras = &mut doc.sections[0].paragraphs;
                let hide = paras[0].controls.pop().unwrap();
                paras[1].controls.push(hide);
            },
            // The margin passes the first stop, which counts from the edge of the column.
            |doc| {
                lone_tab(doc, &[0, 1]);
                reshape(doc, 1..2, |shape| shape.margin_left = 24000);
            },
            |doc| {
                restyle(doc, 1, |shape| shape.attr |= 1 << 2);
                doc.sections[0].paragraphs[1].chars = vec![HwpChar::Text(' '); 8];
            },
        ];
        for change in changes {
            let mut doc = spaced_lines(2, 100, 500);
            restyle(&mut doc, 0, |shape| shape.base_size = 7000);
            change(&mut doc);
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let (top, _) = first_stroke(&doc, &mut store);
            // The heading's baseline is at 84, and 70 + 0.35 * 60 + 12 is 103.
            assert!((102.0..105.0).contains(&top), "{top}");
        }
    }

    /// Makes paragraph 1 a lone tab, with a stop every 40 mm and one leader kind for each.
    fn lone_tab(doc: &mut Document, leaders: &[u8]) {
        let items = (1..).zip(leaders).map(|(at, &fill)| hwp_model::TabItem {
            pos: 11339 * at,
            kind: 0,
            fill,
        });
        doc.header.tab_stops = vec![hwp_model::TabDef {
            attr: 0,
            items: items.collect(),
        }];
        reshape(doc, 1..2, |shape| shape.tab_def_id = 0);
        doc.sections[0].paragraphs[1].chars = vec![HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::TAB,
            payload: vec![0; 12],
        }];
    }

    /// The saved lines take their step from the size without its relative size, and so do paragraphs
    /// without saved lines, whatever part of the letters the relative size changes (#1005).
    #[test]
    fn a_relative_size_does_not_change_the_step_between_paragraphs() {
        for relative in [50, 80, 100, 125, 150] {
            for scripts in [0..7, 1..2] {
                for percent in [100, 130, 160, 200] {
                    for raised in [0, 1 << 15] {
                        let mut doc = spaced_lines(4, percent, 500);
                        for at in 0..4 {
                            restyle(&mut doc, at, |shape| {
                                shape.rel_sizes[scripts.clone()].fill(relative);
                                shape.attr |= raised;
                            });
                        }
                        let drawn = drawn_baselines(&mut doc);
                        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                        let mut warnings = crate::RenderIssueAccumulator::new();
                        crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                        let saved = doc.sections[0].paragraphs.iter();
                        let saved: Vec<_> = saved.map(|para| para.line_segs[0].v_pos).collect();
                        for (drawn, saved) in drawn.windows(2).zip(saved.windows(2)) {
                            let steps = [
                                drawn[1].1 - drawn[0].1,
                                (saved[1] - saved[0]) as f32 / 100.0,
                            ];
                            assert!(
                                (steps[0] - steps[1]).abs() < 0.1,
                                "{relative} {scripts:?} {percent} {raised}: {steps:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Two paragraphs of other sizes, relative ones included: the baselines are as far apart as in the
    /// saved lines, unless the text band of the first ends the difference.
    #[test]
    fn relative_sizes_keep_the_distance_of_two_baselines() {
        let mut compared = 0;
        for (first, relative) in [
            (4000, 125),
            (4000, 100),
            (4000, 80),
            (1000, 125),
            (1000, 50),
        ] {
            for (second, below) in [
                (1000, 100),
                (1000, 130),
                (1250, 100),
                (2000, 50),
                (3000, 100),
            ] {
                for percent in [100, 130, 150, 160, 200] {
                    let mut doc = spaced_lines(2, 160, 500);
                    reshape(&mut doc, 0..1, |shape| shape.line_spacing = percent);
                    for (at, size, relative) in [(0, first, relative), (1, second, below)] {
                        restyle(&mut doc, at, |shape| {
                            (shape.base_size, shape.rel_sizes) = (size, [relative; 7]);
                        });
                    }
                    let drawn = drawn_baselines(&mut doc);
                    let drawn = drawn[1].1 - drawn[0].1;
                    let step = (first * percent / 100) as f32 / 100.0;
                    let size = |base: i32, relative: u8| (base * i32::from(relative)) as f32 / 1e4;
                    let (upper, lower) = (size(first, relative), size(second, below));
                    let saved = step + (second - first) as f32 / 100.0 * 0.85;
                    // Where the preview puts the baseline of text at the plain step, and below the band.
                    let [plain, band] = [step, upper * 1.6].map(|top| top + (lower - upper) * 1.2);
                    let want = if step < upper * 1.6 - 0.02 {
                        compared += usize::from(plain < saved && saved < band);
                        saved.max(plain).min(band.max(plain))
                    } else {
                        plain
                    };
                    assert!(
                        (drawn - want).abs() < 0.05,
                        "{first} {relative} {second} {below} {percent}: {drawn}, not {want}"
                    );
                }
            }
        }
        assert!(compared > 10, "setup: {compared}");
    }

    /// A tab draws only the leader of the stop it goes to, also after blanks. One of another stop
    /// moves nothing.
    #[test]
    fn only_the_leader_that_a_tab_draws_lowers_it_under_a_tight_heading() {
        // The stops are at 113 and 227 points, and a space is 5 points wide.
        // The relative size of a script without a letter in the line changes nothing.
        for (spaces, stop, latin) in [
            (0, 0, 100),
            (0, 0, 80),
            (1, 0, 100),
            (30, 1, 100),
            (50, 2, 100),
        ] {
            for leaders in [[0, 0], [0, 1], [1, 0], [1, 1]] {
                let mut doc = spaced_lines(3, 160, 500);
                reshape(&mut doc, 0..1, |shape| shape.line_spacing = 100);
                restyle(&mut doc, 0, |shape| shape.base_size = 2400);
                lone_tab(&mut doc, &leaders);
                restyle(&mut doc, 1, |shape| shape.rel_sizes[1] = latin);
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                chars.splice(0..0, vec![HwpChar::Text(' '); spaces]);
                let drawn = drawn_baselines(&mut doc);
                // The heading advances by 24 and the tab by 16. A leader keeps the distance of
                // its baseline from the heading, 0.35 of the size difference.
                let leads = leaders.get(stop).is_some_and(|&fill| fill != 0);
                let want = 24.0 + 16.0 + 12.0 + if leads { 0.35 * 14.0 } else { 0.0 };
                let last = drawn[drawn.len() - 1].1;
                assert!(
                    (last - want).abs() < 0.05,
                    "{spaces} spaces, leaders {leaders:?}: {last}, not {want}"
                );
            }
        }
    }

    /// An equation without a stored size is saved on the line it starts on and drawn on the next
    /// one when it is wider than the room left. The saved positions count the saved lines.
    #[test]
    fn a_keep_rule_counts_the_saved_lines_around_an_equation() {
        let mut wraps = 0;
        for letters in 40..130 {
            let saved = [None, Some((0, 17)), Some((1, 18))].map(|kept| {
                let mut doc = spaced_lines(3, 100, 500);
                doc.sections[0].paragraphs[1].chars = vec![HwpChar::Text('A'); letters];
                keep_anchor(
                    &mut doc,
                    hwp_model::ctrl_char::OBJECT,
                    cell_equation(true, 0, 0),
                );
                if let Some((at, bit)) = kept {
                    reshape(&mut doc, at..at + 1, |shape| shape.attr1 |= 1 << bit);
                }
                let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                let mut warnings = crate::RenderIssueAccumulator::new();
                crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                let paras = &doc.sections[0].paragraphs;
                (paras[1].line_segs.len(), paras[2].line_segs[0].v_pos)
            });
            assert_eq!(saved[0], saved[1], "{letters} letters");
            assert_eq!(saved[0], saved[2], "{letters} letters");
            wraps += usize::from(saved[0].0 > 1);
        }
        assert!((1..90).contains(&wraps), "{wraps}");
    }

    /// A table line under loose spacing ends below the text band of its paragraph, in the preview
    /// too (design doc 07, B11), and a kept group counts it that far.
    #[test]
    fn a_loose_table_line_is_drawn_as_it_is_saved() {
        // The table line takes 28 + 40, its text band 64. 20 + 68 + 16 passes a page of 102.
        for (page, kept, want) in [(500, false, (0, 100.0)), (102, true, (1, 80.0))] {
            let mut doc = spaced_lines(3, 200, page);
            restyle(&mut doc, 1, |shape| shape.base_size = 4000);
            doc.sections[0].paragraphs[1].chars.clear();
            keep_anchor(&mut doc, hwp_model::ctrl_char::OBJECT, low_inline_table());
            if kept {
                reshape(&mut doc, 1..2, |shape| shape.attr1 |= 1 << 17);
            }
            let drawn = drawn_baselines(&mut doc);
            let last = drawn[drawn.len() - 1];
            assert_eq!(last.0, want.0, "{drawn:?}");
            assert!((last.1 - want.1).abs() < 0.05, "{drawn:?}");
        }
    }

    /// A section with a keep rule takes its saved positions from the preview, which spaces its
    /// lines as the synthesized lines of a section without one.
    #[test]
    fn a_keep_rule_does_not_change_the_saved_line_spacing() {
        type Change = fn(&mut Document);
        let changes: [(&str, Change); 16] = [
            ("plain", |_| {}),
            ("space after", |doc| {
                reshape(doc, 1..2, |shape| shape.spacing_bottom = 1200);
            }),
            ("tab first on two lines", |doc| {
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                *chars = vec![tab(), HwpChar::Text('A'), HwpChar::CharCtrl(10)];
                chars.push(HwpChar::Text('B'));
            }),
            ("tab alone on the second of two lines", |doc| {
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                chars.extend([HwpChar::CharCtrl(10), tab()]);
            }),
            ("picture", |doc| {
                doc.sections[0].paragraphs[1].chars.clear();
                let picture = inline_picture(doc);
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, picture);
            }),
            ("table among the letters", |doc| {
                let mut control = low_inline_table();
                if let Control::Table(table) = &mut control {
                    table.cells[0].margins = [0, 0, 800, 800];
                }
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, control);
                doc.sections[0].paragraphs[1].chars.push(HwpChar::Text('A'));
            }),
            ("relative size", |doc| {
                restyle(doc, 1, |shape| shape.rel_sizes = [125; 7]);
            }),
            ("relative size on two lines", |doc| {
                restyle(doc, 1, |shape| shape.rel_sizes = [125; 7]);
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                chars.extend([HwpChar::CharCtrl(10), HwpChar::Text('A')]);
            }),
            ("table lower than its text size", |doc| {
                restyle(doc, 1, |shape| shape.base_size = 2000);
                let table = low_inline_table();
                doc.sections[0].paragraphs[1].chars.clear();
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, table);
            }),
            ("shaded", |doc| paint(doc, 1..2, shading())),
            ("shaded letters", |doc| {
                restyle(doc, 1, |shape| shape.shade_color = 0x00CC_CCCC);
            }),
            ("smaller text", |doc| {
                restyle(doc, 0, |shape| shape.base_size = 2000);
            }),
            ("inline equation", |doc| {
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, small_equation());
            }),
            ("inline equation on the first of two lines", |doc| {
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, small_equation());
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                chars.extend([HwpChar::CharCtrl(10), HwpChar::Text('A')]);
            }),
            ("tall equation", |doc| {
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, cell_equation(true, 0, 0));
            }),
            ("tall equation on the first of two lines", |doc| {
                keep_anchor(doc, hwp_model::ctrl_char::OBJECT, cell_equation(true, 0, 0));
                let chars = &mut doc.sections[0].paragraphs[1].chars;
                chars.extend([HwpChar::CharCtrl(10), HwpChar::Text('A')]);
            }),
        ];
        for (name, change) in changes {
            for percent in [100, 130, 200] {
                // No keep rule, a paragraph kept with the next one, and one kept on one page.
                let saved = [None, Some((0, 17)), Some((2, 18))].map(|kept| {
                    let mut doc = spaced_lines(3, percent, 500);
                    change(&mut doc);
                    if let Some((at, bit)) = kept {
                        reshape(&mut doc, at..at + 1, |shape| shape.attr1 |= 1 << bit);
                    }
                    let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                    let mut warnings = crate::RenderIssueAccumulator::new();
                    crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                    let paras = &doc.sections[0].paragraphs;
                    [0, 1, 2].map(|at| paras[at].line_segs[0].v_pos)
                });
                assert_eq!(saved[0], saved[1], "{name} at {percent} percent");
                assert_eq!(saved[0], saved[2], "{name} at {percent} percent");
                let [_, second, third] = saved[0];
                let step = match name {
                    "smaller text" => continue,
                    name if name.ends_with("two lines") => percent * 20,
                    name if name.ends_with("space after") => percent * 10 + 600,
                    // A line of 10 in a padding of 16, and the block padding of 5.66.
                    "table among the letters" => 3166,
                    "table lower than its text size" => 2800 + (percent - 100) * 20,
                    _ => percent * 10,
                };
                assert_eq!([second, third - second], [percent * 10, step], "{name}");
            }
        }
    }

    /// A keep rule after a paragraph that a page break splits at or next to blank lines changes no
    /// saved position on the next page.
    #[test]
    fn a_keep_rule_counts_the_blank_lines_before_a_page_break() {
        let text = |lines: &str| -> Vec<HwpChar> {
            let chars = lines.chars().map(|c| match c {
                '/' => HwpChar::CharCtrl(10),
                '>' => tab(),
                c => HwpChar::Text(c),
            });
            chars.collect()
        };
        let mut splits = 0;
        // The stop of a tab is at the right edge, so what follows the tab is on the next line.
        for lines in [
            "A//B", "A///B", "//B", "A//B/C", "A/B//C", ">A/B", ">A//B", "A/>B/C",
        ] {
            // Where less than 10 is left below whole steps of 16, both passes break at one line.
            for page in (32..120).step_by(4).filter(|page| page % 16 < 10) {
                let saved = [false, true].map(|kept| {
                    let mut doc = spaced_lines(3, 160, page);
                    // Three lines above leave room for the paragraph after it on the next page.
                    doc.sections[0].paragraphs[0].chars = text("A/A/A");
                    lone_tab(&mut doc, &[1]);
                    let page = doc.sections[0].section_def().and_then(|def| def.page);
                    doc.header.tab_stops[0].items[0].pos = page.expect("page").body_width();
                    doc.sections[0].paragraphs[1].chars = text(lines);
                    if kept {
                        reshape(&mut doc, 2..3, |shape| shape.attr1 |= 1 << 18);
                    }
                    let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                    let mut warnings = crate::RenderIssueAccumulator::new();
                    crate::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
                    let paras = &doc.sections[0].paragraphs;
                    let split = paras[1]
                        .line_segs
                        .iter()
                        .skip(1)
                        .any(|line| line.v_pos == 0);
                    (split, paras[2].line_segs[0].v_pos)
                });
                assert_eq!(saved[0], saved[1], "{lines} on {page}");
                splits += usize::from(saved[0].0);
            }
        }
        assert!(splits > 5, "{splits}");
    }

    fn tab() -> HwpChar {
        HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::TAB,
            payload: vec![0; 12],
        }
    }

    /// An inline picture that is higher than its text line.
    fn inline_picture(doc: &mut Document) -> Control {
        doc.bin_streams.push(hwp_model::BinStream {
            name: "image".into(),
            data: vec![0; 8],
        });
        Control::Picture(hwp_model::Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: hwp_model::HwpUnit(2835),
            height: hwp_model::HwpUnit(2835),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: None,
            bin_ref: hwp_model::BinRef::ItemRef("image".into()),
            extras: Vec::new(),
        })
    }

    /// An inline equation without a stored size that is lower than its text line.
    fn small_equation() -> Control {
        let mut control = cell_equation(true, 0, 0);
        let Control::Generic(generic) = &mut control else {
            panic!("an equation");
        };
        generic.equation.as_mut().expect("equation").script = "x".into();
        control
    }

    /// The preview follows a wide line spacing also after a line with an object that fits it.
    #[test]
    fn a_small_inline_object_does_not_narrow_the_line_spacing() {
        let mut doc = spaced_lines(3, 200, 500);
        keep_anchor(&mut doc, hwp_model::ctrl_char::OBJECT, small_equation());
        let at = drawn_baselines(&mut doc);
        assert!((at[2].1 - at[1].1 - 20.0).abs() < 0.1, "{at:?}");
    }

    /// A paragraph that holds only a small object, in the line or behind the text, advances by the
    /// line spacing of its own text size, as its saved line does.
    #[test]
    fn a_paragraph_without_text_advances_by_its_own_size() {
        for (size, percent, behind) in [
            (800, 200, false),
            (800, 160, false),
            (1200, 200, false),
            (1200, 160, true),
        ] {
            let mut doc = spaced_lines(3, percent, 500);
            doc.sections[0].paragraphs[1].chars.clear();
            let object = if behind {
                layered_picture(&mut doc, hwp_model::TextWrap::BehindText)
            } else {
                cell_equation(true, 300, 300)
            };
            keep_anchor(&mut doc, hwp_model::ctrl_char::OBJECT, object);
            restyle(&mut doc, 1, |shape| shape.base_size = size);
            let at = drawn_baselines(&mut doc);
            let advance = (1000 + size) as f32 / 100.0 * percent as f32 / 100.0;
            assert!(
                (at[1].1 - at[0].1 - advance).abs() < 0.1,
                "{size} {percent} {behind}: {at:?}"
            );
        }
    }

    /// The measured one-to-two-column switch (design row B22): one word, then a paragraph of 61
    /// one-letter lines that starts the two-column body on a new page.
    fn measured_switch() -> Document {
        let mut doc = hwp_convert::from_markdown("A\n\nA");
        let paras = &mut doc.sections[0].paragraphs;
        assert_eq!(paras.len(), 2);
        for (para, count) in paras.iter_mut().zip([1, 2]) {
            para.line_segs.clear();
            para.controls.push(column_control(keep_columns(count)));
        }
        paras[1].header.break_type |= 0x04;
        paras[1].chars = (0..60)
            .flat_map(|_| [HwpChar::Text('A'), HwpChar::CharCtrl(10)])
            .chain([HwpChar::Text('A')])
            .collect();
        assert!(measured_two_column_switch(&doc.sections[0]).is_some());
        doc
    }

    /// The page, box and source range of every drawn part of the second paragraph.
    fn switched_rows(
        map: &crate::segment_map::SegmentMap,
    ) -> Vec<(
        usize,
        crate::segment_map::BoxPt,
        crate::segment_map::CharRange,
    )> {
        map.rows
            .iter()
            .filter(|row| row.kind == crate::segment_map::kind::PARA && row.id.ends_with(".0.1"))
            .map(|row| {
                let chars = row.chars.expect("a drawn part");
                (row.page, row.bbox.expect("a drawn part"), chars)
            })
            .collect()
    }

    /// The planner of a measured one-to-two-column switch moves a long paragraph's own lines into
    /// the right column of the same page, so the paragraph has one row per column there too
    /// (#1010).
    #[test]
    fn a_paragraph_split_by_the_measured_switch_has_one_row_per_column() {
        let mut doc = measured_switch();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);

        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        let rows = switched_rows(&map);
        let [left, right, ..] = rows.as_slice() else {
            panic!("one row per column: {rows:?}");
        };
        assert_eq!(left.0, right.0, "one page: {rows:?}");
        assert!(left.1.x1 < right.1.x0, "side by side: {rows:?}");
        assert!(left.2.end <= right.2.start, "no shared text: {rows:?}");
    }

    /// Saved lines of the second paragraph of [`measured_switch`] behind one control of eight
    /// characters: 31 in the left column and 30 in the right one.
    fn lines_in_two_columns() -> Vec<hwp_model::LineSeg> {
        (0..61)
            .map(|line: u32| hwp_model::LineSeg {
                text_start: if line == 0 { 0 } else { 8 + 2 * line },
                ..keep_saved_line((line % 31) as i32 * 1600, 20000, 0)
            })
            .collect()
    }

    /// Anchors a floating picture at the start of the second paragraph of [`measured_switch`].
    fn anchor_picture_in_the_left_column(doc: &mut Document, caption: Option<&str>, saved: bool) {
        let mut control = floating_picture(doc);
        if let Control::Picture(picture) = &mut control {
            picture.caption = caption.map(|text| Caption {
                side: CaptionSide::Bottom,
                direction: hwp_model::CaptionDirection::Horizontal,
                gap: 0,
                width: None,
                last_width: 0,
                paragraphs: vec![Paragraph {
                    chars: text.chars().map(HwpChar::Text).collect(),
                    ..Default::default()
                }],
            });
        }
        anchor_at_the_start(doc, hwp_model::ctrl_char::OBJECT, control);
        if saved {
            doc.sections[0].paragraphs[1].line_segs = lines_in_two_columns();
        }
    }

    /// A picture is drawn after the paragraph's text, at the anchor in the left column. It is
    /// part of the left row although the paragraph ends in the right column, with and without
    /// saved lines. The letters of its caption are no characters of the paragraph.
    #[test]
    fn a_picture_of_a_split_paragraph_belongs_to_the_column_of_its_anchor() {
        for saved in [false, true] {
            let mut doc = measured_switch();
            anchor_picture_in_the_left_column(&mut doc, Some(&"A".repeat(80)), saved);
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (list, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            let rows = switched_rows(&map);
            let [left, right, ..] = rows.as_slice() else {
                panic!("one row per column, saved={saved}: {rows:?}");
            };
            let pictures: Vec<_> = list.pages[left.0]
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Image { x, w, .. } => Some((*x, x + w)),
                    _ => None,
                })
                .collect();
            let [(x0, x1)] = pictures[..] else {
                panic!("one picture, saved={saved}: {pictures:?}");
            };
            assert!(
                right.1.x1 - right.1.x0 < 20.0 && left.1.x1 < right.1.x0,
                "the right row holds its letters only, saved={saved}: {rows:?}"
            );
            assert!(
                left.1.x0 <= x0 + 0.1 && left.1.x1 >= x1 - 0.1,
                "the left row holds the picture, saved={saved}: {x0}..{x1} {rows:?}"
            );
            assert!(x1 < right.1.x0, "drawn in the left column, saved={saved}");
            // The picture's anchor takes the first eight characters.
            assert_eq!(left.2.start, 8, "saved={saved}: {rows:?}");
            assert!(left.2.end <= right.2.start, "saved={saved}: {rows:?}");
            assert_eq!(right.2.end, 129, "saved={saved}: {rows:?}");
        }
    }

    /// The first line of a paragraph can move to the right column while its floating picture stays
    /// at the anchor in the left one: 8 pt are left there for a line of 16 pt. Each column has its
    /// own row, and the picture's row names no characters. A picture in the line goes with the line,
    /// so there is one row (#1010).
    #[test]
    fn a_picture_left_behind_by_the_first_line_has_its_own_row() {
        for in_line in [false, true] {
            let mut doc = measured_switch();
            let mut control = floating_picture(&mut doc);
            if let Control::Picture(picture) = &mut control {
                picture.height = HwpUnit(400);
                picture.treat_as_char = in_line;
                let placement = picture.placement.as_mut().unwrap();
                placement.height = 400;
                placement.treat_as_char = in_line;
            }
            let section = &mut doc.sections[0];
            section.paragraphs[1].chars.truncate(2 * 10 - 1);
            section.paragraphs.push(Paragraph {
                chars: vec![
                    HwpChar::ExtCtrl {
                        code: hwp_model::ctrl_char::OBJECT,
                        ctrl_id: control.ctrl_id(),
                        payload: vec![0; 12],
                        ctrl_index: Some(0),
                    },
                    HwpChar::Text('A'),
                ],
                controls: vec![control],
                ..section.paragraphs[1].clone()
            });
            section.paragraphs[2].header.break_type = 0;
            section.paragraphs[2]
                .controls
                .retain(|control| matches!(control, Control::Picture(_)));
            let page = section.paragraphs[0]
                .controls
                .iter_mut()
                .find_map(|control| match control {
                    Control::SectionDef(def) => def.page.as_mut(),
                    _ => None,
                })
                .unwrap();
            page.height = HwpUnit(
                page.margin_top.0
                    + page.margin_bottom.0
                    + page.margin_header.0
                    + page.margin_footer.0
                    + 10 * 1600
                    + 800,
            );
            assert!(measured_two_column_switch(&doc.sections[0]).is_some());

            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (list, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            let pictures: Vec<_> = list
                .pages
                .iter()
                .enumerate()
                .flat_map(|(at, page)| page.items.iter().map(move |item| (at, item)))
                .filter_map(|(at, item)| match item {
                    Item::Image { x, w, .. } => Some((at, *x, x + w)),
                    _ => None,
                })
                .collect();
            let [(at, x0, x1)] = pictures[..] else {
                panic!("one picture: {pictures:?}");
            };
            let rows: Vec<_> = map
                .rows
                .iter()
                .filter(|row| {
                    row.kind == crate::segment_map::kind::PARA && row.id.ends_with(".0.2")
                })
                .map(|row| (row.page, row.bbox.expect("a drawn part"), row.chars))
                .collect();
            if in_line {
                let [row] = &rows[..] else {
                    panic!("one row for the line and its picture: {rows:?}");
                };
                assert!(
                    row.1.x0 <= x0 + 0.1 && x1 <= row.1.x1 + 0.1,
                    "{x0}..{x1} {rows:?}"
                );
                assert!(row.2.is_some(), "the letter: {rows:?}");
                continue;
            }
            let [left, right] = &rows[..] else {
                panic!("one row per column: {rows:?}");
            };
            assert_eq!((left.0, right.0), (at, at), "one page: {rows:?}");
            assert!(
                (left.1.x0 - x0).abs() < 0.1 && (left.1.x1 - x1).abs() < 0.1,
                "the left row holds the picture only: {x0}..{x1} {rows:?}"
            );
            assert_eq!(left.2, None, "no characters: {rows:?}");
            assert!(left.1.x1 < right.1.x0, "side by side: {rows:?}");
            assert!(right.1.x1 - right.1.x0 < 20.0, "the letter only: {rows:?}");
            let chars = right.2.expect("the letter");
            assert_eq!((chars.start, chars.end), (8, 9));
        }
    }

    /// The paragraphs of [`measured_switch`] in two columns from the start of the section.
    fn two_columns_from_the_start() -> Document {
        let mut doc = measured_switch();
        let paras = &mut doc.sections[0].paragraphs;
        paras[0].controls.pop();
        paras[0].controls.push(column_control(keep_columns(2)));
        paras[1].controls.clear();
        paras[1].header.break_type = 0;
        doc
    }

    /// Puts `control` at the start of the second paragraph of [`measured_switch`].
    fn anchor_at_the_start(doc: &mut Document, code: u16, control: Control) {
        let para = &mut doc.sections[0].paragraphs[1];
        para.chars.insert(
            0,
            HwpChar::ExtCtrl {
                code,
                ctrl_id: control.ctrl_id(),
                payload: vec![0; 12],
                ctrl_index: Some(para.controls.len() as u32),
            },
        );
        para.controls.push(control);
    }

    /// The letters of an object are no characters of the paragraph it is anchored in, also where
    /// the text ends in the column of the anchor: a caption on a page the paragraph went on to,
    /// and the title of a chart in the line. The lines run over the full width, or in the two
    /// columns by the measured switch (which takes no chart) or by the saved lines (#1010).
    #[test]
    fn the_letters_of_an_object_are_no_text_of_a_paragraph_in_columns() {
        let chart = |title: &str| {
            let Control::Generic(mut control) = column_control(keep_columns(1)) else {
                unreachable!()
            };
            control.ctrl_id = *b"chrt";
            control.column_def = None;
            control.chart = Some(Box::new(hwp_model::Chart {
                description: None,
                placement: hwp_model::GsoPlacement {
                    treat_as_char: true,
                    width: 15000,
                    height: 9000,
                    ..Default::default()
                },
                part_id: None,
                data: Some(std::sync::Arc::new(
                    serde_json::from_value(serde_json::json!({
                        "kind": "column",
                        "title": title,
                        "categories": ["A", "A"],
                        "series": [{ "name": "A", "values": [2.0, 6.0] }],
                    }))
                    .unwrap(),
                )),
                reversed_categories: false,
            }));
            Control::Generic(control)
        };
        // Lines per paragraph: the text ends in the left column, in the right one, and on the
        // next page in either of them.
        for (lines, layout) in [
            (5usize, "full width"),
            (60, "full width"),
            (110, "full width"),
            (160, "full width"),
            (60, "switch"),
            (60, "saved"),
        ] {
            for object in ["caption", "chart"] {
                if (object, layout) == ("chart", "switch") {
                    continue;
                }
                let ranges = |letters: usize| {
                    let mut doc = if layout == "switch" {
                        measured_switch()
                    } else {
                        two_columns_from_the_start()
                    };
                    doc.sections[0].paragraphs[1].chars = (0..lines)
                        .flat_map(|_| [HwpChar::Text('A'), HwpChar::CharCtrl(10)])
                        .chain([HwpChar::Text('A')])
                        .collect();
                    let text = "A".repeat(letters);
                    if object == "caption" {
                        anchor_picture_in_the_left_column(&mut doc, Some(&text), false);
                    } else {
                        anchor_at_the_start(&mut doc, hwp_model::ctrl_char::OBJECT, chart(&text));
                    }
                    if layout == "saved" {
                        doc.sections[0].paragraphs[1].line_segs = lines_in_two_columns();
                    }
                    let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
                    let mut warnings = RenderIssueAccumulator::new();
                    let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
                    map.rows
                        .iter()
                        .filter(|row| {
                            row.kind == crate::segment_map::kind::PARA && row.id.ends_with(".0.1")
                        })
                        .filter_map(|row| {
                            let bbox = row.bbox.expect("a drawn part");
                            row.chars.map(|c| (row.page, c.start, c.end, bbox))
                        })
                        .collect::<Vec<_>>()
                };
                // The picture is 60 pt wide, so the long caption takes several lines.
                let rows = ranges(80);
                let case = format!("{object}, {lines} lines, {layout}: {rows:?}");
                let offsets = |rows: &[(usize, u32, u32, _)]| {
                    rows.iter().map(|r| (r.0, r.1, r.2)).collect::<Vec<_>>()
                };
                assert_eq!(offsets(&rows), offsets(&ranges(0)), "{case}");
                if layout != "full width" {
                    let [left, right] = &rows[..] else {
                        panic!("one row per column: {case}");
                    };
                    assert_eq!(left.0, right.0, "one page: {case}");
                    assert!(left.3.x1 < right.3.x0, "side by side: {case}");
                }
                assert_eq!(rows[0].1, 8, "{case}");
                assert_eq!(rows.last().unwrap().2 as usize, 8 + 2 * lines + 1, "{case}");
                for pair in rows.windows(2) {
                    // The line break between two parts is not painted.
                    assert_eq!(pair[1].1, pair[0].2 + 1, "{case}");
                }
            }
        }
    }

    /// Laid out in one column, a line saved as the start of a column stays below the line before
    /// it. The paragraph is one row, and so is its picture (#1010).
    #[test]
    fn a_saved_column_start_in_one_column_opens_no_part_for_a_picture() {
        let mut doc = measured_switch();
        let picture = floating_picture(&mut doc);
        doc.sections[0].paragraphs[1].controls.clear();
        doc.sections[0].paragraphs[1].header.break_type = 0;
        anchor_at_the_start(&mut doc, hwp_model::ctrl_char::OBJECT, picture);
        let para = &mut doc.sections[0].paragraphs[1];
        para.chars.truncate(4);
        para.line_segs = vec![
            keep_saved_line(0, 40000, 0),
            hwp_model::LineSeg {
                text_start: 10,
                ..keep_saved_line(1600, 40000, 0x2)
            },
        ];
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        let rows: Vec<_> = map
            .rows
            .iter()
            .filter(|row| row.kind == crate::segment_map::kind::PARA && row.id.ends_with(".0.1"))
            .collect();
        assert_eq!(rows.len(), 1, "{rows:?}");
    }

    /// A floating table of a paragraph with saved lines in two columns lies in the row of the
    /// column it is anchored in, and its cell text in no row of the paragraph (#1010).
    #[test]
    fn a_floating_table_of_a_split_paragraph_belongs_to_the_column_of_its_anchor() {
        let mut doc = two_columns_from_the_start();
        let mut table = doc_table();
        table.placement = Some(hwp_model::GsoPlacement {
            vert_rel_to: 2,
            horz_rel_to: 3,
            width: 12000,
            height: 4000,
            text_wrap: hwp_model::TextWrap::InFrontOfText,
            ..Default::default()
        });
        anchor_at_the_start(
            &mut doc,
            hwp_model::ctrl_char::OBJECT,
            Control::Table(table),
        );
        doc.sections[0].paragraphs[1].line_segs = lines_in_two_columns();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        let grid = map
            .rows
            .iter()
            .find(|row| row.kind == crate::segment_map::kind::TABLE)
            .and_then(|row| row.bbox)
            .expect("the table is drawn");
        let rows = switched_rows(&map);
        let [left, right] = rows.as_slice() else {
            panic!("one row per column: {rows:?}");
        };
        assert!(
            left.1.x0 <= grid.x0 + 0.1 && left.1.x1 >= grid.x1 - 0.1,
            "the left row holds {grid:?}: {rows:?}"
        );
        assert!(right.1.x1 - right.1.x0 < 20.0, "{rows:?}");
        assert_eq!((left.2.start, right.2.end), (8, 129), "{rows:?}");
        assert!(left.2.end <= right.2.start, "{rows:?}");
    }

    /// A 120 pt wide table of one cell that holds text.
    fn doc_table() -> hwp_model::Table {
        let mut made = hwp_convert::from_markdown("| AAAA |\n|---|\n| AAAA |");
        let table = made
            .sections
            .iter_mut()
            .flat_map(|section| &mut section.paragraphs)
            .flat_map(|para| &mut para.controls)
            .find_map(|control| match control {
                Control::Table(table) => Some(table.clone()),
                _ => None,
            });
        let mut table = table.expect("Markdown makes a table");
        for cell in &mut table.cells {
            cell.width = HwpUnit(12000);
        }
        table
    }

    /// The border of the paragraph's last part is drawn after its objects. It belongs to the row
    /// of the column it surrounds, not to the row the picture went back to (#1010).
    #[test]
    fn the_border_of_a_split_paragraph_stays_out_of_the_row_of_its_picture() {
        for saved in [false, true] {
            let mut doc = measured_switch();
            anchor_picture_in_the_left_column(&mut doc, None, saved);
            doc.header.border_fills.push(BorderFill {
                sides: [hwp_model::BorderLine {
                    line_type: 1,
                    width: 0,
                    color: 0,
                }; 4],
                ..BorderFill::default()
            });
            let own = doc.sections[0].paragraphs[1].para_shape.0 as usize;
            let mut shape = doc.header.para_shapes[own].clone();
            shape.border_fill_id = doc.header.border_fills.len() as u16;
            doc.header.para_shapes.push(shape);
            doc.sections[0].paragraphs[1].para_shape =
                hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            let rows = switched_rows(&map);
            let [left, right] = rows.as_slice() else {
                panic!("one row per column, saved={saved}: {rows:?}");
            };
            assert!(
                left.1.x1 < right.1.x0,
                "side by side, saved={saved}: {rows:?}"
            );
            // The letters alone are 5.4 pt wide.
            assert!(
                right.1.x1 - right.1.x0 > 100.0,
                "the right row holds its border, saved={saved}: {rows:?}"
            );
        }
    }

    /// The marker of a list item is no text of the paragraph: behind a tab the text starts at 8,
    /// where a marker counted as text would start the left row at 0 (#1010).
    #[test]
    fn the_marker_of_a_split_list_item_names_no_characters() {
        for saved in [false, true] {
            let mut doc = measured_switch();
            let own = doc.sections[0].paragraphs[1].para_shape.0 as usize;
            let mut shape = doc.header.para_shapes[own].clone();
            shape.attr1 |= 2 << 23;
            doc.header.para_shapes.push(shape);
            let para = &mut doc.sections[0].paragraphs[1];
            para.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
            para.chars.insert(0, HwpChar::tab(1000, 0, 1));
            if saved {
                para.line_segs = lines_in_two_columns();
            }
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            let rows = switched_rows(&map);
            let ranges: Vec<_> = rows.iter().map(|row| (row.2.start, row.2.end)).collect();
            let [left, right] = ranges[..] else {
                panic!("one row per column, saved={saved}: {rows:?}");
            };
            assert_eq!(left.0, 8, "saved={saved}: {rows:?}");
            // The line break between the parts is not painted.
            assert_eq!(right.0, left.1 + 1, "saved={saved}: {rows:?}");
            assert_eq!(right.1, 129, "saved={saved}: {rows:?}");
        }
    }

    /// A paragraph that starts in the last column of a page and ends in the first one of the next
    /// has one row on each page: its anchor in a column of the page before is no place on the new
    /// page (#1010).
    #[test]
    fn an_anchor_on_the_page_before_opens_no_row_on_the_next_page() {
        let mut doc = measured_switch();
        anchor_picture_in_the_left_column(&mut doc, None, true);
        let paras = &mut doc.sections[0].paragraphs;
        // Two columns from the start. The first paragraph fills the left column.
        paras[0].controls.pop();
        paras[0].controls.push(column_control(keep_columns(2)));
        paras[0].chars = (0..30)
            .flat_map(|_| [HwpChar::Text('A'), HwpChar::CharCtrl(10)])
            .chain([HwpChar::Text('A')])
            .collect();
        paras[0].line_segs = (0..31)
            .map(|line: u32| hwp_model::LineSeg {
                text_start: 2 * line,
                ..keep_saved_line(line as i32 * 1600, 20000, 0)
            })
            .collect();
        paras[1].header.break_type = 0;
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        let rows: Vec<_> = map
            .rows
            .iter()
            .filter(|row| row.kind == crate::segment_map::kind::PARA && row.id.ends_with(".0.1"))
            .map(|row| (row.page, row.chars.map(|c| (c.start, c.end))))
            .collect();
        assert_eq!(rows, [(0, Some((8, 69))), (1, Some((70, 129)))]);
    }

    /// A paragraph starts in the right column of a measured switch and its last saved line opens
    /// the next page. An empty line there draws nothing and leaves the picture at the right
    /// column's offset; a line with a letter moves it to the column that line is in (#1010).
    #[test]
    fn a_picture_follows_only_a_drawn_line_to_the_next_page() {
        for empty in [true, false] {
            let mut doc = measured_switch();
            let control = floating_picture(&mut doc);
            let paras = &mut doc.sections[0].paragraphs;
            paras[1].chars.truncate(2 * 31 - 1);
            paras[1].line_segs = (0..31)
                .map(|line: u32| hwp_model::LineSeg {
                    text_start: 2 * line,
                    ..keep_saved_line(line as i32 * 1600, 20000, 0)
                })
                .collect();
            let mut last = Paragraph {
                chars: vec![
                    HwpChar::ExtCtrl {
                        code: hwp_model::ctrl_char::OBJECT,
                        ctrl_id: control.ctrl_id(),
                        payload: vec![0; 12],
                        ctrl_index: Some(0),
                    },
                    HwpChar::Text('A'),
                    HwpChar::CharCtrl(10),
                ],
                controls: vec![control],
                ..paras[1].clone()
            };
            if !empty {
                last.chars.push(HwpChar::Text('A'));
            }
            last.header.break_type = 0;
            last.line_segs = [0, 10]
                .map(|text_start| hwp_model::LineSeg {
                    text_start,
                    ..keep_saved_line(0, 20000, 0)
                })
                .to_vec();
            assert_eq!(last.wchar_len() == 10, empty);
            paras.push(last);
            assert!(measured_two_column_switch(&doc.sections[0]).is_some());

            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (list, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            // The left edges of the two columns, from the letters of the second paragraph's page
            // and the third paragraph's first line.
            let rows: Vec<_> = map
                .rows
                .iter()
                .filter(|row| row.kind == crate::segment_map::kind::PARA)
                .filter_map(|row| Some((row.id.as_str(), row.page, row.bbox?.x0, row.chars?)))
                .collect();
            let edge = |id: &str, start: u32| {
                rows.iter()
                    .find(|row| row.0.ends_with(id) && row.3.start == start)
                    .unwrap_or_else(|| panic!("{id} from {start}, empty={empty}: {rows:?}"))
            };
            let (left, right) = (edge(".0.1", 0), edge(".0.2", 8));
            assert_eq!(left.1, right.1, "one page, empty={empty}: {rows:?}");
            assert!(left.2 < right.2, "two columns, empty={empty}: {rows:?}");
            let pictures: Vec<_> = list
                .pages
                .iter()
                .enumerate()
                .flat_map(|(at, page)| page.items.iter().map(move |item| (at, item)))
                .filter_map(|(at, item)| match item {
                    Item::Image { x, .. } => Some((at, *x)),
                    _ => None,
                })
                .collect();
            let [(at, x)] = pictures[..] else {
                panic!("one picture, empty={empty}: {pictures:?}");
            };
            assert_eq!(at, right.1 + 1, "on the next page, empty={empty}");
            let (near, far) = if empty {
                (right.2, left.2)
            } else {
                (left.2, right.2)
            };
            assert!(
                (x - near).abs() < (x - far).abs(),
                "empty={empty}: picture at {x}, columns at {} and {}",
                left.2,
                right.2
            );
        }
    }

    /// With no gap the parts of a paragraph meet at the column boundary, on lines laid out
    /// without saved positions too. They stay one row per column (#1010).
    #[test]
    fn parts_that_meet_at_a_zero_gap_stay_one_row_per_column() {
        const LETTERS: usize = 39;
        let mut doc = hwp_convert::from_markdown("A\n\nA");
        let page = doc.sections[0].section_def().unwrap().page.unwrap();
        let mut columns = keep_columns(2);
        columns.gap = 0;
        let paras = &mut doc.sections[0].paragraphs;
        paras[0].controls.push(column_control(columns));
        paras[1].chars = vec![HwpChar::Text('A'); LETTERS * 60];
        for para in paras.iter_mut() {
            para.line_segs.clear();
        }
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        // A letter is 0.54 em wide, so this size fills a line of the column to its edge.
        let size = page.body_width() as f32 / 2.0 / (LETTERS as f32 * 0.54);
        for shape in &mut doc.header.char_shapes {
            shape.base_size = size as i32;
        }
        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        let rows = switched_rows(&map);
        let [left, right] = rows.as_slice() else {
            panic!("one row per column: {rows:?}");
        };
        assert_eq!(left.0, right.0, "both on one page: {rows:?}");
        assert!((right.1.x0 - left.1.x1).abs() <= 0.5, "they meet: {rows:?}");
        assert_eq!((left.2.start, left.2.end), (0, right.2.start), "{rows:?}");
        assert_eq!(right.2.end as usize, LETTERS * 60, "{rows:?}");
    }

    /// Every row of a paragraph in two columns names exactly the characters drawn in its column,
    /// with and without saved lines, for every line of up to three pieces out of a letter, a
    /// letter of another style, a tab and a field, and with a generated list marker (#1010).
    #[test]
    fn the_rows_of_two_columns_name_the_characters_drawn_in_each() {
        const LINES: usize = 61;
        let field = |begin: bool| {
            if begin {
                HwpChar::ExtCtrl {
                    code: hwp_model::ctrl_char::FIELD_START,
                    ctrl_id: *b"%hlk",
                    payload: vec![0; 12],
                    ctrl_index: None,
                }
            } else {
                HwpChar::InlineCtrl {
                    code: hwp_model::ctrl_char::FIELD_END,
                    payload: vec![0; 12],
                }
            }
        };
        let mut lines: Vec<Vec<usize>> = Vec::new();
        for a in 0..4 {
            lines.push(vec![a]);
            for b in 0..4 {
                lines.push(vec![a, b]);
                lines.extend((0..4).map(|c| vec![a, b, c]));
            }
        }
        // Where a line starts next to a field, and which characters a run that crosses a field
        // names, is #1009: a field stands between a letter and a letter of another style here.
        lines.retain(|line| line[0] < 2 && (!line.contains(&3) || line[1..] == [3, 1]));
        for (line, marker, saved, flowing) in lines.iter().flat_map(|line| {
            (0..8).map(move |bits| (line, bits & 1 != 0, bits & 2 != 0, bits & 4 != 0))
        }) {
            let case = format!("{line:?} marker={marker} saved={saved} flowing={flowing}");
            let mut doc = measured_switch();
            let styled = doc.header.char_shapes.len() as u16;
            let mut shape = doc.header.char_shapes[0].clone();
            shape.text_color = 0xFF;
            doc.header.char_shapes.push(shape);
            if marker {
                let mut shape = doc.header.para_shapes[0].clone();
                shape.attr1 |= 2 << 23;
                doc.header.para_shapes.push(shape);
            }
            let list = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
            let paras = &mut doc.sections[0].paragraphs;
            if flowing {
                // Two columns from the start of the section: no switch to measure.
                paras[0].controls.pop();
                paras[0].controls.push(column_control(keep_columns(2)));
                paras[1].controls.clear();
                paras[1].header.break_type = 0;
            }
            let para = &mut paras[1];
            if marker {
                para.para_shape = list;
            }
            para.chars.clear();
            let base = para.char_shape_runs.first().map_or(0, |run| run.1.0);
            para.char_shape_runs = vec![(0, hwp_model::CharShapeId(base))];
            let mut starts = Vec::new();
            for index in 0..LINES {
                if index > 0 {
                    para.chars.push(HwpChar::CharCtrl(10));
                }
                starts.push(para.wchar_len());
                for piece in line {
                    match piece {
                        0 => para.chars.push(HwpChar::Text('A')),
                        1 => {
                            let at = para.wchar_len();
                            para.char_shape_runs
                                .push((at, hwp_model::CharShapeId(styled)));
                            para.chars.push(HwpChar::Text('A'));
                            para.char_shape_runs
                                .push((at + 1, hwp_model::CharShapeId(base)));
                        }
                        2 => para.chars.push(HwpChar::tab(1000, 0, 1)),
                        _ => {
                            para.chars.push(field(true));
                            para.chars.push(HwpChar::Text('A'));
                            para.chars.push(field(false));
                        }
                    }
                }
            }
            if saved {
                para.line_segs = starts
                    .iter()
                    .enumerate()
                    .map(|(index, &start)| hwp_model::LineSeg {
                        text_start: start,
                        ..keep_saved_line((index % 31) as i32 * 1600, 20000, 0)
                    })
                    .collect();
            }
            // The UTF-16 text of the paragraph, with nothing where a control stands.
            let source: Vec<Option<char>> = para
                .chars
                .iter()
                .flat_map(|ch| match ch {
                    HwpChar::Text(c) => vec![Some(*c)],
                    other => vec![None; other.wchar_width() as usize],
                })
                .collect();
            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (list, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
            let rows = switched_rows(&map);
            let [left, right] = rows.as_slice() else {
                panic!("one row per column, {case}: {rows:?}");
            };
            assert_eq!(left.0, right.0, "one page, {case}: {rows:?}");
            assert!(left.1.x1 < right.1.x0, "side by side, {case}: {rows:?}");
            assert!(left.2.end <= right.2.start, "disjoint, {case}: {rows:?}");
            let mut named = 0;
            for (_, area, range) in [left, right] {
                let drawn = list.pages[left.0]
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs { x, y, run }
                            if (area.x0 - 0.1..=area.x1 + 0.1).contains(x)
                                && (area.y0 - 0.1..=area.y1 + 0.1).contains(y) =>
                        {
                            Some(run.text.chars().filter(|c| *c == 'A').count())
                        }
                        _ => None,
                    })
                    .sum::<usize>();
                let text: Vec<char> = source[range.start as usize..range.end as usize]
                    .iter()
                    .flatten()
                    .copied()
                    .collect();
                assert_eq!(text.len(), drawn, "{case}: {rows:?}");
                named += drawn;
            }
            let letters = source.iter().flatten().count();
            assert_eq!(named, letters, "no letter lost, {case}: {rows:?}");
        }
    }

    #[test]
    fn keep_region_fixed_column_break_uses_the_cached_column_start() {
        let mut doc = keep_boundary(12000, 0, 1 << 18, 1);
        let left = doc.sections[0]
            .section_def()
            .unwrap()
            .page
            .unwrap()
            .margin_left
            .to_pt() as f32;
        let paras = &mut doc.sections[0].paragraphs;
        let Some(Control::Generic(columns)) = paras[0].controls.last_mut() else {
            panic!("missing column setup");
        };
        columns.column_def = Some(keep_columns(2));
        paras[0].line_segs.push(keep_saved_line(0, 5500, 0));
        paras[1].header.break_type = 0x08;
        paras[1].line_segs.push(keep_saved_line(0, 5500, 0x02));
        let (page, x) = kept_position(&mut doc);
        assert!(
            page == 0 && (x - left - 65.0).abs() < 0.1,
            "expected the second column on page 1, got page {} at x={x} pt",
            page + 1
        );
    }

    #[test]
    fn keep_region_skips_both_short_columns_when_only_a_fresh_page_fits() {
        // A saved line ends 34 pt below the body top. The 11.36 pt switch
        // gap leaves 44.64 pt in each column of the 90 pt body. Three 16 pt
        // lines fit only on a fresh page, even if the first column is empty.
        let position = |after_switch, letters| {
            let mut doc = keep_boundary(12000, 0, 1 << 18, letters);
            let left = doc.sections[0]
                .section_def()
                .unwrap()
                .page
                .unwrap()
                .margin_left
                .to_pt() as f32;
            let paras = &mut doc.sections[0].paragraphs;
            let Some(Control::Generic(columns)) = paras[0].controls.last_mut() else {
                panic!("missing column setup");
            };
            columns.column_def = Some(keep_columns(1));
            let mut switch = columns.clone();
            switch.column_def = Some(keep_columns(2));
            paras[0].line_segs.push(keep_saved_line(2400, 12000, 0));
            if after_switch {
                paras.insert(
                    1,
                    Paragraph {
                        chars: vec![HwpChar::Text('A')],
                        ..Default::default()
                    },
                );
            }
            paras[1].controls.push(Control::Generic(switch));
            let (page, x) = kept_position(&mut doc);
            (page + 1, (x - left).round() as i32)
        };
        assert_eq!(
            [position(true, 25), position(false, 25)],
            [(2, 0), (2, 0)],
            "expected the first column on page 2 both after and at the switch"
        );
        // Two lines still fit the empty right column of the first page.
        assert_eq!(position(true, 15), (1, 65));
    }

    #[test]
    fn keep_lookahead_uses_the_switched_column_width() {
        // 15 letters fit in the 120 pt body but wrap inside each 55 pt column.
        let mut doc = keep_boundary(12000, 50, 1 << 18, 15);
        let left = doc.sections[0]
            .section_def()
            .unwrap()
            .page
            .unwrap()
            .margin_left
            .to_pt() as f32;
        let paras = &mut doc.sections[0].paragraphs;
        let Control::Generic(mut columns) = paras[0].controls.pop().unwrap() else {
            panic!("missing column setup");
        };
        columns.column_def = Some(keep_columns(1));
        let mut first = Paragraph {
            controls: std::mem::take(&mut paras[0].controls),
            ..Default::default()
        };
        first.controls.push(Control::Generic(columns.clone()));
        columns.column_def = Some(keep_columns(2));
        paras[0].controls.push(Control::Generic(columns));
        paras[0].header.break_type = 4;
        paras.insert(0, first);
        let (_, x) = kept_position(&mut doc);
        assert!(
            (x - left - 65.0).abs() < 0.1,
            "kept paragraph must start in the right column: x={x}, left={left}"
        );
    }

    #[test]
    fn keep_lookahead_includes_the_numbering_marker() {
        // 54 pt of text fits a 55 pt line only without the marker.
        let mut doc = keep_boundary(5500, 50, 1 << 18, 10);
        assert_eq!(kept_position(&mut doc).0, 0);
        doc.header.para_shapes.last_mut().unwrap().attr1 |= 2 << 23;
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "the numbered paragraph must start on the next page"
        );
    }

    // A 40 pt inline grid on a 100 pt line. The isolated font makes the
    // test independent of the machine's fonts and language settings.
    fn keep_with_grid(space_after: i32, flags: u32, letters: usize, at: usize) -> Document {
        let mut doc = keep_boundary(10000, space_after, flags, letters);
        let mut table = hwp_convert::from_markdown("| A |\n|---|\n| A |\n")
            .sections
            .remove(0)
            .paragraphs
            .into_iter()
            .flat_map(|p| p.controls)
            .find_map(|c| match c {
                Control::Table(table) => Some(table),
                _ => None,
            })
            .unwrap();
        table.rows = 1;
        table.row_cell_counts = vec![1];
        table.cells.truncate(1);
        table.cells[0].width = HwpUnit(4000);
        table.cells[0].height = HwpUnit(2000);
        table.cells[0].paragraphs.clear();
        table.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            ..Default::default()
        });
        let host = &mut doc.sections[0].paragraphs[1];
        host.controls.push(Control::Table(table));
        host.chars.insert(
            at,
            HwpChar::ExtCtrl {
                code: 11,
                ctrl_id: *b"tbl ",
                payload: vec![0; 12],
                ctrl_index: Some(0),
            },
        );
        doc
    }

    #[test]
    fn keep_table_caption_wraps_at_the_available_width() {
        // The caption needs one line across the body, two across the grid.
        // With 64 pt left, only the actual single-line caption lets the
        // grid and the paragraph it binds stay on this page.
        let mut doc = keep_with_grid(10, 1 << 17, 0, 0);
        let Control::Table(table) = &mut doc.sections[0].paragraphs[1].controls[0] else {
            unreachable!()
        };
        table.caption = Some(Caption {
            side: CaptionSide::Top,
            direction: hwp_model::CaptionDirection::Horizontal,
            gap: 0,
            width: None,
            last_width: 0,
            paragraphs: vec![Paragraph {
                chars: vec![HwpChar::Text('A'); 12],
                ..Default::default()
            }],
        });
        doc.sections[0].paragraphs.push(Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        });
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let (_, map) =
            layout_document_with_segments(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
        let pages: Vec<_> = map
            .rows
            .iter()
            .filter(|r| r.kind == "table" || (r.kind == "para" && r.id.ends_with(".0.2")))
            .map(|r| r.page + 1)
            .collect();
        assert_eq!(
            pages,
            [1, 1],
            "a narrow grid must not narrow its top caption"
        );
    }

    #[test]
    fn keep_table_mixed_inline_wraps_the_text_and_grid_together() {
        // Text and grid each fit one line. Together they wrap, leaving
        // too little of the 28 pt remainder for the second line.
        let mut doc = keep_with_grid(46, 1 << 18, 12, 6);
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "the entire mixed line must move with its continuation"
        );
        let mut short = keep_with_grid(46, 1 << 18, 4, 2);
        assert_eq!(
            kept_position(&mut short).0,
            0,
            "a grid sharing one line must be counted only once"
        );
    }

    #[test]
    fn keep_table_block_fallback_reserves_the_host_text() {
        // Without trailing text the table is drawn at the paragraph top.
        // The text extends below it, so keeping only the grid is insufficient.
        let mut doc = keep_with_grid(46, 1 << 18, 25, 25);
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "the two lines of host text must move together"
        );
        let mut short = keep_with_grid(46, 1 << 18, 4, 4);
        assert_eq!(
            kept_position(&mut short).0,
            0,
            "the block and text start at the same height"
        );
    }

    #[test]
    fn keep_lookahead_includes_equation_row_growth() {
        // Leave 60 pt for a heading and two short rows. The matrix makes
        // the first row too tall to fit the group in that space.
        let mut doc = keep_boundary(20000, 14, 1 << 17, 1);
        let table_doc = hwp_convert::from_markdown("| A |\n|---|\n| A |\n");
        let mut host = table_doc.sections[0]
            .paragraphs
            .iter()
            .find(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
            .unwrap()
            .clone();
        host.controls.retain(|c| matches!(c, Control::Table(_)));
        host.chars = vec![HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        }];
        let Control::Table(table) = &mut host.controls[0] else {
            unreachable!()
        };
        for cell in &mut table.cells {
            cell.height = HwpUnit(1700);
            cell.width = HwpUnit(18000);
            cell.paragraphs = vec![Paragraph {
                chars: vec![HwpChar::Text('A')],
                ..Default::default()
            }];
        }
        doc.sections[0].paragraphs.push(host);
        assert_eq!(kept_position(&mut doc).0, 0);
        let Control::Table(table) = &mut doc.sections[0].paragraphs[2].controls[0] else {
            unreachable!()
        };
        table.cells[0].paragraphs[0] = source_paragraph(&[true], "matrix{A # A # A # A}");
        assert_eq!(
            kept_position(&mut doc).0,
            1,
            "heading must move with the grown equation row"
        );
    }

    /// #881: a numbered paragraph that holds only a picture has a saved line as tall as the
    /// picture. Its marker keeps the size of the paragraph.
    #[test]
    fn a_marker_without_text_keeps_the_paragraph_size_on_a_tall_line() {
        let mut doc = hwp_convert::from_markdown("1. A");
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let shapes = &doc.header.para_shapes;
        let at = doc.sections[0]
            .paragraphs
            .iter()
            .position(|para| shapes[para.para_shape.0 as usize].head_type() == 2)
            .expect("a numbered paragraph");
        doc.sections[0].paragraphs[at]
            .chars
            .retain(|c| !matches!(c, HwpChar::Text(_)));
        let own = crate::lineseg::paragraph_metrics(&doc, &doc.sections[0].paragraphs[at]).height;
        let mut marker = |line_height: i32| {
            doc.sections[0].paragraphs[at].line_segs = vec![hwp_model::LineSeg {
                line_height,
                text_height: line_height,
                baseline_gap: line_height * 85 / 100,
                ..keep_saved_line(0, 42520, 0)
            }];
            let mut warnings = RenderIssueAccumulator::new();
            let sizes: Vec<f32> = layout_document(&doc, &mut fonts, &mut warnings)
                .pages
                .iter()
                .flat_map(|page| &page.items)
                .filter_map(|item| match item {
                    Item::Glyphs { run, .. } => Some(run.size_pt),
                    _ => None,
                })
                .collect();
            assert_eq!(sizes.len(), 1, "only the marker is drawn");
            sizes[0]
        };
        assert_eq!(marker(own), own as f32 / 100.0);
        assert_eq!(marker(8504), own as f32 / 100.0);
    }

    #[test]
    fn a_marker_without_text_has_the_paragraph_size_in_every_path() {
        let mut doc = hwp_convert::from_markdown("1. A");
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let shapes = &doc.header.para_shapes;
        let at = doc.sections[0]
            .paragraphs
            .iter()
            .position(|para| shapes[para.para_shape.0 as usize].head_type() == 2)
            .expect("a numbered paragraph");
        doc.sections[0].paragraphs[at]
            .chars
            .retain(|c| !matches!(c, HwpChar::Text(_)));
        let sizes = |items: &[Item]| -> Vec<f32> {
            let size = |item: &Item| match item {
                Item::Glyphs { run, .. } => Some(run.size_pt),
                _ => None,
            };
            items.iter().filter_map(size).collect()
        };
        // 8.4 pt is a little less than 840 hundredths in f32.
        for own in [700, 840, 1000, 2400] {
            for shape in &mut doc.header.char_shapes {
                shape.base_size = own;
            }
            for saved in [true, false] {
                let para = &mut doc.sections[0].paragraphs[at];
                para.line_segs = if saved {
                    vec![hwp_model::LineSeg {
                        line_height: 8504,
                        text_height: 8504,
                        baseline_gap: 7228,
                        ..keep_saved_line(0, 42520, 0)
                    }]
                } else {
                    Vec::new()
                };
                let expected = [own as f32 / 100.0];
                let mut warnings = RenderIssueAccumulator::new();
                let list = layout_document(&doc, &mut fonts, &mut warnings);
                let body: Vec<f32> = list.pages.iter().flat_map(|p| sizes(&p.items)).collect();
                assert_eq!(body, expected, "body, {own}, saved line: {saved}");

                // A cell without saved lines gets measured ones; a text box is wrapped instead.
                for (kind, name) in [(BoxTextKind::Cell, "cell"), (BoxTextKind::TextBox, "box")] {
                    let mut page = PageList {
                        width_pt: 400.0,
                        height_pt: 400.0,
                        items: Vec::new(),
                    };
                    layout_box_para_iter(
                        &doc,
                        &mut fonts,
                        &mut page,
                        std::iter::once((&doc.sections[0].paragraphs[at], BoxParaSelection::All)),
                        20.0,
                        30.0,
                        300.0,
                        &mut warnings,
                        Some(&mut crate::list::ListState::default()),
                        None,
                        0,
                        None,
                        None,
                        None,
                        kind,
                        true,
                        None,
                        &[],
                        None,
                    );
                    assert_eq!(
                        sizes(&page.items),
                        expected,
                        "{name}, {own}, saved line: {saved}"
                    );
                }
            }
        }
    }

    #[test]
    fn cacheless_cell_marker_moves_with_the_first_equation_line() {
        let mut doc = hwp_convert::from_markdown("1. A");
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut para = doc.sections[0]
            .paragraphs
            .iter()
            .find(|para| doc.header.para_shapes[para.para_shape.0 as usize].head_type() == 2)
            .expect("a numbered paragraph")
            .clone();
        assert!(para.line_segs.is_empty());
        let mut source = source_paragraph(
            &[false, true],
            "matrix{LEFT ( RIGHT ) # LEFT ( RIGHT ) # LEFT ( RIGHT ) # LEFT ( RIGHT )}",
        );
        source.chars[0] = HwpChar::Text('A');
        let Control::Generic(generic) = &mut source.controls[0] else {
            unreachable!("source_paragraph uses a generic equation control");
        };
        generic.equation.as_mut().unwrap().base_unit = 3000;
        let draw = |fonts: &mut FontStore, para: &Paragraph| {
            let mut page = PageList {
                width_pt: 400.0,
                height_pt: 400.0,
                items: Vec::new(),
            };
            // Earlier page content keeps its original baseline.
            let mut warnings = RenderIssueAccumulator::new();
            render_list_marker(
                &mut page,
                fonts,
                &doc,
                "A",
                (5.0, 10.0, 10.0),
                &mut warnings,
            );
            let mut list = crate::list::ListState::default();
            layout_box_para_iter(
                &doc,
                fonts,
                &mut page,
                std::iter::once((para, BoxParaSelection::All)),
                20.0,
                30.0,
                300.0,
                &mut warnings,
                Some(&mut list),
                None,
                0,
                None,
                None,
                None,
                BoxTextKind::Cell,
                true,
                None,
                &[],
                None,
            );
            let baselines: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { y, .. } => Some(*y),
                    _ => None,
                })
                .collect();
            assert_eq!(
                baselines.len(),
                3,
                "expected prior text, list marker and body text"
            );
            assert_eq!(baselines[0], 10.0);
            (baselines[1], baselines[2])
        };
        let plain = draw(&mut fonts, &para);
        para.chars = source.chars;
        para.controls = source.controls;
        let tall = draw(&mut fonts, &para);
        let text_shift = tall.1 - plain.1;
        assert!(text_shift > 0.0, "the equation grows the first line");
        assert!(
            (tall.0 - plain.0 - text_shift).abs() < 0.001,
            "the cell marker and first line move together: {plain:?} -> {tall:?}"
        );
    }

    #[test]
    fn cached_equation_growth_ignores_an_unflagged_reset_with_room_remaining() {
        let mut doc = hwp_convert::from_markdown("i");
        let mut paragraphs = Vec::new();
        for (script, v_pos) in [
            (
                "matrix{LEFT ( RIGHT ) # LEFT ( RIGHT ) # LEFT ( RIGHT )}",
                0,
            ),
            ("LEFT ( RIGHT )", 1000),
            ("LEFT ( RIGHT )", 0),
        ] {
            let mut para = source_paragraph(&[true], script);
            para.line_segs.push(hwp_model::LineSeg {
                text_start: 0,
                v_pos,
                line_height: 100,
                text_height: 100,
                baseline_gap: 85,
                line_spacing: 0,
                col_start: 0,
                seg_width: 40000,
                flags: 0,
            });
            paragraphs.push(para);
        }
        doc.sections[0].paragraphs = paragraphs;
        // The equation typesetter's fallback box metrics work without installed fonts.
        let mut fonts = FontStore::new_isolated();
        let mut warnings = RenderIssueAccumulator::new();
        let (display, map) = layout_document_with_segments(&doc, &mut fonts, &mut warnings);
        assert_eq!(map.rows.len(), 3);
        assert!(map.rows.iter().all(|row| row.bbox.is_some()));
        assert_eq!(
            display.pages.len(),
            1,
            "the old automatic reset must not open a page when all three lines fit"
        );
    }

    #[test]
    fn a_cell_reflow_keeps_the_offset_of_a_line_only_equation() {
        let doc = hwp_convert::from_markdown("i");
        let mut store = FontStore::new();
        for (pattern, isolated) in [
            (&[false, true][..], false),
            (&[false, true, false][..], false),
            (&[false, true, false][..], true),
        ] {
            let mut para = source_paragraph(pattern, "LEFT ( RIGHT )");
            if isolated {
                para.chars.insert(2, HwpChar::CharCtrl(10));
            }
            let runs = shape_range_page(
                &mut store,
                &doc,
                &para,
                (0, para.wchar_len()),
                &std::collections::HashMap::new(),
                None,
                true,
                &mut RenderIssueAccumulator::new(),
            );
            let InlineItem::Run(lead) = &runs[0] else {
                panic!("expected shaped text");
            };
            let InlineItem::Equation(eq) = &runs[1] else {
                panic!("expected measured equation");
            };
            // Less room than the combined advance, enough for each item on its own.
            let width = lead.width_pt.max(eq.width) + lead.width_pt.min(eq.width) * 0.5;
            let lines = reflow_equation_cell_lines(&mut store, &doc, &para, width);
            assert_eq!(
                lines.get(1).map(|line| line.text_start),
                Some(1),
                "the path-only equation starts line two"
            );
            if isolated {
                assert_eq!(
                    lines.get(2).map(|line| line.text_start),
                    Some(10),
                    "a path-only equation keeps its own middle line"
                );
            }
        }
    }

    #[test]
    fn inline_equation_source_ranges_use_control_spans_across_pages() {
        let mut doc = hwp_convert::from_markdown("i");
        let base = doc.header.char_shapes[0].clone();
        let first = doc.header.char_shapes.len() as u16;
        for size in [1000, 1100, 1200] {
            let mut shape = base.clone();
            shape.base_size = size;
            doc.header.char_shapes.push(shape);
        }
        let mut fonts = FontStore::new();
        for script in ["abcdefghijklmnopqrstuv", "LEFT ( RIGHT )", ""] {
            for count in 1..=4 {
                for mask in 1..(1 << count) {
                    let pattern: Vec<_> = (0..count).map(|i| mask & (1 << i) != 0).collect();
                    for split in 0..count {
                        let mut para = source_paragraph(&pattern, script);
                        let mut offset = 0;
                        for (index, ch) in para.chars.iter().enumerate() {
                            para.char_shape_runs
                                .push((offset, hwp_model::CharShapeId(first + (index % 3) as u16)));
                            offset += ch.wchar_width();
                        }
                        let end = para.wchar_len();
                        let cut: u32 = para.chars[..split].iter().map(HwpChar::wchar_width).sum();
                        let cache_line = |text_start, flags| hwp_model::LineSeg {
                            text_start,
                            v_pos: 0,
                            line_height: 1000,
                            text_height: 1000,
                            baseline_gap: 850,
                            line_spacing: 600,
                            col_start: 0,
                            seg_width: 40000,
                            flags,
                        };
                        para.line_segs = vec![cache_line(0, 0)];
                        if split != 0 {
                            para.line_segs.push(cache_line(cut, 1));
                        }
                        doc.sections[0].paragraphs = vec![para];
                        let (_, map) = layout_document_with_segments(
                            &doc,
                            &mut fonts,
                            &mut RenderIssueAccumulator::new(),
                        );
                        let ranges: Vec<_> = map
                            .rows
                            .iter()
                            .filter_map(|row| row.chars.map(|range| (range.start, range.end)))
                            .collect();
                        let expected = if split == 0 {
                            vec![(0, end)]
                        } else {
                            vec![(0, cut), (cut, end)]
                        };
                        assert_eq!(
                            ranges, expected,
                            "script={script:?} pattern={pattern:?} split={split}"
                        );
                        if !script.is_empty() {
                            assert!(map.rows.iter().all(|row| row.bbox.is_some()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn cached_equation_row_floor_counts_only_the_adjusted_lines_and_margins() {
        const TOP: u32 = 0x00ff_0000;
        const NEXT: u32 = 0x0000_ff00;
        for (stored, has_unsized, oversized) in [
            (1700, true, false),
            (10000, true, false),
            (1700, false, true),
            (1700, true, true),
        ] {
            let mut doc = hwp_convert::from_markdown("| First |\n|---|\n| Next |\n");
            let mut colors = Vec::new();
            for color in [TOP, NEXT] {
                doc.header.border_fills.push(hwp_model::BorderFill {
                    bg_color: Some(color),
                    ..Default::default()
                });
                colors.push(hwp_model::BorderFillId(doc.header.border_fills.len() as u16));
            }
            let table = doc.sections[0]
                .paragraphs
                .iter_mut()
                .flat_map(|para| &mut para.controls)
                .find_map(|control| {
                    if let Control::Table(table) = control {
                        Some(table)
                    } else {
                        None
                    }
                })
                .expect("renderable two-row table");
            let cell = &mut table.cells[0];
            cell.height = hwp_model::HwpUnit(stored);
            cell.border_fill = colors[0];
            cell.list_attr |= hwp_model::Cell::OWN_MARGIN;
            cell.margins = [0, 0, 141, 141];
            let para = &mut cell.paragraphs[0];
            para.line_segs = vec![hwp_model::LineSeg {
                text_start: 0,
                v_pos: 0,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width: 30000,
                flags: 0x60000,
            }];
            if has_unsized {
                para.chars.push(HwpChar::ExtCtrl {
                    code: 11,
                    ctrl_id: *b"eqed",
                    payload: vec![0; 12],
                    ctrl_index: Some(para.controls.len() as u32),
                });
                para.controls.push(cell_equation(true, 0, 0));
            }
            if oversized {
                // An unrelated sized object can overflow but must not grow a cached row.
                para.controls.push(cell_equation(true, 5000, 18000));
            }
            table.cells[1].border_fill = colors[1];

            let mut fonts = FontStore::new();
            let table = doc.sections[0]
                .paragraphs
                .iter()
                .flat_map(|para| &para.controls)
                .find_map(|control| {
                    if let Control::Table(table) = control {
                        Some(table)
                    } else {
                        None
                    }
                })
                .unwrap();
            let cell = &table.cells[0];
            let (_, _, mt, mb) = cell_margins(table, cell);
            let projected = cell_equation_cache(&mut fonts, &doc, cell, 300.0);
            assert_eq!(projected.is_some(), has_unsized);
            let extent = cell_cache_total(cell, projected.as_deref()) + mt + mb;
            let expected = (stored as f32 / 100.0).max(extent);

            let mut issues = RenderIssueAccumulator::new();
            let layout = layout_document(&doc, &mut fonts, &mut issues);
            let find = |color| {
                layout
                    .pages
                    .iter()
                    .flat_map(|page| &page.items)
                    .find_map(|item| match item {
                        Item::Rect { y, h, fill, .. } if *fill == color => Some((*y, *h)),
                        _ => None,
                    })
                    .expect("drawn row background")
            };
            let first = find(TOP);
            let next = find(NEXT);
            assert!(
                (first.1 - expected).abs() < 0.01,
                "stored={stored} has_unsized={has_unsized} oversized={oversized}: row height {} must be max(stored, {extent})",
                first.1
            );
            assert!(
                (first.0 + first.1 - next.0).abs() < 0.01,
                "the next row starts at the adjusted grid boundary"
            );
            let warned = issues
                .finish()
                .issues
                .iter()
                .any(|issue| issue.code == RenderIssueCode::TableCellContentOverflow);
            assert_eq!(
                warned, oversized,
                "overflow remains for the unrelated object only"
            );
        }
    }

    #[test]
    fn suppressed_page_reset_uses_the_normal_paragraph_gap() {
        let before = hwp_model::LineSeg {
            text_start: 0,
            v_pos: 23775,
            line_height: 3225,
            text_height: 3225,
            baseline_gap: 1967,
            line_spacing: 600,
            col_start: 0,
            seg_width: 42520,
            flags: 0x60000,
        };
        let following = hwp_model::LineSeg {
            v_pos: 27900,
            ..before
        };
        let old_reset = hwp_model::LineSeg {
            v_pos: 0,
            ..following
        };
        let mut flow = CachedEquationFlow::default();
        flow.finish_line(&before, 3.0);
        let ordinary = flow.gap_before(&following, false, true, 0.0);
        assert_eq!(ordinary, 9.0);
        assert_eq!(flow.gap_before(&old_reset, true, true, 0.0), ordinary);
        assert_eq!(flow.gap_before(&old_reset, true, false, 0.0), 6.0);
    }
}

/// Item span and vertical extents of one rendered line. Cached document geometry does not
/// use these extents.
struct WrappedLine {
    start: usize,
    source_start: Option<u32>,
    baseline: f32,
    object_ascent: f32,
    object_descent: f32,
    table_x: Option<f32>,
    /// A line beside a picture whose first piece, which no line can break, is wider than its room.
    overfull: bool,
}

impl WrappedLine {
    fn new(start: usize, baseline: f32) -> Self {
        Self {
            start,
            source_start: None,
            baseline,
            object_ascent: 0.0,
            object_descent: 0.0,
            table_x: None,
            overfull: false,
        }
    }

    fn ascent(&self, text_size: f32) -> f32 {
        (text_size * 1.2).max(self.object_ascent)
    }

    fn descent(&self, text_size: f32) -> f32 {
        (text_size * 0.4).max(self.object_descent)
    }

    fn has_object(&self) -> bool {
        self.object_ascent > 0.0 || self.object_descent > 0.0
    }

    /// Bottom of the line box a synthesized cache would store for this line. The text band
    /// (`ascent` + `descent`) is 1.6 times the text size, so it also holds line spacing,
    /// which a region change does not count (B22, `region_origin`).
    fn box_bottom(&self, text_size: f32) -> f32 {
        self.baseline - self.ascent(text_size)
            + text_size.max(self.object_ascent + self.object_descent)
    }
}

/// Keep the normal text band, then add only the space inline objects need. An extra
/// descent moves following lines, while an extra ascent moves its own line and those after it.
fn reserve_inline_lines(page: &mut PageList, lines: &mut [WrappedLine], text_size: f32) -> f32 {
    let mut added = 0.0;
    let mut previous_bottom = 0.0;
    let mut previous_has_object = false;
    for index in 0..lines.len() {
        let end = lines
            .get(index + 1)
            .map_or(page.items.len(), |line| line.start);
        let line = &mut lines[index];
        let ascent = line.ascent(text_size);
        let has_object = line.has_object();
        if index == 0 {
            added = ascent - text_size * 1.2;
        } else if previous_has_object || has_object {
            added = added.max(previous_bottom + ascent - line.baseline);
        }
        if added > 0.0 {
            for item in &mut page.items[line.start..end] {
                translate_item_in_place(item, 0.0, added);
            }
            line.baseline += added;
        }
        previous_bottom = line.baseline + line.descent(text_size);
        previous_has_object = has_object;
    }
    added
        + lines
            .last()
            .map_or(0.0, |line| line.descent(text_size) - text_size * 0.4)
}

/// The picture box the lines of one paragraph are laid beside (#989): it touches one edge of the
/// column, and a line whose baseline is in `from..=to` loses `shift` at its start or `trim` at its
/// end.
#[derive(Debug, Clone, Copy)]
struct Beside {
    from: f32,
    to: f32,
    shift: f32,
    trim: f32,
    /// The picture's edge at the start and at the end of the lines, infinite on the side without
    /// the picture. The letters' outlines keep clear of it.
    left_edge: f32,
    right_edge: f32,
    /// The paragraph's largest text size.
    size: f32,
    /// A line that does not fit above this goes to the next page, clear of the picture.
    body_bottom: f32,
}

/// The room a paragraph's picture takes on page `page`, outer margins included (#989). The body
/// text of its paragraph and of the ones after it keeps clear of it.
// ponytail: no saved file shows what the outer margins do to the lines; they widen the box.
#[derive(Debug, Clone, Copy)]
struct WrapBox {
    page: usize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// The bottom of the picture itself, without its margin.
    picture_bottom: f32,
    /// No text beside the picture (TOP_AND_BOTTOM).
    pushes: bool,
}

impl WrapBox {
    /// The box of `para`'s picture under `anchor`, and the anchor that places the picture there.
    fn of(
        doc: &Document,
        para: &Paragraph,
        anchor: crate::gso::AnchorCtx,
        page: usize,
    ) -> Option<(crate::gso::AnchorCtx, Self)> {
        let float = crate::gso::text_float(para)?;
        let Control::Picture(pic) = &para.controls[float.control_index] else {
            return None;
        };
        // Nothing is drawn for a picture whose data is missing, so the lines keep their places.
        doc.resolve_bin(&pic.bin_ref)?;
        let (x, y) = crate::gso::resolve_float_origin(&float.pos, float.size, &anchor.frames);
        let [left, right, top, bottom] = float.margins;
        Some((
            crate::gso::AnchorCtx {
                text_float: Some(float.control_index),
                ..anchor
            },
            Self {
                page,
                left: x - left,
                top: y - top,
                right: x + float.size.0 + right,
                bottom: y + float.size.1 + bottom,
                picture_bottom: y + float.size.1,
                pushes: float.pushes,
            },
        ))
    }

    /// Whether the picture covers part of one of the saved `lines`, whose positions count from
    /// `origin`. Text above them that ends at `flow_bottom`, below their saved place, moves them
    /// down. The lines after a page break are on another page than the picture.
    fn covers(
        &self,
        lines: &[hwp_model::LineSeg],
        origin: (f32, f32),
        mut flow_bottom: f32,
    ) -> bool {
        // Saved positions are whole HWPUNITs, so less than two of them is rounding.
        let apart = 0.02;
        let page_end = lines
            .windows(2)
            .position(|pair| pair[1].flags & 1 != 0 || pair[1].v_pos < pair[0].v_pos)
            .map_or(lines.len(), |index| index + 1);
        let mut previous: Option<&hwp_model::LineSeg> = None;
        lines[..page_end].iter().any(|seg| {
            // Lines saved closer than their height keep that overlap.
            let overlap = previous.map_or(0, |p| {
                let gap = seg.v_pos.saturating_sub(p.v_pos);
                gap.saturating_sub(p.line_height).min(0)
            });
            let left = origin.0 + seg.col_start as f32 / 100.0;
            let top =
                (origin.1 + seg.v_pos as f32 / 100.0).max(flow_bottom + overlap as f32 / 100.0);
            flow_bottom = top + seg.line_height as f32 / 100.0;
            previous = Some(seg);
            left + apart < self.right
                && self.left + apart < left + seg.seg_width as f32 / 100.0
                && top + apart < self.bottom
                && self.top + apart < top + seg.line_height as f32 / 100.0
        })
    }

    /// What a line in `column` (left edge, width) loses at its start and at its end. `None` for a
    /// picture that leaves text on both sides, which is not laid out (#989).
    fn room(&self, (left, width): (f32, f32)) -> Option<(f32, f32)> {
        if self.left <= left + 0.5 {
            Some(((self.right - left).max(0.0), 0.0))
        } else if self.right >= left + width - 0.5 {
            Some((0.0, (left + width - self.left).max(0.0)))
        } else {
            None
        }
    }

    /// The narrowed lines beside the picture, or `None` when lines go below it: for a
    /// TOP_AND_BOTTOM picture, or when `avail` leaves less than `least`. `wrap_body` finds the lines
    /// whose letters do not fit the room, and the lines outside the nominal range that paint over
    /// the picture.
    fn beside(
        &self,
        column: (f32, f32),
        avail: f32,
        least: f32,
        size: f32,
        body_bottom: f32,
    ) -> Option<Beside> {
        let (shift, trim) = self.room(column).filter(|_| !self.pushes)?;
        (avail - shift - trim >= least).then_some(Beside {
            from: self.top - size * GLYPH_DESCENT + 0.01,
            to: self.bottom + size * 1.2 - 0.01,
            shift,
            trim,
            left_edge: if shift > 0.0 {
                self.right
            } else {
                f32::NEG_INFINITY
            },
            right_edge: if trim > 0.0 { self.left } else { f32::INFINITY },
            size,
            body_bottom,
        })
    }
}

/// Where a paragraph with saved lines has its picture (#989). The lines are Hangul's; the paragraph
/// top is not saved. It is the first line's top less the space before, unless the picture there
/// covers that line: then the picture moved the line down to its bottom edge, and the top follows
/// from that. `None` when the saved lines show no such move (`pushed`, given the height from the
/// paragraph's text top to that edge), or when it does not fit below `flow_bottom`, the end of the
/// text above.
fn saved_float(
    anchor_at: impl Fn(f32) -> Option<(crate::gso::AnchorCtx, WrapBox)>,
    line: (f32, f32),
    span: (f32, f32),
    top: f32,
    pushed: impl Fn(f32) -> bool,
    flow_bottom: f32,
) -> Option<(crate::gso::AnchorCtx, WrapBox)> {
    let (anchor, placed) = anchor_at(top)?;
    let covers = overlaps(line, (placed.top, placed.bottom))
        && (placed.pushes || overlaps(span, (placed.left, placed.right)));
    if !covers {
        return Some((anchor, placed));
    }
    if !pushed(placed.bottom - line.0) {
        return None;
    }
    let top = top - (placed.bottom - line.0);
    // One point absorbs the rounding of the saved line above.
    if top < flow_bottom - 1.0 {
        return None;
    }
    anchor_at(top)
}

/// Whether the saved first line of the last of `paras` stands below a picture of `height` at its
/// paragraph's top: the gap to the saved line above holds the picture, the spacing between the two
/// paragraphs and less than one line more. A wider gap has another cause, and a line of width 0 is
/// one Hangul left at the top of a picture as wide as the column (#989).
fn saved_push(doc: &Document, paras: &[Paragraph], height: f32) -> bool {
    let Some((para, above)) = paras.split_last() else {
        return false;
    };
    let Some(first) = para.line_segs.first().filter(|seg| seg.seg_width > 0) else {
        return false;
    };
    // The saved positions start over on each page. A line flagged as the first of its page does not
    // get here: design rows P16-P17 leave the objects of a paragraph at a boundary where they were.
    let starts_page = para.header.break_type & 0x04 != 0;
    let (end, spacing) = match above.last().filter(|_| !starts_page) {
        None => (0, 0.0),
        Some(prev) => match prev.line_segs.last() {
            None => return false,
            Some(seg) if seg.v_pos > first.v_pos => (0, 0.0),
            Some(seg) => (
                i64::from(seg.v_pos) + i64::from(seg.line_height) + i64::from(seg.line_spacing),
                para_geometry(doc, prev).spacing_bottom,
            ),
        },
    };
    let spare = (i64::from(first.v_pos) - end) as f32 / 100.0 - height;
    let line = (i64::from(first.line_height) + i64::from(first.line_spacing)) as f32 / 100.0;
    spare > -0.02 && spare < spacing + para_geometry(doc, para).spacing_top + line
}

/// Where the lines of a wrap start: `x`, less the room a picture takes beside them.
#[derive(Debug, Clone, Copy)]
struct LineStart {
    x: f32,
    beside: Option<Beside>,
}

impl From<f32> for LineStart {
    fn from(x: f32) -> Self {
        Self { x, beside: None }
    }
}

impl LineStart {
    /// The start and the right limit of the line on `baseline`.
    fn frame(self, baseline: f32, max_width: f32) -> (f32, f32) {
        let (shift, trim) = self
            .beside
            .filter(|b| {
                (b.from..=b.to).contains(&baseline)
                    && !exceeds_in_units(baseline + b.size * 0.4, b.body_bottom)
            })
            .map_or((0.0, 0.0), |b| (b.shift, b.trim));
        (self.x + shift, self.x + max_width - trim)
    }
}

/// How far the letters reach below their baseline, as a part of their size (`crate::item_bounds`).
/// The preview puts a line without saved lines on a baseline 1.2 of the size below its top, where
/// Hangul puts it at 0.85, so the letters reach past the line box Hangul tests. A line is kept clear
/// of a picture by its letters (#989).
const GLYPH_DESCENT: f32 = 0.25;

/// Whether two vertical ranges share more than a rounding error: Hangul lets a line start exactly
/// on the bottom edge of a picture.
fn overlaps(a: (f32, f32), b: (f32, f32)) -> bool {
    a.1 > b.0 + 0.01 && a.0 < b.1 - 0.01
}

/// Places a cacheless paragraph in both cacheless contexts (body and nested lists). A right or
/// center aligned paragraph aligns each visual line on its own, soft wrap or forced break alike,
/// within that line's indented box and by its visible width (#662, #668).
///
/// `tab_origin` is the x of the column's left edge when #898 measures this paragraph's tab stops
/// from it, and `None` when it does not: a centred or right-aligned paragraph, or one whose right
/// margin or first line the issue does not cover. `place_wrapped` receives the rest line's start as
/// its `x0` and the first-line indent as a separate term, so `x0` is not always the first line's
/// start; that wrap frames every line at its own start and reads the edge distance there.
#[allow(clippy::too_many_arguments)]
fn place_cacheless_paragraph(
    page: &mut PageList,
    items: Vec<InlineItem>,
    left: impl Into<LineStart>,
    tab_origin: Option<f32>,
    baseline: f32,
    available: f32,
    line_advance: f32,
    align: u8,
    wrap_hangul_words: bool,
    tabs: &[TabStop],
    first_indent: f32,
    rest_indent: f32,
    border_fills: &[BorderFill],
    mut lines: Option<&mut Vec<WrappedLine>>,
    warnings: &mut RenderIssueAccumulator,
) -> f32 {
    let left = left.into();
    let rest = LineStart {
        x: left.x + rest_indent,
        ..left
    };
    // Hancom aligns every visual line of a right or centered paragraph inside its own indented
    // line, by its visible width without trailing ordinary spaces (rule B17, #668): the right
    // edge stays at the paragraph's right margin and a center sits at the midpoint of
    // [line start with that line's indent, right margin]. Soft-wrapped paragraphs and forced
    // breaks share this one path.
    if matches!(align, 2 | 3) {
        let factor = if align == 3 { 0.5 } else { 1.0 };
        let mut baseline = baseline;
        let wrap_width = (left.x + available - rest.x).max(1.0);
        let mut indent = first_indent - rest_indent;
        let mut remaining = items.into_iter();
        loop {
            let mut forced = false;
            let mut span: Vec<_> = remaining
                .by_ref()
                .take_while(|item| {
                    forced = matches!(item, InlineItem::LineBreak(_));
                    !forced
                })
                .collect();
            if forced {
                trim_trailing_spaces(&mut span);
            }
            // Wrap in the indented line box before aligning to its right edge.
            let end = place_wrapped(
                page,
                span,
                rest,
                None,
                baseline,
                wrap_width,
                line_advance,
                wrap_hangul_words,
                tabs,
                indent,
                border_fills,
                lines.as_deref_mut(),
                warnings,
                Some(factor),
            );
            if !forced {
                return end;
            }
            baseline = end + line_advance;
            indent = 0.0;
        }
    }

    place_wrapped(
        page,
        items,
        rest,
        tab_origin,
        baseline,
        (available - rest_indent).max(1.0),
        line_advance,
        wrap_hangul_words,
        tabs,
        first_indent - rest_indent,
        border_fills,
        lines,
        warnings,
        None,
    )
}

/// How far glyphs on one line reach from the pen position of the first one: the pen after the last
/// of them (`advance`), the pen after the last one that is no space (`width`), and their outlines.
#[derive(Debug, Clone, Copy, Default)]
struct Extent {
    advance: f32,
    width: f32,
    left: f32,
    right: f32,
}

impl Extent {
    /// Takes in what starts `at` from the pen position.
    fn cover(&mut self, at: f32, next: Self) {
        self.width = self.width.max(at + next.width);
        self.left = self.left.min(at + next.left);
        self.right = self.right.max(at + next.right);
    }
}

/// What a line beside a picture needs to hold a glyph (#989).
#[derive(Debug, Clone, Copy, Default)]
struct Held {
    /// The box the glyph paints (`painted_glyphs`).
    ink: Option<[f32; 4]>,
    /// The piece the glyph starts, which no line can break: one glyph, or glyphs held by no-break
    /// spaces, across runs. Empty inside such a piece.
    piece: Extent,
    /// That piece or the Hangul word the glyph starts, with a piece that begins inside the word.
    room: Extent,
}

fn held_widths(items: &[InlineItem], words: Option<&[(Vec<String>, Vec<f32>)]>) -> Vec<Vec<Held>> {
    let mut held: Vec<Vec<Held>> = items
        .iter()
        .map(|item| match item {
            InlineItem::Run(run) => painted_glyphs(run)
                .into_iter()
                .map(|ink| Held {
                    ink,
                    ..Held::default()
                })
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    let mut flat: Vec<(usize, usize, f32)> = Vec::new();
    let mut piece = None;
    let mut holds = false;
    for (index, item) in items.iter().enumerate() {
        let InlineItem::Run(run) = item else {
            (piece, holds) = (None, false);
            continue;
        };
        let sources = crate::shape::glyph_source_sequences(run);
        for (at, (glyph, source)) in run.glyphs.iter().zip(&sources).enumerate() {
            flat.push((index, at, glyph.x_advance));
            let before = holds;
            holds = crate::shape::source_has_no_break_space(source);
            let (run_index, start) = *piece.filter(|_| before || holds).get_or_insert((index, at));
            piece = Some((run_index, start));
            let ink = held[index][at].ink;
            let own = Extent {
                advance: glyph.x_advance,
                width: if crate::shape::source_is_space(run, source) {
                    0.0
                } else {
                    glyph.x_advance
                },
                left: ink.map_or(0.0, |ink| ink[0]),
                right: ink.map_or(0.0, |ink| ink[2]),
            };
            let whole = &mut held[run_index][start].piece;
            whole.cover(whole.advance, own);
            whole.advance += own.advance;
        }
    }
    for (first, &(index, at, _)) in flat.iter().enumerate() {
        let word = words.map_or(0.0, |words| words[index].1[at]);
        let mut room = Extent {
            width: word,
            ..Extent::default()
        };
        let mut before = 0.0;
        for &(index, at, advance) in &flat[first..] {
            room.cover(before, held[index][at].piece);
            before += advance;
            // Less than a hundredth of a point left of the word is rounding.
            if before + 0.01 >= word {
                break;
            }
        }
        held[index][at].room = room;
    }
    held
}

/// Places inline items with greedy glyph wrapping at `max_width`. With
/// `wrap_hangul_words`, a body paragraph can move a plain Hangul word first
/// (#643); an overlong word on an empty line still falls back to glyph breaks.
///
/// An infinite width disables wrapping. The return value is the final baseline.
///
/// `lines`, when given, receives one entry per line placed, the first
/// one for the line that starts at `first_baseline_y`. Its index is into `page.items` and is
/// where that line's items begin, so a caller that has to move whole lines elsewhere - the
/// fallback band's mid-paragraph page break (#282) - can slice them without re-deriving the
/// wrap. Every other caller passes `None` rather than a throwaway `Vec`: this runs once per
/// cell paragraph.
///
/// `tab_origin` is the x of the column's left edge (a cell content's left edge in a cell) when
/// #898 measures this paragraph's tab stops from it; `None` leaves a left stop on the line start,
/// the origin before that issue. Every line is framed at its own start either way, so a right,
/// centre or decimal stop and the default grid read the same on a measured first line as on an
/// unmeasured one; only a left stop moves with the edge. Even when `tab_origin` is given, the
/// measurement applies to the first line only.
#[allow(clippy::too_many_arguments)]
fn place_wrapped(
    page: &mut PageList,
    mut items: Vec<InlineItem>,
    start: impl Into<LineStart>,
    tab_origin: Option<f32>,
    first_baseline_y: f32,
    max_width: f32,
    line_advance: f32,
    wrap_hangul_words: bool,
    tabs: &[TabStop],
    first_indent: f32,
    border_fills: &[BorderFill],
    mut lines: Option<&mut Vec<WrappedLine>>,
    warnings: &mut RenderIssueAccumulator,
    align_each_line: Option<f32>,
) -> f32 {
    let origin = start.into();
    let (mut x0, mut limit) = origin.frame(first_baseline_y, max_width);
    // #898 measures the first line only: this holds that line's column edge until the pen starts
    // another line, which keeps the line-start origin every later line had before that issue.
    // Being measured is carried by `Some`, so a first line that starts on the column edge keeps
    // it. The distance from that edge to the line start is read off `line_left` at the tab, since
    // `line_left` - not `x0` - is the start of the line being placed.
    let mut first_line_edge = tab_origin;
    let mut first_item = page.items.len();
    let word_widths = (wrap_hangul_words && max_width.is_finite())
        .then(|| crate::shape::hangul_word_widths(&items));
    let held = origin
        .beside
        .map(|_| held_widths(&items, word_widths.as_deref()));
    let narrowed = |x0: f32, limit: f32| {
        origin.beside.is_some() && (x0 != origin.x || limit != origin.x + max_width)
    };
    let (left_edge, right_edge) = origin
        .beside
        .map_or((f32::NEG_INFINITY, f32::INFINITY), |b| {
            (b.left_edge, b.right_edge)
        });
    let needs = |x0: f32, limit: f32, idx: usize, i: usize| {
        held.as_ref()
            .filter(|_| narrowed(x0, limit))
            .map(|held| held[idx][i])
    };
    // Whether `extent` at `pen` does not fit a line that moves `lead` clear of the picture.
    let leaves = |pen: f32, extent: Extent, lead: f32, limit: f32| {
        let lead = lead.max(left_edge - (pen + extent.left));
        pen + extent.width + lead > limit || pen + extent.right + lead > right_edge + 0.01
    };
    // How far a finished line moves: by its alignment, with its outlines clear of the picture.
    let line_shift = |slack: f32, factor: f32, lead: f32, ink_end: f32| {
        (slack.max(0.0) * factor)
            .min(right_edge - ink_end)
            .max(lead)
    };
    // A line beside a picture is finished like an aligned one, so that it can move clear of it.
    let factor = align_each_line.or(origin.beside.map(|_| 0.0));
    // On a narrowed line: how far it must move to keep its outlines off a picture at its start,
    // and where its outlines end.
    let (mut lead, mut ink_end) = (0.0f32, f32::NEG_INFINITY);
    if let Some(lines) = lines.as_deref_mut() {
        lines.push(WrappedLine::new(page.items.len(), first_baseline_y));
    }
    // Apply first_indent only to the first line; subsequent and broken lines return to x0 (left margin).
    let mut line_left = x0 + first_indent;
    let mut x = line_left;
    // Soft wraps align by the last visible advance, excluding ordinary trailing spaces.
    let mut visible_end = x;
    let mut y = first_baseline_y;
    let mut previous_no_break = false;
    // Set once an ordinary space overflowed and stayed on the line at zero advance (rule B12):
    // the next allowed break starts a new line even if its glyph fits the width the space left,
    // the same as `lineseg::compute_linesegs`.
    let mut space_overflowed = false;

    if std::env::var_os("HWP_RENDER_TRACE").is_some() {
        let preview: String = items
            .iter()
            .filter_map(|i| match i {
                InlineItem::Run(r) => Some(r.text.as_str()),
                InlineItem::Tab
                | InlineItem::LineBreak(_)
                | InlineItem::Equation(_)
                | InlineItem::Table { .. } => None,
            })
            .collect::<String>()
            .chars()
            .take(20)
            .collect();
        eprintln!("TRACE y={first_baseline_y:.1} x={x0:.1} wrap={max_width:.0} [{preview}]");
    }

    // Runs of the current line, held under per-line alignment until the line ends.
    let mut pending: Option<Vec<(f32, f32, crate::shape::ShapedRun)>> = factor.map(|_| Vec::new());
    // Index-based walk (rather than `for item in items`) so the tab arm can look ahead at
    // the following segment via `tab_segment_width`/`first_run_decimal_offset`. Each slot is
    // taken by value via `mem::replace`; the placeholder left behind is never read again since
    // look-ahead only ever reads forward from `idx + 1`.
    let mut idx = 0usize;
    while idx < items.len() {
        let item = std::mem::replace(&mut items[idx], InlineItem::Tab);
        match item {
            InlineItem::Run(mut run) => {
                if let Some(line) = lines.as_deref_mut().and_then(|lines| lines.last_mut()) {
                    line.source_start.get_or_insert(run.start_wchar);
                }
                let fallback;
                let sources = if let Some(widths) = &word_widths {
                    &widths[idx].0
                } else {
                    fallback = crate::shape::glyph_source_sequences(&run);
                    &fallback
                };
                if word_widths.is_none()
                    && held.is_none()
                    && !space_overflowed
                    && (max_width.is_infinite() || x + run.width_pt <= limit)
                {
                    let w = run.width_pt;
                    previous_no_break = sources
                        .last()
                        .is_some_and(|source| crate::shape::source_has_no_break_space(source));
                    if align_each_line.is_some()
                        && let Some(last) = sources
                            .iter()
                            .rposition(|source| !crate::shape::source_is_space(&run, source))
                    {
                        let advance: f32 = run.glyphs[..=last].iter().map(|g| g.x_advance).sum();
                        visible_end = x + advance;
                    }
                    emit_line_run(page, &mut pending, x, y, run, border_fills, warnings);
                    x += w;
                    idx += 1;
                    continue;
                }
                // CJK can wrap between glyph clusters except on either side of NB_SPACE.
                let mut start = 0usize;
                let mut piece_x = x;
                let mut acc = 0.0f32;
                for i in 0..run.glyphs.len() {
                    let g = run.glyphs[i];
                    let is_space = crate::shape::source_is_space(&run, &sources[i]);
                    // Indent alone does not make the first line nonempty. On that line an
                    // overlong initial word can fall back to glyph wrapping without a blank line.
                    let line_start = line_left;
                    let occupied = i > start || piece_x > line_start;
                    let pen = piece_x + acc;
                    let need = needs(x0, limit, idx, i);
                    let width = if occupied {
                        word_widths
                            .as_ref()
                            .map_or(g.x_advance, |widths| widths[idx].1[i].max(g.x_advance))
                            .max(need.map_or(0.0, |need| need.room.width))
                    } else {
                        g.x_advance
                    };
                    let over = space_overflowed
                        || pen + width > limit
                        || need.is_some_and(|need| leaves(pen, need.room, lead, limit));
                    // `line_start`, not `x0`: a first-line indent alone is not content, the same
                    // as `lineseg::synthesized_line_starts`, which never breaks before its
                    // first glyph.
                    let line_has_content = i > start || piece_x > line_start;
                    let current_no_break = crate::shape::source_has_no_break_space(&sources[i]);
                    // An overflowing space stays on the outgoing line (rule B12) with no advance,
                    // so its underline or background never paints past the right edge.
                    // A space that starts a held group goes to the next line with it.
                    let starts_group =
                        need.is_some_and(|need| need.piece.width > g.x_advance + 0.001);
                    if over && line_has_content && is_space && !starts_group {
                        run.glyphs[i].x_advance = 0.0;
                        space_overflowed = true;
                        previous_no_break = false;
                        continue;
                    }
                    let break_allowed = !previous_no_break && !current_no_break;
                    if over && line_has_content && break_allowed {
                        if i > start {
                            let piece = run.slice_with_sources(start, i, sources);
                            emit_line_run(
                                page,
                                &mut pending,
                                piece_x,
                                y,
                                piece,
                                border_fills,
                                warnings,
                            );
                        }
                        if let Some(factor) = factor {
                            // A soft wrap drops the line's ordinary trailing spaces from its
                            // width (B12), so their advances must not paint decorations past
                            // the edge after the shift. FW_SPACE keeps its advance.
                            flush_line_runs(
                                page,
                                &mut pending,
                                align_each_line.is_some(),
                                border_fills,
                                warnings,
                            );
                            shift_wrapped_line(
                                page,
                                lines.as_deref_mut(),
                                first_item,
                                line_shift(limit - visible_end, factor, lead, ink_end),
                            );
                            first_item = page.items.len();
                        }
                        y += line_advance;
                        (x0, limit) = origin.frame(y, max_width);
                        (lead, ink_end) = (0.0, f32::NEG_INFINITY);
                        if let Some(lines) = lines.as_deref_mut() {
                            // Nothing of the run is on the line it leaves, which holds the tab
                            // or the spaces before it.
                            if i == 0
                                && let Some(last) = lines.last_mut()
                                && last.source_start == Some(run.start_wchar)
                            {
                                last.source_start = run.start_wchar.checked_sub(1);
                            }
                            let mut line = WrappedLine::new(page.items.len(), y);
                            let offset = sources[..i]
                                .iter()
                                .map(|text| text.encode_utf16().count() as u32)
                                .sum::<u32>();
                            line.source_start = Some(run.start_wchar.saturating_add(offset));
                            lines.push(line);
                        }
                        line_left = x0;
                        piece_x = x0;
                        visible_end = x0;
                        acc = 0.0;
                        start = i;
                        space_overflowed = false;
                        first_line_edge = None;
                    }
                    let pen = piece_x + acc;
                    if let Some(need) = needs(x0, limit, idx, i) {
                        // No room for a letter of the text size, or for the first piece.
                        let first = i == start && piece_x <= line_left;
                        let small = run.size_pt > limit - line_left + 0.01;
                        if (!is_space || starts_group)
                            && (small || first && leaves(pen, need.piece, lead, limit))
                            && let Some(line) =
                                lines.as_deref_mut().and_then(|lines| lines.last_mut())
                        {
                            line.overfull = true;
                        }
                        if let Some([ink_left, _, ink_right, _]) = need.ink {
                            lead = lead.max(left_edge - (pen + ink_left));
                            ink_end = ink_end.max(pen + ink_right);
                        }
                    }
                    acc += g.x_advance;
                    if !is_space {
                        visible_end = piece_x + acc;
                    }
                    previous_no_break = current_no_break;
                }
                if start == 0 && !run.glyphs.is_empty() {
                    // Keep the untouched source text, including runs whose glyphs outnumber
                    // source scalars. Only its advance can change when a space is collapsed.
                    run.width_pt = acc;
                    emit_line_run(page, &mut pending, piece_x, y, run, border_fills, warnings);
                    x = piece_x + acc;
                } else if start < run.glyphs.len() {
                    let piece = run.slice_with_sources(start, run.glyphs.len(), sources);
                    let w = piece.width_pt;
                    emit_line_run(
                        page,
                        &mut pending,
                        piece_x,
                        y,
                        piece,
                        border_fills,
                        warnings,
                    );
                    x = piece_x + w;
                } else {
                    x = piece_x;
                }
                idx += 1;
            }
            atomic @ (InlineItem::Equation(_) | InlineItem::Table { .. }) => {
                let width = match &atomic {
                    InlineItem::Equation(equation) => equation.width,
                    InlineItem::Table { width, .. } => *width,
                    _ => unreachable!(),
                };
                if x > line_left && (space_overflowed || x + width > limit) {
                    flush_line_runs(
                        page,
                        &mut pending,
                        align_each_line.is_some(),
                        border_fills,
                        warnings,
                    );
                    if let Some(factor) = factor {
                        shift_wrapped_line(
                            page,
                            lines.as_deref_mut(),
                            first_item,
                            line_shift(limit - visible_end, factor, lead, ink_end),
                        );
                        first_item = page.items.len();
                    }
                    y += line_advance;
                    (x0, limit) = origin.frame(y, max_width);
                    (lead, ink_end) = (0.0, f32::NEG_INFINITY);
                    if let Some(lines) = lines.as_deref_mut() {
                        lines.push(WrappedLine::new(page.items.len(), y));
                    }
                    line_left = x0;
                    x = x0;
                    first_line_edge = None;
                } else if x == line_left
                    && line_left > x0
                    && x + width > limit
                    && x0 + width <= limit
                {
                    // An empty indented line is not content. Use the continuation width
                    // without painting an empty line before the equation.
                    line_left = x0;
                    x = x0;
                }
                flush_line_runs(page, &mut pending, false, border_fills, warnings);
                let mut line = lines.as_deref_mut().and_then(|lines| lines.last_mut());
                let owns_line = width > limit - line_left;
                if let Some(line) = line.as_deref_mut() {
                    line.overfull |= owns_line && narrowed(x0, limit);
                }
                match atomic {
                    InlineItem::Equation(equation) => {
                        if let Some(line) = line {
                            if let Some((start, _)) = equation.source {
                                line.source_start.get_or_insert(start);
                            }
                            line.object_ascent = line.object_ascent.max(equation.ascent);
                            line.object_descent = line.object_descent.max(equation.descent);
                        }
                        crate::equation::render_into(page, *equation, x, y, warnings);
                    }
                    InlineItem::Table { height, start, .. } => {
                        if let Some(line) = line {
                            line.source_start.get_or_insert(start);
                            line.table_x = Some(x);
                            line.object_ascent = line.object_ascent.max(table_baseline_gap(height));
                            line.object_descent =
                                line.object_descent.max(height - table_baseline_gap(height));
                        }
                    }
                    _ => unreachable!(),
                }
                x += width;
                visible_end = x;
                if owns_line
                    && items
                        .get(idx + 1)
                        .is_some_and(|next| !matches!(next, InlineItem::LineBreak(_)))
                {
                    // The unmeasured over-wide case keeps the equation at its natural width
                    // on its own line. The alignment slack is zero, so it cannot move left.
                    first_item = page.items.len();
                    y += line_advance;
                    (x0, limit) = origin.frame(y, max_width);
                    (lead, ink_end) = (0.0, f32::NEG_INFINITY);
                    if let Some(lines) = lines.as_deref_mut() {
                        lines.push(WrappedLine::new(page.items.len(), y));
                    }
                    line_left = x0;
                    x = x0;
                    visible_end = x0;
                    first_line_edge = None;
                }
                previous_no_break = false;
                space_overflowed = false;
                idx += 1;
            }
            InlineItem::Tab => {
                // Keep item order: the runs before the tab precede its leader.
                flush_line_runs(page, &mut pending, false, border_fills, warnings);
                // The frame a stop is selected and placed in, on every line: the line's own
                // start, which carries the first-line indent - a paragraph's indent or a list
                // marker's advance. A #898 measured first line hands the selection its distance
                // from the column's left edge as well, so a left stop keeps that edge's position
                // while a right, centre or decimal stop and the default grid are measured from
                // the line's own start. The cached path and the line-cache synthesis both frame
                // at that start; a paragraph handed the rest line's start as `x0` used to frame a
                // measured first line there instead, moving those stops by its indent.
                let tab_frame = line_left;
                let tab_inset = first_line_edge.map(|edge| tab_frame - edge);
                let (target, chosen) =
                    cached_tab_advance(tabs, x - tab_frame, &items[idx + 1..], 0, 0, tab_inset);
                let next_x = (tab_frame + target).max(x);
                let stop = chosen.map(|(_, stop)| stop);
                if let Some(leads) = &mut warnings.tab_leads {
                    leads.push(next_x > x && stop.is_some_and(|stop| stop.fill != 0));
                }
                if let Some(capture) = &mut warnings.tab_placements {
                    // `pen` and `chosen`'s position are both offsets from `tab_frame`, the
                    // origin `cached_tab_advance` selected the stop against.
                    capture.placed(x - tab_frame, next_x - x, chosen);
                }
                // Draw the leader up to the start of the aligned segment.
                // hwp5_line_style maps the stop's TAB_DEF fill to a dash pattern.
                if let Some(stop) = stop
                    && stop.fill != 0
                    && warnings.charge_display_items(1)
                {
                    page.items.push(Item::Path {
                        commands: vec![PathCmd::MoveTo(x, y), PathCmd::LineTo(next_x, y)],
                        fill: None,
                        stroke: Some(Stroke {
                            color: 0x0000_0000,
                            width: 0.5,
                            dash: crate::shape_draw::dash_pattern(
                                crate::shape_draw::hwp5_line_style(stop.fill),
                                LEADER_DASH_SCALE,
                            ),
                        }),
                        rule: FillRule::NonZero,
                    });
                }
                x = next_x;
                visible_end = next_x;
                previous_no_break = false;
                space_overflowed = false;
                idx += 1;
            }
            InlineItem::LineBreak(_) => {
                flush_line_runs(page, &mut pending, false, border_fills, warnings);
                if let Some(factor) = factor {
                    shift_wrapped_line(
                        page,
                        lines.as_deref_mut(),
                        first_item,
                        line_shift(limit - x, factor, lead, ink_end),
                    );
                    first_item = page.items.len();
                }
                y += line_advance;
                (x0, limit) = origin.frame(y, max_width);
                (lead, ink_end) = (0.0, f32::NEG_INFINITY);
                if let Some(lines) = lines.as_deref_mut() {
                    lines.push(WrappedLine::new(page.items.len(), y));
                }
                line_left = x0;
                x = x0;
                visible_end = x0;
                first_line_edge = None;
                previous_no_break = false;
                space_overflowed = false;
                idx += 1;
            }
        }
    }
    flush_line_runs(page, &mut pending, false, border_fills, warnings);
    if let Some(factor) = factor {
        shift_wrapped_line(
            page,
            lines,
            first_item,
            line_shift(limit - x, factor, lead, ink_end),
        );
    }
    y
}

/// Places a run now, or, when `pending` is `Some` (per-line alignment), holds it until its
/// line ends so a soft wrap can still collapse the line's trailing spaces.
fn emit_line_run(
    page: &mut PageList,
    pending: &mut Option<Vec<(f32, f32, crate::shape::ShapedRun)>>,
    x: f32,
    y: f32,
    run: crate::shape::ShapedRun,
    border_fills: &[BorderFill],
    warnings: &mut RenderIssueAccumulator,
) {
    match pending {
        Some(held) => held.push((x, y, run)),
        None => push_run(page, x, y, run, border_fills, warnings),
    }
}

/// Places the held runs of the current line. With `trim_trailing` (a soft wrap), ordinary
/// trailing spaces get zero advance and their runs' `width_pt` shrinks to match, the same
/// collapse `trim_trailing_spaces` applies on the cached path (B12).
fn flush_line_runs(
    page: &mut PageList,
    pending: &mut Option<Vec<(f32, f32, crate::shape::ShapedRun)>>,
    trim_trailing: bool,
    border_fills: &[BorderFill],
    warnings: &mut RenderIssueAccumulator,
) {
    let Some(held) = pending else {
        return;
    };
    if trim_trailing {
        for (_, _, run) in held.iter_mut().rev() {
            let sources = crate::shape::glyph_source_sequences(run);
            let mut keep = run.glyphs.len();
            while keep > 0
                && sources
                    .get(keep - 1)
                    .is_some_and(|source| crate::shape::source_is_space(run, source))
            {
                keep -= 1;
            }
            for g in &mut run.glyphs[keep..] {
                g.x_advance = 0.0;
            }
            run.width_pt = run.glyphs.iter().map(|g| g.x_advance).sum();
            if keep > 0 {
                break;
            }
        }
    }
    for (x, y, run) in held.drain(..) {
        push_run(page, x, y, run, border_fills, warnings);
    }
}

fn shift_wrapped_line(
    page: &mut PageList,
    lines: Option<&mut Vec<WrappedLine>>,
    first_item: usize,
    offset: f32,
) {
    if let Some(x) = lines
        .and_then(|lines| lines.last_mut())
        .and_then(|line| line.table_x.as_mut())
    {
        *x += offset;
    }
    if offset > 0.0 && first_item < page.items.len() {
        let shifted: Vec<_> = page
            .items
            .drain(first_item..)
            .map(|item| translate_item(item, offset, 0.0))
            .collect();
        page.items.extend(shifted);
    }
}

/// Resolve the pen position relative to the line origin and the stop used to
/// reach it. The preview uses the displayed digits. A native cache can
/// reserve a fixed field width instead (see cached_tab_advance, #902).
///
/// `inset` names the line's start: `None` when it keeps its own origin, `Some(distance)` when it
/// is the measured first line `distance` pt from the column's left edge, from which a left stop
/// is measured (#898).
///
/// The second element carries the stop landed on together with the line-start position it was
/// measured from - the frame `rel` is in - because a caller that recomputes the offset with the
/// segment's native width (#902) must not read the stop's column-edge `pos_pt` instead.
pub(crate) fn cached_tab_advance(
    tabs: &[TabStop],
    rel: f32,
    following: &[InlineItem],
    extra_hu: u32,
    trailing_spaces: usize,
    inset: Option<f32>,
) -> (f32, Option<(f32, TabStop)>) {
    let (position, stop) = crate::tab::next_tab_at_inset(tabs, rel, inset, TAB_INTERVAL_PT);
    let Some(stop) = stop else {
        return (position, None);
    };
    let (width, decimal) =
        tab_segment_metrics(following, extra_hu, trailing_spaces, stop.kind == 3);
    let target = crate::tab::tab_segment_offset(stop.kind, position, width, decimal);
    // A segment wider than the available gap cannot push the pen backwards.
    (target.max(rel), Some((position, stop)))
}

/// A pen advanced by an unmeasured object can reach a different stop at
/// placement. Keep the segment metrics independent of the provisional stop.
pub(crate) fn tab_segment_metrics(
    following: &[InlineItem],
    extra_hu: u32,
    trailing_spaces: usize,
    need_decimal: bool,
) -> (f32, Option<f32>) {
    // A field after the leading decimal does not move the separator.
    let decimal = need_decimal
        .then(|| first_run_decimal_offset(following))
        .flatten();
    let mut width = tab_segment_width(following) + extra_hu as f32 / 100.0;
    if trailing_spaces > 0 {
        width -= trailing_space_width(following, trailing_spaces);
    }
    (width, decimal)
}

/// Count only the terminal ordinary spaces in the source. A page-number
/// field can follow what looks like a trailing space in the shaped text.
fn trailing_space_width(following: &[InlineItem], mut left: usize) -> f32 {
    let end = following
        .iter()
        .position(|item| matches!(item, InlineItem::Tab | InlineItem::LineBreak(_)))
        .unwrap_or(following.len());
    let mut width = 0.0;
    for item in following[..end].iter().rev() {
        let InlineItem::Run(run) = item else { break };
        let sources = crate::shape::glyph_source_sequences(run);
        for (glyph, source) in run.glyphs.iter().zip(&sources).rev() {
            if left == 0 || !crate::shape::source_is_space(run, source) {
                return width;
            }
            width += glyph.x_advance;
            left = left.saturating_sub(source.len());
        }
    }
    width
}

/// Natural width of the inline items following a tab, up to but excluding the next
/// `InlineItem::Tab` or `InlineItem::LineBreak` (or the end of `items`). Used so right,
/// center and decimal placement can look ahead at the segment before it is placed. Zero when
/// the segment is empty.
fn tab_segment_width(items: &[InlineItem]) -> f32 {
    items
        .iter()
        .take_while(|item| !matches!(item, InlineItem::Tab | InlineItem::LineBreak(_)))
        .map(|item| match item {
            InlineItem::Run(run) => run.width_pt,
            InlineItem::Equation(eq) => eq.width,
            InlineItem::Table { width, .. } => *width,
            InlineItem::Tab | InlineItem::LineBreak(_) => 0.0,
        })
        .sum()
}

/// The accumulated `x_advance` up to (not including) the first glyph whose source contains a
/// decimal separator (`.`), in the first run of the segment. `None` when
/// that run has no separator, or the segment doesn't start with a run at all — the tab arm
/// then falls back to right-tab placement, per a decimal tab with no decimal value.
fn first_run_decimal_offset(items: &[InlineItem]) -> Option<f32> {
    let InlineItem::Run(run) = items.first()? else {
        return None;
    };
    let sources = crate::shape::glyph_source_sequences(run);
    let dot_idx = sources.iter().position(|source| source.contains('.'))?;
    Some(run.glyphs[..dot_idx].iter().map(|g| g.x_advance).sum())
}

#[cfg(test)]
mod page_number_layout_tests {
    use super::{PageNumberState, control_char_shape, page_number_alignment};
    use crate::issues::RenderIssueAccumulator;
    use hwp_model::{CharShapeId, Control, GenericControl, HwpChar, Paragraph, ParagraphList};

    #[test]
    fn 고정_위치_정렬() {
        assert_eq!(page_number_alignment(1, 1), -1);
        assert_eq!(page_number_alignment(2, 1), 0);
        assert_eq!(page_number_alignment(3, 1), 1);
        assert_eq!(page_number_alignment(4, 2), -1);
        assert_eq!(page_number_alignment(5, 2), 0);
        assert_eq!(page_number_alignment(6, 2), 1);
    }

    #[test]
    fn 안쪽_바깥쪽은_홀짝에_따라_반전() {
        for outside in [7, 8] {
            assert_eq!(page_number_alignment(outside, 1), 1);
            assert_eq!(page_number_alignment(outside, 2), -1);
        }
        for inside in [9, 10] {
            assert_eq!(page_number_alignment(inside, 1), -1);
            assert_eq!(page_number_alignment(inside, 2), 1);
        }
    }

    #[test]
    fn 쪽번호_컨트롤은_자신의_문자모양을_사용() {
        let para = Paragraph {
            chars: vec![
                HwpChar::Text('앞'),
                HwpChar::ExtCtrl {
                    code: 3,
                    ctrl_id: *b"pgnp",
                    payload: Vec::new(),
                    ctrl_index: Some(1),
                },
            ],
            char_shape_runs: vec![(0, CharShapeId(2)), (1, CharShapeId(7))],
            ..Paragraph::default()
        };

        assert_eq!(control_char_shape(&para, 1), Some(CharShapeId(7)));
    }

    fn generic(ctrl_id: [u8; 4], data: Vec<u8>, paragraphs: Vec<Paragraph>) -> Control {
        Control::Generic(GenericControl {
            ctrl_id,
            data,
            paragraph_lists: if paragraphs.is_empty() {
                Vec::new()
            } else {
                vec![ParagraphList {
                    header_data: Vec::new(),
                    paragraphs,
                }]
            },
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    /// Hangul inserts page numbering wherever the caret was, so genuine documents
    /// carry `pgnp`/`nwno` inside a text box's paragraph list rather than in the
    /// body flow. The page-level state must still pick them up.
    #[test]
    fn 중첩_문단_리스트의_쪽번호_컨트롤도_적용된다() {
        let mut pgnp = vec![0u8; 12];
        pgnp[..4].copy_from_slice(&(5u32 << 8).to_le_bytes()); // Bottom center.
        pgnp[10..12].copy_from_slice(&(u16::from(b'-')).to_le_bytes());
        let mut nwno = vec![0u8; 8];
        nwno[4..6].copy_from_slice(&7u16.to_le_bytes());

        let inner = Paragraph {
            controls: vec![
                generic(*b"pgnp", pgnp, Vec::new()),
                generic(*b"nwno", nwno, Vec::new()),
            ],
            ..Paragraph::default()
        };
        let outer = Paragraph {
            controls: vec![generic(*b"gso ", Vec::new(), vec![inner])],
            ..Paragraph::default()
        };

        let mut warnings = RenderIssueAccumulator::new();
        let mut state = PageNumberState::new(1);
        state.apply_controls(&outer, &mut warnings);
        assert_eq!(
            state.placement.map(|p| p.position),
            Some(5),
            "중첩 문단의 pgnp도 쪽번호를 배치해야"
        );
        assert_eq!(
            state.visible_number(),
            Some(7),
            "중첩 nwno도 번호를 재시작해야"
        );
    }
}

#[cfg(test)]
mod para_geom_tests {
    use super::{ParaGeom, line_indents, para_geometry};
    use hwp_model::{Document, ParaShape, ParaShapeId, Paragraph};

    #[test]
    fn 문단_기하_단위변환() {
        let mut doc = Document::default();
        doc.header.para_shapes.push(ParaShape {
            margin_left: 4000,
            margin_right: 2000,
            indent: 3000,
            spacing_top: 1200,
            spacing_bottom: 600,
            ..ParaShape::default()
        });
        let para = Paragraph {
            para_shape: ParaShapeId(0),
            ..Paragraph::default()
        };
        let g = para_geometry(&doc, &para);
        // IR margins use twice HWPUNIT, so divide by 200; keep indentation separate from left.
        assert_eq!(g.left, 20.0); // margin_left 4000 / 200
        assert_eq!(g.first_indent, 15.0); // indent 3000 / 200
        assert_eq!(g.right, 10.0);
        assert_eq!(g.spacing_top, 6.0);
        assert_eq!(g.spacing_bottom, 3.0);
        // Preserve negative hanging indent: the first line is farther left; divide by 200.
        doc.header.para_shapes[0].indent = -1000;
        assert_eq!(para_geometry(&doc, &para).first_indent, -5.0);
        assert_eq!(para_geometry(&doc, &para).left, 20.0);
        // An out-of-range para_shape yields zero.
        let p2 = Paragraph {
            para_shape: ParaShapeId(99),
            ..Paragraph::default()
        };
        assert_eq!(para_geometry(&doc, &p2).left, 0.0);
    }

    #[test]
    fn 줄_들여쓰기는_내어쓰기_구간을_텍스트_영역_안에_둔다() {
        // Positive indent shifts only the first line; later lines start at the line box's left edge.
        let indent = ParaGeom {
            first_indent: 15.0,
            ..ParaGeom::default()
        };
        assert_eq!(line_indents(&indent, 0.0), (15.0, 0.0));
        // Negative indent without a marker: first line starts at the box left, later lines use the hanging offset.
        let hanging = ParaGeom {
            first_indent: -14.0,
            ..ParaGeom::default()
        };
        assert_eq!(line_indents(&hanging, 0.0), (0.0, 14.0));
        // With a marker, first-line text clears its width, at least the hanging-indent width.
        assert_eq!(line_indents(&hanging, 9.0), (14.0, 14.0));
        assert_eq!(line_indents(&hanging, 20.0), (20.0, 14.0));
        // Lists without hanging indent must still avoid overlapping their marker.
        assert_eq!(line_indents(&ParaGeom::default(), 9.0), (9.0, 0.0));
    }
}

#[cfg(test)]
mod diagonal_tests {
    use super::diagonal_dirs;

    #[test]
    fn 대각선_방향_비트() {
        // Both zero means no diagonals.
        assert_eq!(diagonal_dirs(0), (false, false));
        // Setting only 3D/shadow bits0-1 does not enable diagonals.
        assert_eq!(diagonal_dirs(0b11), (false, false));
        // slash(bit2~4) → `/`.
        assert_eq!(diagonal_dirs(0x4), (true, false));
        // backSlash(bit5~7) → `\`.
        assert_eq!(diagonal_dirs(0x20), (false, true));
        // Both diagonals, forming an X.
        assert_eq!(diagonal_dirs(0x4 | 0x20), (true, true));
    }
}

#[cfg(test)]
mod justify_tests {
    use super::*;
    use crate::fonts::LoadedFont;
    use crate::shape::Glyph;
    use std::sync::Arc;

    fn run(advs: &[f32]) -> InlineItem {
        run_t("", advs)
    }

    fn run_t(text: &str, advs: &[f32]) -> InlineItem {
        let glyphs: Vec<Glyph> = advs
            .iter()
            .map(|&a| Glyph {
                id: 0,
                x_advance: a,
                x_offset: 0.0,
                y_offset: 0.0,
            })
            .collect();
        InlineItem::Run(crate::shape::ShapedRun {
            font: Arc::new(LoadedFont {
                data: Arc::new(Vec::new()),
                index: 0,
                family: String::new(),
            }),
            size_pt: 10.0,
            x_scale: 1.0,
            color: 0,
            bold: false,
            italic: false,
            underline_kind: 0,
            underline_shape: 0,
            strike: false,
            strike_shape: 0,
            emphasis: 0,
            underline_color: 0xFFFF_FFFF,
            shade_color: 0xFFFF_FFFF,
            shadow: None,
            shadow_gap: (0, 0),
            outline: false,
            emboss: false,
            engrave: false,
            border_fill_id: 0,
            glyphs,
            width_pt: advs.iter().sum(),
            text: text.to_string(),
            start_wchar: 0,
            fw_space: false,
        })
    }

    fn total_adv(items: &[InlineItem]) -> f32 {
        items
            .iter()
            .map(|i| match i {
                InlineItem::Run(r) => r.glyphs.iter().map(|g| g.x_advance).sum(),
                InlineItem::Tab
                | InlineItem::LineBreak(_)
                | InlineItem::Equation(_)
                | InlineItem::Table { .. } => 0.0,
            })
            .sum()
    }

    #[test]
    fn 양쪽정렬_잉여를_글자사이에_분배() {
        // Natural width 30, segment width 45: divide 15 slack equally over two non-final gaps (7.5 each).
        let mut items = vec![run(&[10.0, 10.0, 10.0])];
        let shift = align_line(&mut items, 0, 45.0, 30.0, false);
        assert_eq!(shift, 0.0);
        assert!(
            (total_adv(&items) - 45.0).abs() < 0.01,
            "줄이 seg_width를 채워야"
        );
        if let InlineItem::Run(r) = &items[0] {
            assert!((r.glyphs[0].x_advance - 17.5).abs() < 0.01);
            assert!(
                (r.glyphs[2].x_advance - 10.0).abs() < 0.01,
                "마지막 글리프는 불변"
            );
            assert!((r.width_pt - 45.0).abs() < 0.01, "width_pt 갱신");
        }
    }

    #[test]
    fn 공백이_있으면_공백에만_분배() {
        // Five glyphs for "ab cd"; assign all slack to the space at index 2.
        let mut items = vec![run_t("ab cd", &[10.0, 10.0, 5.0, 10.0, 10.0])];
        align_line(&mut items, 0, 60.0, 45.0, false); // slack 15
        if let InlineItem::Run(r) = &items[0] {
            assert!((r.glyphs[2].x_advance - 20.0).abs() < 0.01, "공백 5+15=20");
            assert!((r.glyphs[0].x_advance - 10.0).abs() < 0.01, "글자 불변");
            assert!((r.glyphs[4].x_advance - 10.0).abs() < 0.01, "글자 불변");
        }
        assert!((total_adv(&items) - 60.0).abs() < 0.01);
    }

    #[test]
    fn 후행_공백엔_분배안함() {
        // A trailing space in "ab ": distribute over visible glyphs as if no space, reaching the line end.
        let mut items = vec![run_t("ab ", &[10.0, 10.0, 5.0])];
        align_line(&mut items, 0, 40.0, 25.0, false); // slack 15
        if let InlineItem::Run(r) = &items[0] {
            // Exclude trailing space at index 2; last_visible=1 leaves one gap, giving index 0 all 15 slack.
            assert!(
                (r.glyphs[0].x_advance - 25.0).abs() < 0.01,
                "{}",
                r.glyphs[0].x_advance
            );
            assert!((r.glyphs[2].x_advance - 5.0).abs() < 0.01, "후행 공백 불변");
        }
    }

    #[test]
    fn 마지막_줄은_늘리지_않음() {
        let mut items = vec![run(&[10.0, 10.0, 10.0])];
        align_line(&mut items, 0, 45.0, 30.0, true);
        assert!(
            (total_adv(&items) - 30.0).abs() < 0.01,
            "마지막 줄은 ragged 유지"
        );
    }

    #[test]
    fn 가운데_오른쪽은_shift만() {
        let mut center = vec![run(&[10.0, 10.0])];
        assert!((align_line(&mut center, 3, 40.0, 20.0, false) - 10.0).abs() < 0.01);
        assert!(
            (total_adv(&center) - 20.0).abs() < 0.01,
            "가운데는 advance 불변"
        );
        let mut right = vec![run(&[10.0, 10.0])];
        assert!((align_line(&mut right, 2, 40.0, 20.0, false) - 20.0).abs() < 0.01);
    }

    #[test]
    fn distribute_includes_the_trailing_gap() {
        // Split 15pt of slack across three gaps, including the trailing gap.
        let mut items = vec![run(&[10.0, 10.0, 10.0])];
        let shift = align_line(&mut items, 4, 45.0, 30.0, false);
        assert_eq!(shift, 0.0);
        if let InlineItem::Run(r) = &items[0] {
            for g in &r.glyphs {
                assert!((g.x_advance - 15.0).abs() < 0.01);
            }
        }
        assert!((total_adv(&items) - 45.0).abs() < 0.01);
    }

    #[test]
    fn distribute_stretches_the_final_line() {
        // Unlike ordinary justification, distribute also stretches the final line.
        let mut items = vec![run(&[10.0, 10.0, 10.0])];
        align_line(&mut items, 4, 45.0, 30.0, true);
        assert!(
            (total_adv(&items) - 45.0).abs() < 0.01,
            "distribute should fill seg_width on the final line"
        );
    }

    #[test]
    fn divide_excludes_the_trailing_gap() {
        // Split 15pt of slack across the two gaps before the final glyph.
        let mut items = vec![run(&[10.0, 10.0, 10.0])];
        align_line(&mut items, 5, 45.0, 30.0, false);
        if let InlineItem::Run(r) = &items[0] {
            assert!((r.glyphs[0].x_advance - 17.5).abs() < 0.01);
            assert!((r.glyphs[1].x_advance - 17.5).abs() < 0.01);
            assert!(
                (r.glyphs[2].x_advance - 10.0).abs() < 0.01,
                "the trailing gap must remain unchanged"
            );
        }
        assert!((total_adv(&items) - 45.0).abs() < 0.01);
    }

    #[test]
    fn divide_stretches_the_final_line_without_space_priority() {
        // The final line is stretched and whitespace receives no priority.
        let mut items = vec![run_t("a b", &[10.0, 5.0, 10.0])];
        align_line(&mut items, 5, 40.0, 25.0, true);
        if let InlineItem::Run(r) = &items[0] {
            assert!((r.glyphs[0].x_advance - 17.5).abs() < 0.01);
            assert!(
                (r.glyphs[1].x_advance - 12.5).abs() < 0.01,
                "whitespace should receive one equal gap share"
            );
            assert!((r.glyphs[2].x_advance - 10.0).abs() < 0.01);
        }
        assert!(
            (total_adv(&items) - 40.0).abs() < 0.01,
            "divide should fill seg_width on the final line"
        );
    }

    #[test]
    fn distribute_uses_all_slack_on_a_short_line() {
        let mut items = vec![run(&[10.0, 10.0])];
        align_line(&mut items, 4, 100.0, 20.0, false);
        assert!((total_adv(&items) - 100.0).abs() < 0.01);
    }

    #[test]
    fn distribute_can_stretch_a_single_glyph_via_its_trailing_gap() {
        let mut items = vec![run(&[10.0])];
        align_line(&mut items, 4, 30.0, 10.0, false);
        assert!((total_adv(&items) - 30.0).abs() < 0.01);
    }
}

#[cfg(test)]
mod table_width_tests {
    use super::*;
    use hwp_model::{BorderFillId, Cell, HwpUnit};

    fn cell(col: u16, row: u16, col_span: u16, width: i32) -> Cell {
        Cell {
            list_attr: 0,
            col,
            row,
            col_span,
            row_span: 1,
            width: HwpUnit(width),
            height: HwpUnit(1800),
            margins: [0; 4],
            border_fill: BorderFillId(1),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        }
    }

    fn table(rows: u16, cols: u16, cells: Vec<Cell>) -> Table {
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr: 0,
            rows,
            cols,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: Vec::new(),
            border_fill: BorderFillId(1),
            table_tail: Vec::new(),
            cells,
            caption: None,
            extras: Vec::new(),
        }
    }

    /// Columns covered only by merged cells must derive widths from those cells (no col_span==1 cell).
    #[test]
    fn 병합_열_폭_유도() {
        // row0: [col0 span2 w=200pt][col2 span1 w=100pt]
        // row1: [col0 span1 w=80pt][col1 span2 w=220pt]; only the merged cell defines col1.
        let cells = vec![
            cell(0, 0, 2, 20000),
            cell(2, 0, 1, 10000),
            cell(0, 1, 1, 8000),
            cell(1, 1, 2, 22000),
        ];
        let t = table(2, 3, cells);
        // Initialize from col_span==1 cells, matching layout_table.
        let mut col_w = vec![0.0f32; 3];
        for c in &t.cells {
            if c.col_span == 1 {
                col_w[c.col as usize] = col_w[c.col as usize].max(c.width.to_pt() as f32);
            }
        }
        assert_eq!(col_w, vec![80.0, 0.0, 100.0]); // col1 is unknown.

        derive_col_widths(&mut col_w, &t, f32::MAX); // Do not trigger the cap.
        assert!((col_w[1] - 120.0).abs() < 0.01, "col1 유도값: {col_w:?}");
        assert!(col_w.iter().all(|w| *w > 0.0), "미지 열 없어야: {col_w:?}");
        assert!(
            (col_w.iter().sum::<f32>() - 300.0).abs() < 0.5,
            "총 폭=표 실제 폭 300pt: {col_w:?}"
        );
    }

    /// Columns of 20, 20, 50, 10, 20 and 20 mm under rows of 2+2+2 and 3+3: no cell stands alone,
    /// yet the two rows together place every border a cell uses (#978).
    #[test]
    fn merged_rows_place_the_borders_between_them() {
        let rows = |second: i32| {
            table(
                2,
                6,
                vec![
                    cell(0, 0, 2, 4000),
                    cell(2, 0, 2, 6000),
                    cell(4, 0, 2, 4000),
                    cell(0, 1, 3, second),
                    cell(3, 1, 3, 14000 - second),
                ],
            )
        };
        let borders = |t: &Table| {
            let mut col_w = vec![0.0f32; 6];
            derive_col_widths(&mut col_w, t, f32::MAX);
            prefix_sums(&col_w, 0.0)
        };
        let drawn = borders(&rows(9000));
        for (border, at) in [(0, 0.0), (2, 40.0), (3, 90.0), (4, 100.0), (6, 140.0)] {
            assert!((drawn[border] - at).abs() < 0.01, "{border}: {drawn:?}");
        }
        // Rounding of a saved width does not break the agreement.
        let mut rounded = rows(9000);
        rounded.cells[4].width = HwpUnit(5002);
        assert!((borders(&rounded)[3] - 90.0).abs() < 0.05);
        // The second row would put its border past the third of the first: keep the equal split.
        let crossed = borders(&rows(11000));
        assert!((crossed[3] - 70.0).abs() < 0.5, "{crossed:?}");
        // The rows disagree about the right edge: keep the equal split.
        let mut conflict = rows(9000);
        conflict.cells[4].width = HwpUnit(8000);
        let halves: Vec<f32> = {
            let mut col_w = vec![0.0f32; 6];
            derive_col_widths(&mut col_w, &conflict, f32::MAX);
            col_w
        };
        assert!((halves[2] - halves[3]).abs() < 0.01, "{halves:?}");
    }

    /// Normal tables containing only col_span==1 cells must preserve their widths (scale s=1).
    #[test]
    fn 정상_표_열폭_불변() {
        let cells = vec![
            cell(0, 0, 1, 10000),
            cell(1, 0, 1, 15000),
            cell(2, 0, 1, 5000),
        ];
        let t = table(1, 3, cells);
        let mut col_w = vec![100.0f32, 150.0, 50.0];
        derive_col_widths(&mut col_w, &t, f32::MAX); // Do not trigger the cap.
        assert_eq!(col_w, vec![100.0, 150.0, 50.0]);
    }

    /// Shrink a 300pt actual table width to 150pt available width while preserving proportions.
    #[test]
    fn 본문폭_초과_표_축소() {
        let cells = vec![
            cell(0, 0, 1, 10000),
            cell(1, 0, 1, 15000),
            cell(2, 0, 1, 5000),
        ];
        let t = table(1, 3, cells); // Actual width is 300pt.
        let mut col_w = vec![100.0f32, 150.0, 50.0];
        derive_col_widths(&mut col_w, &t, 150.0);
        let sum: f32 = col_w.iter().sum();
        assert!((sum - 150.0).abs() < 0.5, "가용 폭 150pt로 축소: {col_w:?}");
        // Preserve relative proportions 2:3:1.
        assert!((col_w[0] - 50.0).abs() < 0.5, "{col_w:?}");
        assert!((col_w[1] - 75.0).abs() < 0.5, "{col_w:?}");
        assert!((col_w[2] - 25.0).abs() < 0.5, "{col_w:?}");
    }

    #[test]
    fn max_cell_margin_is_inherited_without_mutating_the_ir() {
        let mut c = cell(0, 0, 1, 10000);
        c.list_attr |= Cell::OWN_MARGIN;
        c.margins = [u16::MAX, 0, u16::MAX, u16::MAX];
        let t = table(1, 1, vec![c.clone()]);
        let margins = cell_margins(
            &Table {
                inner_margins: [700, 800, 900, 1000],
                ..t.clone()
            },
            &c,
        );
        assert_eq!(margins, (7.0, 0.0, 9.0, 10.0));
        assert_eq!(c.margins, [u16::MAX, 0, u16::MAX, u16::MAX]);

        // A table that states the 0xffff sentinel inherits Hangul's default per side.
        let inherited = Table {
            inner_margins: [u16::MAX; 4],
            ..t.clone()
        };
        assert_eq!(cell_margins(&inherited, &c), (5.1, 0.0, 1.41, 1.41));

        // A stated all-zero table margin stays zero (#893).
        let zeroed = Table {
            inner_margins: [0; 4],
            ..t
        };
        assert_eq!(cell_margins(&zeroed, &c), (0.0, 0.0, 0.0, 0.0));
    }
}

#[cfg(test)]
mod certification_budget_tests {
    use super::*;
    use hwp_model::{
        BinRef, BinStream, GenericControl, GradientSpec, HwpChar, LineSeg, OpaqueRecord, Picture,
        ShapeGeom, ShapeKind,
    };

    fn assert_budget_failure(document: &Document, budget: LayoutBudget) {
        let mut store = FontStore::new_isolated();
        let mut issues = RenderIssueAccumulator::new();
        let error = match layout_document_bounded(document, &mut store, &mut issues, &budget) {
            Ok(_) => panic!("budget must fail"),
            Err(error) => error,
        };
        assert!(matches!(error, RenderError::LayoutBudgetExceeded { .. }));
        assert!(issues.finish().issues.iter().any(|issue| {
            issue.code == RenderIssueCode::LayoutBudgetExceeded
                && issue.severity == crate::issues::RenderIssueSeverity::Fatal
        }));
    }

    fn generic(shapes: Vec<ShapeGeom>, raw_children: Vec<OpaqueRecord>) -> Control {
        Control::Generic(GenericControl {
            ctrl_id: *b"gso ",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children,
            gso_shapes: shapes,
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    fn rect() -> ShapeGeom {
        ShapeGeom {
            placement: None,
            kind: ShapeKind::Rect,
            x: 0,
            y: 0,
            w: 100,
            h: 100,
            points: Vec::new(),
            fill: 0,
            fill_gradient: None,
            border_color: 0,
            border_width: 1,
            round_ratio: 0,
            border_style: 0,
            arrow_start: 0,
            arrow_end: 0,
            anchored: false,
            description: None,
            image_fill_dropped: false,
            text_margins: None,
            text_vert_align: None,
        }
    }

    #[test]
    fn 백만_미만_대량_item도_사전_예산에서_중단() {
        let mut document = hwp_convert::from_markdown("x");
        document.sections[0].paragraphs[0].chars =
            (0..100_000).map(|_| HwpChar::Text('a')).collect();
        let mut budget = LayoutBudget::certification();
        budget.max_display_items = 50_000;
        budget.max_estimated_work = 300_000;
        assert_budget_failure(&document, budget);
    }

    #[test]
    fn 십만_page_reset은_페이지_할당_전에_중단() {
        let mut document = hwp_convert::from_markdown("x");
        document.sections[0].paragraphs[0].line_segs = (0..100_000)
            .map(|index| LineSeg {
                text_start: 0,
                v_pos: if index % 2 == 0 { 1 } else { 0 },
                line_height: 1_000,
                text_height: 1_000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width: 42_000,
                flags: 0,
            })
            .collect();
        assert_budget_failure(&document, LayoutBudget::certification());
    }

    #[test]
    fn 같은_대형_bindata_반복_참조는_reference_quota로_중단() {
        let mut document = hwp_convert::from_markdown("x");
        document.bin_streams.push(BinStream {
            name: "shared-image".to_string(),
            data: vec![0; 1024 * 1024],
        });
        let picture = Control::Picture(Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(100),
            height: HwpUnit(100),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: None,
            bin_ref: BinRef::ItemRef("shared-image".to_string()),
            extras: Vec::new(),
        });
        document.sections[0].paragraphs[0].controls = vec![picture; 300];
        assert_budget_failure(&document, LayoutBudget::certification());
    }

    /// GG-15: picture-effect flags produce a typed warning instead of a silent omission.
    #[test]
    fn 그림효과_플래그는_타입화된_보고() {
        let mut document = hwp_convert::from_markdown("x");
        document.bin_streams.push(BinStream {
            name: "fx-image".to_string(),
            data: vec![0; 16],
        });
        let picture = Control::Picture(Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(100),
            height: HwpUnit(100),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0x1, // Shadow effect.
            effects_raw: vec![1, 0, 0, 0],
            placement: None,
            caption: None,
            bin_ref: BinRef::ItemRef("fx-image".to_string()),
            extras: Vec::new(),
        });
        document.sections[0].paragraphs[0].controls = vec![picture];
        let mut store = FontStore::new();
        let mut warns = RenderIssueAccumulator::new();
        let _ = layout_document(&document, &mut store, &mut warns);
        let report = warns.finish();
        let issue = report
            .issues
            .iter()
            .find(|i| i.code == RenderIssueCode::PictureEffectsUnsupported)
            .expect("효과 미지원 보고");
        assert_eq!(issue.severity, crate::issues::RenderIssueSeverity::Warning);

        // Zero flags produce no warning.
        let document2 = hwp_convert::from_markdown("x");
        let mut warns2 = RenderIssueAccumulator::new();
        let _ = layout_document(&document2, &mut store, &mut warns2);
        assert!(
            !warns2
                .finish()
                .issues
                .iter()
                .any(|i| i.code == RenderIssueCode::PictureEffectsUnsupported)
        );
    }

    #[test]
    fn 점이_없는_도형_십만개도_path_할당_전에_중단() {
        let mut document = hwp_convert::from_markdown("x");
        document.sections[0].paragraphs[0].controls =
            vec![generic(vec![rect(); 100_000], Vec::new())];
        assert_budget_failure(&document, LayoutBudget::certification());
    }

    #[test]
    fn 깊은_raw_record는_재귀_렌더_전에_중단() {
        let mut record = OpaqueRecord {
            tag: 0x56,
            data: Vec::new(),
            children: Vec::new(),
        };
        for _ in 0..65 {
            record = OpaqueRecord {
                tag: 0x56,
                data: Vec::new(),
                children: vec![record],
            };
        }
        let mut document = hwp_convert::from_markdown("x");
        document.sections[0].paragraphs[0].controls = vec![generic(Vec::new(), vec![record])];
        assert_budget_failure(&document, LayoutBudget::certification());
    }

    #[test]
    fn shape_points와_gradient_stops는_각각_할당량으로_제한() {
        let mut points_document = hwp_convert::from_markdown("x");
        let mut point_shape = rect();
        point_shape.kind = ShapeKind::Polygon;
        point_shape.points = vec![(0, 0); 101];
        points_document.sections[0].paragraphs[0].controls =
            vec![generic(vec![point_shape], Vec::new())];
        let mut point_budget = LayoutBudget::certification();
        point_budget.max_shape_points = 100;
        assert_budget_failure(&points_document, point_budget);

        let mut stops_document = hwp_convert::from_markdown("x");
        let mut gradient_shape = rect();
        gradient_shape.fill_gradient = Some(GradientSpec {
            radial: false,
            angle_deg: 0.0,
            center_x: 0,
            center_y: 0,
            step: 255,
            stops: vec![(0.5, 0); 101],
        });
        stops_document.sections[0].paragraphs[0].controls =
            vec![generic(vec![gradient_shape], Vec::new())];
        let mut stop_budget = LayoutBudget::certification();
        stop_budget.max_gradient_stops = 100;
        assert_budget_failure(&stops_document, stop_budget);
    }

    #[test]
    fn 자동_넘침_이만_문단은_page_push_전에_중단() {
        let mut document = hwp_convert::from_markdown("");
        document.bin_streams.push(BinStream {
            name: "one-byte-image".to_string(),
            data: vec![0],
        });
        let picture = Control::Picture(Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(100),
            height: HwpUnit(100_000),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: None,
            bin_ref: BinRef::ItemRef("one-byte-image".to_string()),
            extras: Vec::new(),
        });
        let mut paragraph = document.sections[0].paragraphs[0].clone();
        paragraph.controls = vec![picture];
        document.sections[0].paragraphs = vec![paragraph; 20_000];
        assert_budget_failure(&document, LayoutBudget::certification());
    }
}

/// #254: the paragraph-level rendered-control predicate must classify a
/// bookmark (`bokm`) or hyperlink (`%hlk`) control as rendered, because both
/// are legitimately not separate page items - a bookmark is an invisible
/// marker by design and a hyperlink's text is already styled by the
/// hyperlink range pass (`shape.rs::hyperlink_ranges`). A negative control
/// (a `ctrl_id` in none of the predicate's arms) proves the counter still
/// fires for a genuinely unsupported control, so this change narrows the
/// counter rather than disabling it.
#[cfg(test)]
mod control_classification_tests {
    use super::*;
    use hwp_model::GenericControl;

    fn generic(ctrl_id: [u8; 4]) -> Control {
        Control::Generic(GenericControl {
            ctrl_id,
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    fn omitted_control_issue_present_for(ctrl_ids: &[[u8; 4]]) -> bool {
        let mut document = hwp_convert::from_markdown("x");
        document.sections[0].paragraphs[0].controls =
            ctrl_ids.iter().map(|id| generic(*id)).collect();
        let mut store = FontStore::new();
        let mut warns = RenderIssueAccumulator::new();
        let _ = layout_document(&document, &mut store, &mut warns);
        warns
            .finish()
            .issues
            .iter()
            .any(|i| i.code == RenderIssueCode::UnsupportedControlOmitted)
    }

    fn omitted_control_issue_present(ctrl_id: [u8; 4]) -> bool {
        omitted_control_issue_present_for(&[ctrl_id])
    }

    #[test]
    fn 북마크_전용_문단은_생략_보고를_내지_않는다() {
        assert!(
            !omitted_control_issue_present(*b"bokm"),
            "bookmark is an invisible marker by design; it must not be counted as omitted"
        );
    }

    #[test]
    fn 하이퍼링크_전용_문단은_생략_보고를_내지_않는다() {
        assert!(
            !omitted_control_issue_present(*b"%hlk"),
            "a hyperlink's text is already drawn and styled by the hyperlink range pass; \
             it must not be counted as omitted"
        );
    }

    /// Guards against a widened fix: a control genuinely neither drawn nor
    /// deliberately invisible must still increment the skipped-control
    /// counter and still raise `UnsupportedControlOmitted`.
    #[test]
    fn 미지원_컨트롤은_여전히_생략_보고를_낸다() {
        assert!(
            omitted_control_issue_present(*b"zzzz"),
            "a control in none of the predicate's arms must still count as omitted"
        );
    }

    /// A paragraph mixing a now-classified-as-rendered control (bookmark) with
    /// a genuinely unsupported one must still raise the issue: the narrowed
    /// classification must not mask a real omission sitting alongside it.
    #[test]
    fn 북마크와_미지원_컨트롤이_섞인_문단은_여전히_생략_보고를_낸다() {
        assert!(
            omitted_control_issue_present_for(&[*b"bokm", *b"zzzz"]),
            "a genuinely unsupported control must still be flagged even when a \
             classified-as-rendered control shares the paragraph"
        );
    }
}

#[cfg(test)]
pub(crate) mod tab_width_tests {
    use std::sync::Arc;

    use super::{
        LEADER_DASH_SCALE, align_line, cached_line_width, items_width, place_wrapped,
        trim_trailing_spaces,
    };
    use crate::display::{Item, PageList, PathCmd};
    use crate::fonts::LoadedFont;
    use crate::issues::RenderIssueAccumulator;
    use crate::shape::{Glyph, InlineItem, ShapedRun};
    use crate::tab::TabStop;

    /// Creates a font-independent dummy run whose only meaningful field is width.
    fn dummy_run(width_pt: f32) -> InlineItem {
        InlineItem::Run(ShapedRun {
            font: Arc::new(LoadedFont {
                data: Arc::new(Vec::new()),
                index: 0,
                family: String::new(),
            }),
            size_pt: 10.0,
            x_scale: 1.0,
            color: 0,
            bold: false,
            italic: false,
            underline_kind: 0,
            underline_shape: 0,
            strike: false,
            strike_shape: 0,
            emphasis: 0,
            underline_color: 0xFFFF_FFFF,
            shade_color: 0xFFFF_FFFF,
            shadow: None,
            shadow_gap: (0, 0),
            outline: false,
            emboss: false,
            engrave: false,
            border_fill_id: 0,
            glyphs: Vec::new(),
            width_pt,
            text: String::new(),
            start_wchar: 0,
            fw_space: false,
        })
    }

    /// #643 review: a FW_SPACE control is shaped from a literal space but is not an ordinary
    /// space. B12 must not move it: a line may break before it, and a trailing one keeps its
    /// advance in the alignment trim.
    fn fw_space_run_item() -> InlineItem {
        let mut item = dummy_glyph_run(" ");
        if let InlineItem::Run(run) = &mut item {
            run.fw_space = true;
        }
        item
    }

    #[test]
    fn fw_space_is_not_an_ordinary_space_for_b12() {
        // Wrap: the overflowing FW_SPACE opens the next line, as before B12.
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            vec![dummy_glyph_run("a"), fw_space_run_item()],
            0.0,
            None,
            100.0,
            15.0,
            16.0,
            false,
            &[],
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );
        let placed: Vec<(f32, f32)> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { y, run, .. } => Some((*y, run.width_pt)),
                _ => None,
            })
            .collect();
        assert_eq!(placed, [(100.0, 10.0), (116.0, 10.0)]);

        // Trim: a trailing FW_SPACE keeps its advance; an ordinary space before it is not trimmed.
        let mut items = vec![
            dummy_glyph_run("a"),
            dummy_glyph_run(" "),
            fw_space_run_item(),
        ];
        trim_trailing_spaces(&mut items);
        let widths: Vec<f32> = items
            .iter()
            .map(|i| match i {
                InlineItem::Run(r) => r.width_pt,
                _ => -1.0,
            })
            .collect();
        assert_eq!(widths, [10.0, 10.0, 10.0]);

        // An ordinary trailing space is still trimmed.
        let mut items = vec![dummy_glyph_run("a"), dummy_glyph_run(" ")];
        trim_trailing_spaces(&mut items);
        assert!(matches!(&items[1], InlineItem::Run(r) if r.width_pt == 0.0));
    }

    /// #643 review: after an overflowing space stays on the line at zero advance, a following
    /// glyph small enough to fit the freed width still opens a new line, the same as synthesis.
    /// Line limit 15: "a" (10) + space (10) overflows; "i" (4) would fit at 10 + 4 = 14.
    #[test]
    fn small_glyph_after_overflowing_space_starts_a_new_line() {
        for items in [
            vec![
                dummy_glyph_run("a"),
                dummy_glyph_run(" "),
                dummy_glyph_run_with_widths("i", &[4.0]),
            ],
            vec![dummy_glyph_run_with_widths("a i", &[10.0, 10.0, 4.0])],
        ] {
            let mut page = PageList {
                width_pt: 600.0,
                height_pt: 800.0,
                items: Vec::new(),
            };
            let mut warns = RenderIssueAccumulator::new();
            place_wrapped(
                &mut page,
                items,
                0.0,
                None,
                100.0,
                15.0,
                16.0,
                false,
                &[],
                0.0,
                &[],
                None,
                &mut warns,
                None,
            );
            let last_y = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { y, run, .. } if run.text.ends_with('i') => Some(*y),
                    _ => None,
                })
                .next();
            assert_eq!(last_y, Some(116.0));
        }
    }

    #[test]
    fn overflowing_space_keeps_both_nonbreaking_space_boundaries() {
        for items in [
            vec![dummy_glyph_run_with_widths(
                "a  ib",
                &[10.0, 10.0, 4.0, 4.0, 4.0],
            )],
            ["a", " ", " ", "i", "b"]
                .into_iter()
                .zip([10.0, 10.0, 4.0, 4.0, 4.0])
                .map(|(text, width)| dummy_glyph_run_with_widths(text, &[width]))
                .collect(),
        ] {
            let mut page = PageList {
                width_pt: 600.0,
                height_pt: 800.0,
                items: Vec::new(),
            };
            place_wrapped(
                &mut page,
                items,
                0.0,
                None,
                100.0,
                15.0,
                16.0,
                false,
                &[],
                0.0,
                &[],
                None,
                &mut RenderIssueAccumulator::new(),
                None,
            );
            let placements: Vec<_> = page
                .items
                .iter()
                .flat_map(|item| match item {
                    Item::Glyphs { y, run, .. } => run.text.chars().map(|ch| (ch, *y)).collect(),
                    _ => Vec::new(),
                })
                .collect();
            assert_eq!(
                placements,
                [
                    ('a', 100.0),
                    (' ', 100.0),
                    (' ', 100.0),
                    ('i', 100.0),
                    ('b', 116.0)
                ]
            );
        }
    }

    #[test]
    fn hangul_word_wrapping_moves_words_across_style_runs_before_splitting() {
        for (words, expected) in [
            (false, [100.0, 100.0, 116.0, 116.0]),
            (true, [100.0, 116.0, 116.0, 132.0]),
        ] {
            let items = vec![
                dummy_glyph_run_with_widths("가 ", &[10.0, 5.0]),
                dummy_glyph_run("나"),
                dummy_glyph_run("다"),
                dummy_glyph_run("라"),
            ];
            let mut page = PageList {
                width_pt: 600.0,
                height_pt: 800.0,
                items: Vec::new(),
            };
            place_wrapped(
                &mut page,
                items,
                0.0,
                None,
                100.0,
                25.0,
                16.0,
                words,
                &[],
                0.0,
                &[],
                None,
                &mut RenderIssueAccumulator::new(),
                None,
            );
            let baselines: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { y, .. } => Some(*y),
                    _ => None,
                })
                .collect();
            assert_eq!(baselines, expected);
        }
    }

    #[test]
    fn hangul_word_wrapping_keeps_the_first_indented_line_nonempty() {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        place_wrapped(
            &mut page,
            vec![dummy_glyph_run_with_widths("가나다", &[10.0, 10.0, 10.0])],
            0.0,
            None,
            100.0,
            25.0,
            16.0,
            true,
            &[],
            9.0,
            &[],
            None,
            &mut RenderIssueAccumulator::new(),
            None,
        );
        let Some(Item::Glyphs { y, run, .. }) = page.items.first() else {
            panic!("the first line must have a glyph");
        };
        assert_eq!((*y, run.text.as_str()), (100.0, "가"));
    }

    #[test]
    fn cached_line_break_alignment_uses_visible_glyph_width() {
        for (align, expected) in [(2, 177.4498), (3, 131.2449)] {
            for trailing_spaces in [false, true] {
                let run = if trailing_spaces {
                    dummy_glyph_run_with_widths("A  ", &[7.5902, 5.0, 5.0])
                } else {
                    dummy_glyph_run_with_widths("A", &[7.5902])
                };
                let expected_break_offset = if trailing_spaces { 4 } else { 2 };
                let mut items = vec![run, InlineItem::LineBreak(expected_break_offset)];
                let natural = cached_line_width(&mut items, &[], true, None);
                let shift = align_line(&mut items, align, 100.0, natural, false);
                assert!(
                    (85.04 + shift - expected).abs() < 0.0001,
                    "alignment {align}, trailing spaces {trailing_spaces}: x {}, expected {expected}",
                    85.04 + shift
                );
                assert!(matches!(
                    items.last(),
                    Some(InlineItem::LineBreak(offset)) if *offset == expected_break_offset
                ));
            }
        }
    }

    #[test]
    fn cached_line_break_trims_only_ordinary_spaces_before_the_control() {
        let mut items = vec![
            dummy_glyph_run("A"),
            fw_space_run_item(),
            dummy_glyph_run(" "),
            InlineItem::LineBreak(4),
        ];
        assert_eq!(cached_line_width(&mut items, &[], false, None), 20.0);
        assert!(matches!(&items[1], InlineItem::Run(run) if run.width_pt == 10.0));
        assert!(matches!(&items[2], InlineItem::Run(run) if run.width_pt == 0.0));
        assert!(matches!(items.last(), Some(InlineItem::LineBreak(4))));
    }

    #[test]
    fn hangul_word_wrapping_preserves_unbroken_expanded_glyph_run_text() {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        place_wrapped(
            &mut page,
            vec![dummy_glyph_run_with_widths("ก", &[10.0, 2.0])],
            0.0,
            None,
            100.0,
            50.0,
            16.0,
            true,
            &[],
            0.0,
            &[],
            None,
            &mut RenderIssueAccumulator::new(),
            None,
        );
        let [Item::Glyphs { run, .. }] = page.items.as_slice() else {
            panic!("expected one unbroken glyph run");
        };
        assert_eq!(run.text, "ก");
        assert_eq!(run.glyphs.len(), 2);
    }

    #[test]
    fn cacheless_forced_break_aligns_each_visible_line() {
        for (align, expected) in [(2, [489.06, 492.09]), (3, [287.05, 288.565])] {
            for (spaces, track_lines) in
                [(false, true), (true, true), (false, false), (true, false)]
            {
                let a = if spaces {
                    dummy_glyph_run_with_widths("AAA   ", &[7.06, 7.06, 7.06, 5.0, 5.0, 5.0])
                } else {
                    dummy_glyph_run_with_widths("AAA", &[7.06, 7.06, 7.06])
                };
                let items = vec![
                    a,
                    InlineItem::LineBreak(if spaces { 7 } else { 4 }),
                    dummy_glyph_run_with_widths("BBB", &[6.05, 6.05, 6.05]),
                ];
                let mut page = PageList {
                    width_pt: 595.28,
                    height_pt: 841.89,
                    items: Vec::new(),
                };
                let mut lines = Vec::new();
                super::place_cacheless_paragraph(
                    &mut page,
                    items,
                    85.04,
                    None,
                    100.0,
                    425.2,
                    16.0,
                    align,
                    false,
                    &[],
                    0.0,
                    0.0,
                    &[],
                    track_lines.then_some(&mut lines),
                    &mut RenderIssueAccumulator::new(),
                );
                let runs: Vec<_> = page
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs { x, run, .. } => Some((*x, run.text.trim_end())),
                        _ => None,
                    })
                    .collect();
                assert_eq!(runs.iter().map(|r| r.1).collect::<Vec<_>>(), ["AAA", "BBB"]);
                for ((x, _), expected) in runs.into_iter().zip(expected) {
                    assert!((x - expected).abs() < 0.001, "x={x}, expected {expected}");
                }
                if track_lines {
                    assert_eq!(
                        lines
                            .iter()
                            .map(|line| (line.start, line.baseline))
                            .collect::<Vec<_>>(),
                        [(0, 100.0), (1, 116.0)]
                    );
                }
            }
        }
    }

    #[test]
    fn cacheless_forced_break_keeps_soft_wraps_and_empty_lines() {
        let mut page = PageList {
            width_pt: 100.0,
            height_pt: 200.0,
            items: Vec::new(),
        };
        let mut lines = Vec::new();
        let last_y = super::place_cacheless_paragraph(
            &mut page,
            vec![
                dummy_glyph_run_with_widths("ABCDE", &[7.0; 5]),
                InlineItem::LineBreak(6),
                InlineItem::LineBreak(7),
                dummy_glyph_run_with_widths("Z", &[5.0]),
            ],
            10.0,
            None,
            100.0,
            18.0,
            16.0,
            2,
            false,
            &[],
            0.0,
            0.0,
            &[],
            Some(&mut lines),
            &mut RenderIssueAccumulator::new(),
        );
        let runs: Vec<_> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, run, .. } => Some((run.text.as_str(), *x)),
                _ => None,
            })
            .collect();
        assert_eq!(runs, [("AB", 14.0), ("CD", 14.0), ("E", 21.0), ("Z", 23.0)]);
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.start, line.baseline))
                .collect::<Vec<_>>(),
            [(0, 100.0), (1, 116.0), (2, 132.0), (3, 148.0), (3, 164.0)]
        );
        assert_eq!(last_y, 164.0);
    }

    #[test]
    fn cacheless_forced_break_uses_first_and_rest_indents() {
        let mut page = PageList {
            width_pt: 100.0,
            height_pt: 200.0,
            items: Vec::new(),
        };
        super::place_cacheless_paragraph(
            &mut page,
            vec![
                dummy_glyph_run_with_widths("ABCDE", &[8.0; 5]),
                InlineItem::LineBreak(6),
                dummy_glyph_run_with_widths("FGHI", &[8.0; 4]),
            ],
            10.0,
            None,
            100.0,
            30.0,
            16.0,
            2,
            false,
            &[],
            12.0,
            6.0,
            &[],
            None,
            &mut RenderIssueAccumulator::new(),
        );
        let runs: Vec<_> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, run, .. } => Some((run.text.as_str(), *x)),
                _ => None,
            })
            .collect();
        assert_eq!(
            runs,
            [("AB", 24.0), ("CDE", 16.0), ("FGH", 16.0), ("I", 32.0)]
        );
    }

    #[test]
    fn cacheless_forced_break_ignores_ordinary_but_not_fixed_trailing_space_on_soft_wrap() {
        for (items, available, word_wrap, expected) in [
            (
                vec![
                    dummy_glyph_run_with_widths("가 ", &[10.0, 5.0]),
                    dummy_glyph_run_with_widths("나다", &[10.0, 10.0]),
                ],
                33.0,
                true,
                33.0,
            ),
            (
                vec![
                    dummy_glyph_run("A"),
                    fw_space_run_item(),
                    dummy_glyph_run_with_widths("B", &[20.0]),
                ],
                30.0,
                false,
                20.0,
            ),
        ] {
            let mut page = PageList {
                width_pt: 100.0,
                height_pt: 200.0,
                items: Vec::new(),
            };
            let mut items = items;
            items.push(InlineItem::LineBreak(5));
            items.push(dummy_glyph_run("Z"));
            super::place_cacheless_paragraph(
                &mut page,
                items,
                10.0,
                None,
                100.0,
                available,
                16.0,
                2,
                word_wrap,
                &[],
                0.0,
                0.0,
                &[],
                None,
                &mut RenderIssueAccumulator::new(),
            );
            let Some(Item::Glyphs { x, .. }) = page.items.first() else {
                panic!("expected a painted first line");
            };
            assert_eq!(*x, expected, "word_wrap={word_wrap}");
        }
    }

    /// #668: a soft-wrapped right-aligned paragraph with no forced break aligns every visual
    /// line to the right edge by its visible width; the ordinary space before each soft wrap is
    /// not part of that width (B12). Line breaking and line indexes are unchanged.
    #[test]
    fn cacheless_soft_wrapped_right_paragraph_aligns_each_line() {
        let mut page = PageList {
            width_pt: 200.0,
            height_pt: 200.0,
            items: Vec::new(),
        };
        let mut lines = Vec::new();
        // "AAA BB CCC" with 10 pt glyphs and 5 pt spaces in a 40 pt line. Latin text wraps by
        // glyph here, so the lines are "AAA " | "BB C" | "CC".
        let last_y = super::place_cacheless_paragraph(
            &mut page,
            vec![
                dummy_glyph_run_with_widths("AAA ", &[10.0, 10.0, 10.0, 5.0]),
                dummy_glyph_run_with_widths("BB ", &[10.0, 10.0, 5.0]),
                dummy_glyph_run_with_widths("CCC", &[10.0, 10.0, 10.0]),
            ],
            10.0,
            None,
            100.0,
            40.0,
            16.0,
            2,
            false,
            &[],
            0.0,
            0.0,
            &[],
            Some(&mut lines),
            &mut RenderIssueAccumulator::new(),
        );
        let runs: Vec<_> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, y, run, .. } => Some((run.text.trim_end(), *x, *y)),
                _ => None,
            })
            .collect();
        // Right edge 50, each line by its visible width: AAA (30, its trailing space excluded)
        // at 20; "BB C" (35) from 15, so C ends on the edge at 40; CC (20) at 30.
        assert_eq!(
            runs,
            [
                ("AAA", 20.0, 100.0),
                ("BB", 15.0, 116.0),
                ("C", 40.0, 116.0),
                ("CC", 30.0, 132.0)
            ]
        );
        // Line 2 holds two items (BB and the C split off the next run), so line 3 starts at 3.
        assert_eq!(
            lines
                .iter()
                .map(|line| (line.start, line.baseline))
                .collect::<Vec<_>>(),
            [(0, 100.0), (1, 116.0), (3, 132.0)]
        );
        assert_eq!(last_y, 132.0);
    }

    #[test]
    fn cacheless_right_paragraph_wraps_at_its_indented_width() {
        // Natural width 45 fits `available` 50, but not the 30 pt first line a 20 pt
        // first-line indent leaves. The old one-line special case dropped the indent and kept
        // AA and BB on one line; it now wraps where synthesis and left alignment wrap (B13, B17).
        let mut page = PageList {
            width_pt: 200.0,
            height_pt: 200.0,
            items: Vec::new(),
        };
        super::place_cacheless_paragraph(
            &mut page,
            vec![
                dummy_glyph_run_with_widths("AA ", &[10.0, 10.0, 5.0]),
                dummy_glyph_run_with_widths("BB", &[10.0, 10.0]),
            ],
            10.0,
            None,
            100.0,
            50.0,
            16.0,
            2,
            false,
            &[],
            20.0,
            0.0,
            &[],
            None,
            &mut RenderIssueAccumulator::new(),
        );
        let runs: Vec<_> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, y, run } => Some((run.text.trim_end(), *x, *y)),
                _ => None,
            })
            .collect();
        // Right edge 60 on both lines; the old placement drew AA at 15 and BB at 40, both on y 100.
        assert_eq!(runs, [("AA", 40.0, 100.0), ("BB", 40.0, 116.0)]);
    }

    /// #668 review: an ordinary space that fits before a soft wrap is dropped from the aligned
    /// width (B12), so after the right shift its underline must not run past the right edge.
    #[test]
    fn cacheless_soft_wrapped_right_line_decoration_stops_at_the_edge() {
        let underlined = |text: &str, widths: &[f32]| {
            let mut item = dummy_glyph_run_with_widths(text, widths);
            if let InlineItem::Run(run) = &mut item {
                run.underline_kind = 1;
            }
            item
        };
        let mut page = PageList {
            width_pt: 200.0,
            height_pt: 200.0,
            items: Vec::new(),
        };
        super::place_cacheless_paragraph(
            &mut page,
            vec![
                underlined("AAA ", &[10.0, 10.0, 10.0, 5.0]),
                underlined("BB ", &[10.0, 10.0, 5.0]),
                underlined("CCC", &[10.0, 10.0, 10.0]),
            ],
            10.0,
            None,
            100.0,
            40.0,
            16.0,
            2,
            false,
            &[],
            0.0,
            0.0,
            &[],
            None,
            &mut RenderIssueAccumulator::new(),
        );
        let mut glyph_ends = Vec::new();
        let mut decor_end = f32::MIN;
        for item in &page.items {
            match item {
                Item::Glyphs { x, run, .. } => glyph_ends.push(x + run.width_pt),
                Item::Path { commands, .. } => {
                    for c in commands {
                        if let PathCmd::LineTo(x, _) | PathCmd::MoveTo(x, _) = c {
                            decor_end = decor_end.max(*x);
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(decor_end > 0.0, "underlines drawn");
        assert!(decor_end <= 50.0, "underline ends at {decor_end}, edge 50");
        assert!(
            glyph_ends.iter().all(|end| *end <= 50.0),
            "run ends {glyph_ends:?}, edge 50"
        );
    }

    /// #668 review: one glyph wider than the indented first line but narrower than the line
    /// stays on the first baseline for every alignment. The first-line indent alone is not
    /// content, so it must not open a blank first line (synthesis keeps it on line 1 too).
    #[test]
    fn cacheless_overlong_first_glyph_keeps_the_first_line() {
        // left 10, available 50, first indent 20: the indented first line is 30 wide. The
        // glyph overflows it, so the per-line shift is clamped at 0 (#662) and every alignment
        // starts it at the indent; the assertion that matters is one line on the first baseline.
        for (align, x) in [(0u8, 30.0f32), (2, 30.0), (3, 30.0)] {
            let mut page = PageList {
                width_pt: 200.0,
                height_pt: 200.0,
                items: Vec::new(),
            };
            super::place_cacheless_paragraph(
                &mut page,
                vec![dummy_glyph_run_with_widths("W", &[40.0])],
                10.0,
                None,
                100.0,
                50.0,
                16.0,
                align,
                false,
                &[],
                20.0,
                0.0,
                &[],
                None,
                &mut RenderIssueAccumulator::new(),
            );
            let runs: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { x, y, run } => Some((run.text.clone(), *x, *y)),
                    _ => None,
                })
                .collect();
            assert_eq!(runs, [("W".to_string(), x, 100.0)], "align={align}");
        }
    }

    /// #668: a soft-wrapped centered paragraph centers each visual line within its own
    /// indented line: a first-line indent narrows only line 1, a hanging indent only the later
    /// lines, and the right edge stays at the paragraph's right margin.
    #[test]
    fn cacheless_soft_wrapped_center_paragraph_centers_each_indented_line() {
        // (first_indent, rest_indent) as `line_indents` gives them: +12 first line, -12 hanging.
        for (first, rest, expected) in [
            // Line 1 box [22, 60] (width 38): AA (visible 20) at 31; line 2 [10, 60]: B (30) at 20.
            (12.0, 0.0, [("AA", 31.0), ("B", 20.0)]),
            // Line 1 box [10, 60]: AA at 25; line 2 [22, 60]: B at 26.
            (0.0, 12.0, [("AA", 25.0), ("B", 26.0)]),
        ] {
            let mut page = PageList {
                width_pt: 200.0,
                height_pt: 200.0,
                items: Vec::new(),
            };
            super::place_cacheless_paragraph(
                &mut page,
                vec![
                    dummy_glyph_run_with_widths("AA ", &[10.0, 10.0, 5.0]),
                    // One 30 pt glyph, so glyph wrapping cannot split it.
                    dummy_glyph_run_with_widths("B", &[30.0]),
                ],
                10.0,
                None,
                100.0,
                50.0,
                16.0,
                3,
                false,
                &[],
                first,
                rest,
                &[],
                None,
                &mut RenderIssueAccumulator::new(),
            );
            let runs: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { x, run, .. } => Some((run.text.trim_end(), *x)),
                    _ => None,
                })
                .collect();
            assert_eq!(runs, expected, "first={first} rest={rest}");
        }
    }

    fn dummy_glyph_run(text: &str) -> InlineItem {
        let mut item = dummy_run(10.0);
        let InlineItem::Run(run) = &mut item else {
            unreachable!();
        };
        run.text = text.to_string();
        run.glyphs.push(Glyph {
            id: 1,
            x_advance: 10.0,
            x_offset: 0.0,
            y_offset: 0.0,
        });
        item
    }

    /// A dummy run with one glyph per entry of
    /// `glyph_widths` as its `x_advance` — for tests that need to know exactly where a
    /// specific character (e.g. a decimal separator) starts. Font data stays empty so
    /// `glyph_source_sequences`'s rustybuzz path fails closed to its byte-count fallback,
    /// keeping the character-to-glyph mapping font-independent (see `distribute_source`).
    pub(crate) fn dummy_glyph_run_with_widths(text: &str, glyph_widths: &[f32]) -> InlineItem {
        let mut item = dummy_run(glyph_widths.iter().sum());
        let InlineItem::Run(run) = &mut item else {
            unreachable!();
        };
        run.text = text.to_string();
        run.glyphs = glyph_widths
            .iter()
            .map(|&x_advance| Glyph {
                id: 1,
                x_advance,
                x_offset: 0.0,
                y_offset: 0.0,
            })
            .collect();
        item
    }

    /// Places `items` at `x0 = 0.0`, `tabs`, and returns the x of each placed `Item::Glyphs`
    /// entry in order, plus the page for further (e.g. leader-path) inspection.
    fn place_at_origin(items: Vec<InlineItem>, tabs: &[TabStop]) -> (Vec<f32>, PageList) {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            items,
            0.0,
            None,
            100.0,
            f32::INFINITY,
            16.0,
            false,
            tabs,
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );
        let xs = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Glyphs { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        (xs, page)
    }

    /// Explicit tab stops must advance to the same x position in width
    /// estimation and final placement.
    #[test]
    fn explicit_tab_stops_match_width_estimation_and_placement() {
        let tabs = [TabStop {
            pos_pt: 150.0,
            kind: 0,
            fill: 0,
            auto: false,
        }];
        let make_items = || vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];

        // Width estimate: 10 + tab to 150 + 20 = 170.
        let natural = items_width(&make_items(), &tabs, None);
        assert!((natural - 170.0).abs() < 0.01, "natural={natural}");

        // Placement uses the same explicit stop at x=150.
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            make_items(),
            0.0,
            None,
            100.0,
            f32::INFINITY,
            16.0,
            false,
            &tabs,
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );
        let xs: Vec<f32> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Glyphs { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(xs.len(), 2);
        assert!((xs[1] - 150.0).abs() < 0.01, "x after tab={}", xs[1]);
        // The estimated and placed positions after the tab match exactly.
        assert!((xs[1] - (natural - 20.0)).abs() < 0.01);

        // Measured from the column edge (#898): a 20 pt left margin and a 20 pt first-line
        // indent put this line's start 40 pt past the edge, so the stop sits 110 pt from the
        // line start. Both sides read the stop from the same origin and still agree.
        let natural_inset = items_width(&make_items(), &tabs, Some(20.0));
        assert!(
            (natural_inset - 150.0).abs() < 0.01,
            "natural={natural_inset}"
        );
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            make_items(),
            20.0,
            Some(0.0),
            100.0,
            f32::INFINITY,
            16.0,
            false,
            &tabs,
            20.0,
            &[],
            None,
            &mut warns,
            None,
        );
        let xs: Vec<f32> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Glyphs { x, .. } => Some(*x),
                _ => None,
            })
            .collect();
        assert_eq!(xs.len(), 2);
        // The frame is the line's own start, 40 pt (a 20 pt edge plus a 20 pt indent), and the
        // left stop is placed from the column edge: 110 pt from that start lands on 150 pt.
        assert!((xs[1] - 150.0).abs() < 0.01, "x after tab={}", xs[1]);
        assert!((xs[1] - 20.0 - (natural_inset - 20.0)).abs() < 0.01);

        // With no explicit stop, retain the existing 40 pt fallback interval.
        let natural_default = items_width(&make_items(), &[], None);
        assert!((natural_default - (40.0 + 20.0)).abs() < 0.01);
    }

    /// One stored line that holds a forced break: `a<TAB>b<LINE_BREAK><TAB>c`, in a left-aligned
    /// paragraph with a 40 pt left margin and a LEFT stop 200 pt from the column edge. The first
    /// line's tab is measured from the column edge, 160 pt from that line's start; the line after
    /// the break starts on its own origin, so the same declared stop is 200 pt from it. The
    /// estimate has to clear the inset at the break, or the two disagree for this segment.
    #[test]
    fn items_width_clears_the_line_inset_at_a_forced_break() {
        let tabs = [TabStop {
            pos_pt: 200.0,
            kind: 0,
            fill: 0,
            auto: false,
        }];
        let first_line = || vec![dummy_run(10.0), InlineItem::Tab, dummy_run(10.0)];
        let second_line = || vec![InlineItem::Tab, dummy_run(10.0)];
        let forced = || {
            let mut items = first_line();
            items.push(InlineItem::LineBreak(4));
            items.extend(second_line());
            items
        };

        // The first line, before the break: 10 + (200 - 40) + 10.
        let measured = items_width(&first_line(), &tabs, Some(40.0));
        assert!((measured - 170.0).abs() < 0.01, "first line={measured}");
        // The same tab with no inset, as on a line that keeps its own origin: 200 + 10.
        let alone = items_width(&second_line(), &tabs, None);
        assert!((alone - 210.0).abs() < 0.01, "second line alone={alone}");

        // The whole stored segment must end where its last line ends when measured on its own.
        let whole = items_width(&forced(), &tabs, Some(40.0));
        assert!(
            (whole - alone).abs() < 0.01,
            "a stored line whose forced break starts another line must estimate that line from \
             its own origin: the segment measures {whole} pt, its second line alone {alone} pt. \
             An inset kept past the break reads the declared stop 160 pt from the second line's \
             start instead of 200 pt, which is the first line's {measured} pt frame."
        );

        // The cached draw measures the same segment through this caller, which leaves a mid-line
        // break in place, so the clearing must survive it too.
        let cached = cached_line_width(&mut forced(), &tabs, false, Some(40.0));
        assert!(
            (cached - alone).abs() < 0.01,
            "the cached line's width is {cached} pt for a segment whose second line alone \
             measures {alone} pt"
        );
    }

    #[test]
    fn grouped_space_suppresses_adjacent_wraps_across_runs() {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            vec![
                dummy_glyph_run("a"),
                dummy_glyph_run("\u{00a0}"),
                dummy_glyph_run("b"),
            ],
            0.0,
            None,
            100.0,
            15.0,
            16.0,
            false,
            &[],
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );

        let baselines: Vec<f32> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { y, .. } => Some(*y),
                _ => None,
            })
            .collect();
        assert_eq!(baselines, [100.0, 100.0, 100.0]);
    }

    /// #643: a space that overflows the line stays at its end. Before the fix it opened the
    /// next line, so `b` landed on a third line instead of the second.
    #[test]
    fn overflowing_space_stays_at_line_end() {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            vec![
                dummy_glyph_run("a"),
                dummy_glyph_run(" "),
                dummy_glyph_run("b"),
            ],
            0.0,
            None,
            100.0,
            15.0,
            16.0,
            false,
            &[],
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );

        let baselines: Vec<f32> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { y, .. } => Some(*y),
                _ => None,
            })
            .collect();
        assert_eq!(baselines, [100.0, 100.0, 116.0]);
        // The space keeps no advance on the outgoing line, so its decoration ends at the edge.
        let ends: Vec<f32> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, run, .. } => Some(x + run.width_pt),
                _ => None,
            })
            .collect();
        assert_eq!(ends, [10.0, 10.0, 10.0]);
    }

    /// #643: the same with the space inside a run. The outgoing piece carries the space at zero
    /// advance, so it ends at the limit, not past it.
    #[test]
    fn overflowing_space_inside_a_run_has_no_advance() {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            vec![dummy_glyph_run_with_widths("a b", &[10.0, 10.0, 10.0])],
            0.0,
            None,
            100.0,
            15.0,
            16.0,
            false,
            &[],
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );
        let placed: Vec<(f32, f32, String)> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { x, y, run, .. } => Some((*y, x + run.width_pt, run.text.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            placed,
            [
                (100.0, 10.0, "a ".to_string()),
                (116.0, 10.0, "b".to_string())
            ]
        );
    }

    /// A tab landing on a leadered stop emits exactly one dashed `Item::Path` between the
    /// pre-tab and post-tab x positions at the run baseline. The leader style code passes
    /// through `hwp5_line_style` before `dash_pattern` (fill=2 is HWPX DASH, which
    /// `hwp5_line_style` maps to dash_pattern style 1).
    #[test]
    fn leadered_tab_emits_a_dashed_path_between_the_two_x_positions() {
        let tabs = [TabStop {
            pos_pt: 150.0,
            kind: 0,
            fill: 2,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];

        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            items,
            0.0,
            None,
            100.0,
            f32::INFINITY,
            16.0,
            false,
            &tabs,
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );

        let paths: Vec<(Vec<PathCmd>, f32, Vec<f32>)> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Path {
                    commands,
                    stroke: Some(stroke),
                    ..
                } => Some((commands.clone(), stroke.width, stroke.dash.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(
            paths.len(),
            1,
            "expected exactly one leader path: {paths:?}"
        );
        let (commands, width, dash) = &paths[0];
        match commands.as_slice() {
            [PathCmd::MoveTo(x0, _), PathCmd::LineTo(x1, _)] => {
                assert!((x0 - 10.0).abs() < 0.01, "pre-tab x={x0}");
                assert!((x1 - 150.0).abs() < 0.01, "post-tab x={x1}");
            }
            other => panic!("unexpected leader path commands: {other:?}"),
        }
        assert!((width - 0.5).abs() < 0.01);
        // The mark stays a 0.5pt stroke, but the pattern is scaled by
        // LEADER_DASH_SCALE (leader pitch is typographic, not stroke-proportional):
        // hwp5_line_style(2) = 1 (dash) -> dash_pattern(1, 1.04) = [3.12, 2.08].
        assert_eq!(dash.len(), 2);
        assert!(
            (dash[0] - 3.0 * LEADER_DASH_SCALE).abs() < 0.001,
            "on={dash:?}"
        );
        assert!(
            (dash[1] - 2.0 * LEADER_DASH_SCALE).abs() < 0.001,
            "off={dash:?}"
        );
    }

    /// A tab landing on a stop with fill=0 (NONE) emits no `Item::Path` at all.
    #[test]
    fn tab_with_no_leader_emits_no_path() {
        let tabs = [TabStop {
            pos_pt: 150.0,
            kind: 0,
            fill: 0,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];

        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        place_wrapped(
            &mut page,
            items,
            0.0,
            None,
            100.0,
            f32::INFINITY,
            16.0,
            false,
            &tabs,
            0.0,
            &[],
            None,
            &mut warns,
            None,
        );

        let path_count = page
            .items
            .iter()
            .filter(|it| matches!(it, Item::Path { .. }))
            .count();
        assert_eq!(path_count, 0, "an unleadered tab must emit no path");
    }

    /// A right tab (kind 1) ends the following segment at the stop rather than starting
    /// there. The leader (fill != 0) spans from the pre-tab x to where the text actually
    /// begins — not to the raw stop position.
    #[test]
    fn right_tab_ends_the_segment_at_the_stop() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 1,
            fill: 1,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];
        let (xs, page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        assert!((xs[1] - 80.0).abs() < 0.01, "segment start={}", xs[1]);

        let leaders: Vec<(f32, f32)> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Path { commands, .. } => match commands.as_slice() {
                    [PathCmd::MoveTo(x0, _), PathCmd::LineTo(x1, _)] => Some((*x0, *x1)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(leaders.len(), 1, "expected one leader path: {leaders:?}");
        assert!(
            (leaders[0].0 - 10.0).abs() < 0.01,
            "leader start={:?}",
            leaders[0]
        );
        assert!(
            (leaders[0].1 - 80.0).abs() < 0.01,
            "leader must stop where the text begins (80.0), not at the stop (100.0): {:?}",
            leaders[0]
        );
    }

    /// A center tab (kind 2) centers the following segment on the stop, so it can extend
    /// past the stop on the right just as far as it starts before it on the left.
    #[test]
    fn center_tab_centers_the_segment_on_the_stop() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 2,
            fill: 0,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];
        let (xs, _page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        assert!((xs[1] - 90.0).abs() < 0.01, "segment start={}", xs[1]);
    }

    /// A decimal tab (kind 3) aligns the segment so its first decimal separator sits on the
    /// stop, not the segment's start or end.
    #[test]
    fn decimal_tab_aligns_the_separator_on_the_stop() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 3,
            fill: 0,
            auto: false,
        }];
        let items = vec![
            dummy_run(10.0),
            InlineItem::Tab,
            dummy_glyph_run_with_widths("12.5", &[5.0, 5.0, 5.0, 5.0]),
        ];
        let (xs, _page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        // The "." is the third character (glyph index 2); 5.0 + 5.0 = 10.0 of width precedes
        // it, so the segment must start at 100.0 - 10.0 = 90.0 for the "." to land at 100.0.
        assert!((xs[1] - 90.0).abs() < 0.01, "segment start={}", xs[1]);
        assert!(
            (xs[1] + 10.0 - 100.0).abs() < 0.01,
            "the '.' glyph must sit on the stop"
        );
    }

    /// A decimal tab whose segment carries no decimal separator behaves exactly like a right
    /// tab — the whole segment ends at the stop.
    #[test]
    fn decimal_tab_without_a_separator_behaves_as_right_tab() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 3,
            fill: 0,
            auto: false,
        }];
        let items = vec![
            dummy_run(10.0),
            InlineItem::Tab,
            dummy_glyph_run_with_widths("125", &[5.0, 5.0, 5.0]),
        ];
        let (xs, _page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        assert!((xs[1] - 85.0).abs() < 0.01, "segment start={}", xs[1]);
    }

    /// A left tab (kind 0) places the following segment starting at the stop, exactly as it
    /// did before kind-aware placement existed.
    #[test]
    fn left_tab_placement_is_unchanged() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 0,
            fill: 0,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(20.0)];
        let (xs, _page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        assert!((xs[1] - 100.0).abs() < 0.01, "segment start={}", xs[1]);
    }

    /// A segment wider than the distance back to the stop cannot push text to a negative x
    /// or behind the paragraph's left edge (T-1-08) — it falls back to the current x.
    #[test]
    fn oversized_segment_does_not_move_text_left_of_the_current_x() {
        let tabs = [TabStop {
            pos_pt: 100.0,
            kind: 1,
            fill: 0,
            auto: false,
        }];
        let items = vec![dummy_run(10.0), InlineItem::Tab, dummy_run(200.0)];
        let (xs, _page) = place_at_origin(items, &tabs);

        assert_eq!(xs.len(), 2);
        assert!(
            (xs[1] - 10.0).abs() < 0.01,
            "oversized segment must stay at the current x, got {}",
            xs[1]
        );
        assert!(xs[1] >= 0.0);
    }
}

#[cfg(test)]
mod decor_tests {
    use std::sync::Arc;

    use hwp_model::{BorderFill, BorderLine};

    use super::{push_run, wave_commands};
    use crate::display::{Fill, Item, PageList, PathCmd};
    use crate::fonts::LoadedFont;
    use crate::issues::RenderIssueAccumulator;
    use crate::shape::{Glyph, ShapedRun};

    /// Builds a synthetic 10pt run with `adv_count` glyphs of 10pt advance.
    fn dummy_run(text: &str, adv_count: usize) -> ShapedRun {
        let glyphs: Vec<Glyph> = (0..adv_count)
            .map(|_| Glyph {
                id: 0,
                x_advance: 10.0,
                x_offset: 0.0,
                y_offset: 0.0,
            })
            .collect();
        ShapedRun {
            font: Arc::new(LoadedFont {
                data: Arc::new(Vec::new()),
                index: 0,
                family: String::new(),
            }),
            size_pt: 10.0,
            x_scale: 1.0,
            color: 0,
            bold: false,
            italic: false,
            underline_kind: 0,
            underline_shape: 0,
            strike: false,
            strike_shape: 0,
            emphasis: 0,
            underline_color: 0xFFFF_FFFF,
            shade_color: 0xFFFF_FFFF,
            shadow: None,
            shadow_gap: (0, 0),
            outline: false,
            emboss: false,
            engrave: false,
            border_fill_id: 0,
            width_pt: glyphs.iter().map(|g| g.x_advance).sum(),
            glyphs,
            text: text.to_string(),
            start_wchar: 0,
            fw_space: false,
        }
    }

    fn place(run: ShapedRun, border_fills: &[BorderFill]) -> PageList {
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warns = RenderIssueAccumulator::new();
        push_run(&mut page, 100.0, 200.0, run, border_fills, &mut warns);
        page
    }

    /// Summarizes path start y, dash presence, and stroke width.
    fn path_summary(page: &PageList) -> Vec<(f32, bool, f32)> {
        page.items
            .iter()
            .filter_map(|it| match it {
                Item::Path {
                    commands,
                    stroke: Some(st),
                    ..
                } => match commands[0] {
                    PathCmd::MoveTo(_, y) => Some((y, !st.dash.is_empty(), st.width)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn emits_underlines_below_and_above() {
        // Kind 1: below at y + 0.10em = 201.
        let mut run = dummy_run("가", 1);
        run.underline_kind = 1;
        let page = place(run, &[]);
        let paths = path_summary(&page);
        assert_eq!(paths.len(), 1);
        assert!(
            (paths[0].0 - 201.0).abs() < 0.01,
            "lower underline y: {paths:?}"
        );
        assert!(!paths[0].1, "default is solid");
        assert!((paths[0].2 - 0.5).abs() < 0.01, "width is 0.05em");

        // Kind 3: above at the provisional ascent y - 0.80em = 192.
        let mut run = dummy_run("가", 1);
        run.underline_kind = 3;
        let page = place(run, &[]);
        let paths = path_summary(&page);
        assert_eq!(paths.len(), 1);
        assert!(
            (paths[0].0 - 192.0).abs() < 0.01,
            "upper underline y: {paths:?}"
        );

        // An explicit underline color overrides the text color.
        let mut run = dummy_run("가", 1);
        run.underline_kind = 1;
        run.color = 0x0000_00FF;
        run.underline_color = 0x00FF_0000;
        let page = place(run, &[]);
        let color = page.items.iter().find_map(|it| match it {
            Item::Path {
                stroke: Some(st), ..
            } => Some(st.color),
            _ => None,
        });
        assert_eq!(color, Some(0x00FF_0000));
    }

    #[test]
    fn emits_dashed_and_wave_underlines() {
        // Shape 1 (Dash): pattern [3u, 2u], with u=0.5.
        let mut run = dummy_run("가", 1);
        run.underline_kind = 1;
        run.underline_shape = 1;
        let page = place(run, &[]);
        let dash = page.items.iter().find_map(|it| match it {
            Item::Path {
                stroke: Some(st), ..
            } => Some(st.dash.clone()),
            _ => None,
        });
        assert_eq!(dash, Some(vec![1.5, 1.0]));

        // Shape 11 (Wave): one cubic path.
        let mut run = dummy_run("가", 1);
        run.underline_kind = 1;
        run.underline_shape = 11;
        let page = place(run, &[]);
        let wave_count = page
            .items
            .iter()
            .filter(|it| {
                matches!(it, Item::Path { commands, .. } if commands.iter().any(|c| matches!(c, PathCmd::CubicTo(..))))
            })
            .count();
        assert_eq!(wave_count, 1, "one wave path");

        // Shape 12 (DoubleWave): two paths separated by 2.5 widths (1.25pt).
        let mut run = dummy_run("가", 1);
        run.underline_kind = 1;
        run.underline_shape = 12;
        let page = place(run, &[]);
        let ys = path_summary(&page);
        assert_eq!(ys.len(), 2);
        assert!(
            (ys[1].0 - ys[0].0 - 1.25).abs() < 0.01,
            "double-wave spacing: {ys:?}"
        );
    }

    #[test]
    fn emits_strike_shape_at_expected_position() {
        // Double (7): two strokes at +/-0.15pt around y - 0.25em.
        let mut run = dummy_run("가", 1);
        run.strike = true;
        run.strike_shape = 7;
        let page = place(run, &[]);
        let ys = path_summary(&page);
        assert_eq!(ys.len(), 2);
        assert!((ys[0].0 - 197.35).abs() < 0.01, "first stroke: {ys:?}");
        assert!((ys[1].0 - 197.65).abs() < 0.01, "second stroke: {ys:?}");
    }

    #[test]
    fn emits_emphasis_marks_per_nonblank_glyph() {
        // Three glyphs for a syllable-space-syllable sequence produce two marks because whitespace is skipped.
        let mut run = dummy_run("가 나", 3);
        run.emphasis = 1; // DOT_ABOVE
        let page = place(run, &[]);
        let dots: Vec<(f32, f32)> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Path {
                    commands,
                    fill: Some(Fill::Solid(_)),
                    ..
                } => match commands[0] {
                    PathCmd::MoveTo(x, y) => Some((x, y)),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(dots.len(), 2, "one mark per nonblank glyph: {dots:?}");
        // Radius is 0.05em and the center is 0.95em above the baseline.
        assert!((dots[0].0 - 105.5).abs() < 0.01, "first mark: {dots:?}");
        assert!(
            (dots[1].0 - 125.5).abs() < 0.01,
            "third-glyph mark: {dots:?}"
        );
        assert!(
            (dots[0].1 - 190.5).abs() < 0.01,
            "upper emphasis height: {dots:?}"
        );

        // DOT_BELOW (12): y + 0.30em = 203.
        let mut run = dummy_run("가", 1);
        run.emphasis = 12;
        let page = place(run, &[]);
        let below: Vec<f32> = page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Path {
                    commands,
                    fill: Some(Fill::Solid(_)),
                    ..
                } => match commands[0] {
                    PathCmd::MoveTo(_, y) => Some(y),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(below.len(), 1);
        assert!(
            (below[0] - 203.0).abs() < 0.01,
            "DOT_BELOW height: {below:?}"
        );

        // COLON (6): two dots per glyph.
        let mut run = dummy_run("가나", 2);
        run.emphasis = 6;
        let page = place(run, &[]);
        let filled = page
            .items
            .iter()
            .filter(|it| matches!(it, Item::Path { fill: Some(_), .. }))
            .count();
        assert_eq!(filled, 4, "COLON has two dots per glyph");
    }

    #[test]
    fn character_background_precedes_glyphs() {
        let bf = BorderFill {
            bg_color: Some(0x0000_00FF),
            sides: [BorderLine {
                line_type: 1,
                width: 0,
                color: 0,
            }; 4],
            ..BorderFill::default()
        };
        let mut run = dummy_run("가", 1);
        run.border_fill_id = 1; // One-based reference.
        let page = place(run, std::slice::from_ref(&bf));

        // Order: background rectangle, glyphs, then border path.
        assert!(
            matches!(page.items[0], Item::Rect { fill, .. } if fill == 0x0000_00FF),
            "first item is the background rectangle: {:?}",
            std::mem::discriminant(&page.items[0])
        );
        assert!(
            matches!(page.items[1], Item::Glyphs { .. }),
            "second item contains glyphs"
        );
        // Four identical solid sides form one closed path after the glyphs.
        let border = page.items.iter().skip(2).find_map(|it| match it {
            Item::Path { commands, .. } => Some(commands),
            _ => None,
        });
        let cmds = border.expect("border path");
        assert!(matches!(cmds.last(), Some(PathCmd::Close)));
        // Provisional box metrics span y - 0.80em through y + 0.25em.
        let (top, bottom) = match page.items[0] {
            Item::Rect { y, h, .. } => (y, y + h),
            _ => unreachable!(),
        };
        assert!((top - 192.0).abs() < 0.01 && (bottom - 202.5).abs() < 0.01);

        // An out-of-range border fill reference does not emit a background.
        let mut run = dummy_run("가", 1);
        run.border_fill_id = 9;
        let page = place(run, std::slice::from_ref(&bf));
        assert!(
            !page.items.iter().any(|it| matches!(it, Item::Rect { .. })),
            "out-of-range reference has no background"
        );
    }

    #[test]
    fn builds_wave_path() {
        // half_len=2 and amp=1 use k=1/0.75 and return to the baseline.
        let cmds = wave_commands(0.0, 10.0, 8.0, 2.0, 1.0);
        assert!(matches!(cmds[0], PathCmd::MoveTo(0.0, 10.0)));
        assert_eq!(cmds.len(), 5, "four half-waves plus MoveTo");
        let k = 1.0 / 0.75;
        match cmds[1] {
            PathCmd::CubicTo(c1x, c1y, c2x, c2y, ex, ey) => {
                assert!((c1x - 1.0).abs() < 0.01 && (c1y - (10.0 - k)).abs() < 0.01);
                assert!((c2x - 1.0).abs() < 0.01 && (c2y - (10.0 - k)).abs() < 0.01);
                assert!((ex - 2.0).abs() < 0.01 && (ey - 10.0).abs() < 0.01);
            }
            _ => panic!("CubicTo"),
        }
        // The next half-wave bends downward.
        match cmds[2] {
            PathCmd::CubicTo(_, c1y, ..) => assert!((c1y - (10.0 + k)).abs() < 0.01),
            _ => panic!("CubicTo"),
        }
    }

    #[test]
    fn reserves_all_run_items_before_emission() {
        let mut run = dummy_run("가", 1);
        run.emphasis = 6; // Glyphs plus two COLON paths require three items.
        let mut page = PageList {
            width_pt: 600.0,
            height_pt: 800.0,
            items: Vec::new(),
        };
        let mut warnings = RenderIssueAccumulator::new();
        warnings.set_display_item_limit(2);

        push_run(&mut page, 100.0, 200.0, run, &[], &mut warnings);

        assert!(warnings.display_item_budget_exceeded());
        assert!(
            page.items.is_empty(),
            "a rejected run must be emitted atomically"
        );
    }
}

#[cfg(test)]
mod cell_split_plan_tests {
    use super::{CellFragmentCapacity, cached_cell_split_plan};
    use hwp_model::{BorderFillId, Cell, HwpChar, HwpUnit, LineSeg, Paragraph};

    #[test]
    fn projected_cell_fragments_budget_space_before_the_first_line() {
        let cell = Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(5000),
            height: HwpUnit(1000),
            margins: [0; 4],
            border_fill: BorderFillId(0),
            header_tail: Vec::new(),
            paragraphs: vec![
                Paragraph {
                    chars: vec![HwpChar::Text('A')],
                    ..Paragraph::default()
                };
                3
            ],
        };
        let projection = super::CellRenderLines {
            space_before: vec![300; 3],
            lines: (0..3)
                .map(|i| {
                    vec![LineSeg {
                        text_start: 0,
                        v_pos: 300 + i * 1600,
                        line_height: 1000,
                        text_height: 1000,
                        baseline_gap: 850,
                        line_spacing: 300,
                        col_start: 0,
                        seg_width: 5000,
                        flags: 0,
                    }]
                })
                .collect(),
        };
        let plan = cached_cell_split_plan(
            &cell,
            Some(&projection),
            0.0,
            CellFragmentCapacity {
                current: 27.0,
                fresh_first: 27.0,
                following: 27.0,
                final_group: None,
            },
            0.0,
        )
        .expect("valid projection");
        let runs: Vec<_> = plan
            .groups
            .iter()
            .map(|g| (g.first_v_pos, g.height))
            .collect();
        assert_eq!(runs, [(0, 13.0), (1600, 13.0), (3200, 13.0)]);
    }

    /// Two cached 10 pt runs (50 lines each) separated by a soft v_pos reset
    /// (no page flag).  With first capacity 634.82 and a 2.82 fragment
    /// margin, the simulated remainder after run 1 is exactly 132 pt, so 13
    /// complete lines of run 2 pack into group 1.  Charging the margin twice
    /// would leave 129.18 pt and pack only 12 lines.
    #[test]
    fn fragment_margin_is_charged_once_per_fragment() {
        let mut chars = Vec::new();
        let mut line_segs = Vec::new();
        for _ in 0..2 {
            for index in 0..50u32 {
                chars.push(HwpChar::Text('a'));
                line_segs.push(LineSeg {
                    text_start: (chars.len() - 1) as u32,
                    v_pos: index as i32 * 1000,
                    line_height: 1000,
                    text_height: 900,
                    baseline_gap: 800,
                    line_spacing: 0,
                    col_start: 0,
                    seg_width: 50000,
                    flags: 0x0006_0000,
                });
            }
        }
        let cell = Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(5000),
            height: HwpUnit(100000),
            margins: [0; 4],
            border_fill: BorderFillId(0),
            header_tail: Vec::new(),
            paragraphs: vec![Paragraph {
                chars,
                line_segs,
                ..Paragraph::default()
            }],
        };

        let plan = cached_cell_split_plan(
            &cell,
            None,
            0.0,
            CellFragmentCapacity {
                current: 634.82,
                fresh_first: 654.80,
                following: 654.80,
                final_group: None,
            },
            2.82,
        )
        .expect("two-run cached plan");
        let heights: Vec<f32> = plan.groups.iter().map(|group| group.height).collect();
        assert_eq!(heights, vec![500.0, 130.0, 370.0]);
    }
}

#[cfg(test)]
mod cell_render_cache_tests {
    #[test]
    fn cacheless_fragment_refuses_a_note_marker_that_overruns_the_cell() {
        use super::*;

        let mut doc = hwp_convert::from_markdown("Anchor\n\nA[^1]\n\n[^1]: Note.\n");
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let paragraphs = &doc.sections[0].paragraphs;
        let para = &paragraphs[1];
        let notes = footnote::collect_notes(paragraphs);
        let marks = footnote::para_marks(&notes, para);
        let mut warnings = RenderIssueAccumulator::new();
        let range = (0, para.wchar_len());
        let plain_width = items_width(
            &crate::shape::shape_range(&mut fonts, &doc, para, range, &mut warnings),
            &[],
            None,
        );
        let marked_width = items_width(
            &crate::shape::shape_range_notes(&mut fonts, &doc, para, range, &marks, &mut warnings),
            &[],
            None,
        );
        assert!(plain_width >= 4.0 && marked_width > plain_width + 0.02);
        let label = std::slice::from_ref(para);
        assert!(
            cacheless_cell_fragment_lines(
                &mut fonts,
                &doc,
                label,
                marked_width + 1.0,
                &notes,
                &mut warnings,
            )
            .is_some()
        );
        assert!(
            cacheless_cell_fragment_lines(
                &mut fonts,
                &doc,
                label,
                (plain_width + marked_width) / 2.0,
                &notes,
                &mut warnings,
            )
            .is_none()
        );
    }

    #[test]
    fn ephemeral_cell_line_box_respects_both_paragraph_margins() {
        let mut doc = hwp_convert::from_markdown("Margin cell\n");
        let para = &doc.sections[0].paragraphs[0];
        let shape = &mut doc.header.para_shapes[para.para_shape.0 as usize];
        shape.margin_left = 2000;
        shape.margin_right = 4000;
        let para = &doc.sections[0].paragraphs[0];
        let mut store = crate::FontStore::new_isolated();
        let mut warnings = crate::RenderIssueAccumulator::new();
        let width = 10003;
        let lines = crate::lineseg::compute_box_linesegs(
            &mut store,
            &doc,
            para,
            width,
            true,
            &mut 0,
            &mut warnings,
        );
        assert!(!lines.is_empty(), "exercise the render-only cell cache");
        for line in &lines {
            assert!(
                line.col_start >= 1000,
                "line stays after the left paragraph margin"
            );
            assert!(
                line.col_start + line.seg_width <= width - 2000,
                "render-only line box must stay before the right paragraph margin: {} + {} > {}",
                line.col_start,
                line.seg_width,
                width - 2000
            );
        }
        assert_eq!(lines[0].seg_width, 7000, "round before subtracting margins");
        assert_eq!(
            lines[0].col_start, 1000,
            "start at the left paragraph margin"
        );
    }
}

#[cfg(test)]
mod empty_paragraph_advance_tests {
    use super::*;
    use hwp_model::ids::{CharShapeId, ParaShapeId};

    /// Three cacheless body paragraphs whose middle one is empty, with `spacing_top`/
    /// `spacing_bottom` in IR units (twice HWPUNIT) and the empty paragraph's own char shape
    /// carrying `base_size` HWPUNIT.
    fn empty_middle_document(spacing_top: i32, spacing_bottom: i32, base_size: i32) -> Document {
        let mut doc = hwp_convert::from_markdown("one\n");
        let mut empty_shape =
            doc.header.para_shapes[doc.sections[0].paragraphs[0].para_shape.0 as usize].clone();
        empty_shape.spacing_top = spacing_top;
        empty_shape.spacing_bottom = spacing_bottom;
        doc.header.para_shapes.push(empty_shape);
        let empty_shape_id = ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
        let mut empty_char_shape = doc.header.char_shapes[0].clone();
        empty_char_shape.base_size = base_size;
        doc.header.char_shapes.push(empty_char_shape);
        let empty_char_shape_id = CharShapeId(doc.header.char_shapes.len() as u16 - 1);

        let mut empty = doc.sections[0].paragraphs[0].clone();
        empty.chars.clear();
        empty.controls.clear();
        empty.line_segs.clear();
        empty.para_shape = empty_shape_id;
        empty.char_shape_runs = vec![(0, empty_char_shape_id)];
        let mut third = doc.sections[0].paragraphs[0].clone();
        third.controls.clear();
        third.line_segs.clear();
        doc.sections[0].paragraphs[0].line_segs.clear();
        doc.sections[0].paragraphs.insert(1, empty);
        doc.sections[0].paragraphs.insert(2, third);
        doc
    }

    /// The floating-table prepass, which is where the renderer records the flow position it
    /// hands to synthesis. Body caches are cleared first, as that caller contract requires.
    fn anchors_of(doc: &Document) -> BodyAnchors {
        let mut store = crate::FontStore::new_isolated();
        let mut warnings = crate::RenderIssueAccumulator::new();
        synthesized_body_anchors(doc, &mut store, &mut warnings)
    }

    /// The empty paragraph's recorded anchor must be consumed by the paragraph's own flow
    /// advancement: its one synthesized line's advance, with the following paragraph adding only
    /// its own space-before (#422). Its space-after is deliberately not part of that advance yet,
    /// so the row that sets one pins the boundary.
    ///
    /// Both spacing terms stay in the flow's own unit (IR / 200); the raw-vs-half difference
    /// between this and the synthesized cursor is the paragraph-spacing unit calibration of
    /// #415, so this pins consumption, not units. Font-free: metrics come from the char and
    /// para shape tables only.
    #[test]
    fn 빈_본문_문단은_자신의_줄_전진과_뒤_여백만큼_전진한다() {
        for (spacing_top, spacing_bottom, base_size) in
            [(0, 0, 1000), (600, 0, 1400), (600, 1000, 1400)]
        {
            let doc = empty_middle_document(spacing_top, spacing_bottom, base_size);
            let anchors = anchors_of(&doc);
            assert!(
                anchors.section_complete(0),
                "the prepass must visit every paragraph: spacing_top={spacing_top}"
            );
            let before = anchors.slot(0, 1).expect("empty paragraph anchor");
            let after = anchors.slot(0, 2).expect("following paragraph anchor");
            let empty = &doc.sections[0].paragraphs[1];
            let next = &doc.sections[0].paragraphs[2];
            let advance = crate::lineseg::paragraph_metrics(&doc, empty).advance;
            let expected = advance + (para_geometry(&doc, next).spacing_top * 100.0).round() as i32;
            assert_eq!(
                after.v_pos - before.v_pos,
                expected,
                "empty body paragraph advance with spacing_top={spacing_top}, \
                 spacing_bottom={spacing_bottom}, base_size={base_size}: the position its own \
                 anchor records must be consumed, not dropped"
            );
        }
    }

    /// The same step for a default paragraph is the one-line body advance, so the rule above
    /// only moves paragraphs whose metrics or spacing are not the default.
    #[test]
    fn 기본_문단의_빈_줄_전진은_줄_전진_그대로다() {
        let doc = empty_middle_document(0, 0, 1000);
        let anchors = anchors_of(&doc);
        let before = anchors.slot(0, 1).expect("empty paragraph anchor");
        let after = anchors.slot(0, 2).expect("following paragraph anchor");
        assert_eq!(
            after.v_pos - before.v_pos,
            crate::lineseg::paragraph_metrics(&doc, &doc.sections[0].paragraphs[1]).advance,
            "a default empty paragraph advances by its line advance alone"
        );
        assert_eq!(
            after.v_pos - before.v_pos,
            1600,
            "the default body advance is 10pt at 160% line spacing"
        );
    }
}

#[cfg(test)]
mod inline_table_anchor_cursor_tests {
    use super::*;

    /// `filler` body paragraphs, then a `--section-strips` strip (a table-only inline anchor),
    /// then one more paragraph. Cacheless, as markdown import leaves it.
    fn strip_document(filler: usize) -> (Document, usize) {
        let mut md = String::new();
        for i in 0..filler {
            md.push_str(&format!("본문 {i}\n\n"));
        }
        md.push_str("### 1. 절 제목\n\n뒷 문단\n");
        let mut doc = hwp_convert::from_markdown(&md);
        assert_eq!(
            hwp_convert::report_blocks::apply_section_strips(&mut doc),
            1
        );
        let strip = doc.sections[0]
            .paragraphs
            .iter()
            .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
            .expect("the strip paragraph");
        (doc, strip)
    }

    /// The step the cacheless cursor takes from the strip to the next paragraph, in HWPUNIT:
    /// rule B11's line advance plus the strip's space-after and the next one's space-before.
    fn b11_step(doc: &Document, strip: usize) -> i32 {
        let paras = &doc.sections[0].paragraphs;
        let advance = crate::lineseg::inline_table_line_advance(doc, &paras[strip])
            .expect("a table-only inline anchor");
        let gap = para_geometry(doc, &paras[strip]).spacing_bottom
            + para_geometry(doc, &paras[strip + 1]).spacing_top;
        advance + (gap * 100.0).round() as i32
    }

    fn anchors_of(doc: &Document) -> BodyAnchors {
        let mut doc = doc.clone();
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = crate::RenderIssueAccumulator::new();
        synthesized_body_anchors(&doc, &mut store, &mut warnings)
    }

    /// Rule B11 (#644) on the cacheless layout cursor, for a strip that stays on its page: the
    /// next paragraph starts one B11 line advance (plus paragraph spacing) below the strip.
    #[test]
    fn the_cursor_after_an_inline_table_anchor_takes_the_b11_line_advance() {
        let (doc, strip) = strip_document(1);
        let anchors = anchors_of(&doc);
        let at = anchors.slot(0, strip).expect("strip anchor").v_pos;
        let next = anchors.slot(0, strip + 1).expect("next anchor").v_pos;
        assert_eq!(
            next - at,
            b11_step(&doc, strip),
            "the B11 advance on the same page"
        );
    }

    /// The page-bottom case: a strip that does not fit moves whole to the next page, and the
    /// next paragraph must still start one B11 line advance below the new body top, not at the
    /// table's bare bottom (which drops the line spacing).
    #[test]
    fn an_inline_table_anchor_moved_whole_to_the_next_page_keeps_the_b11_advance() {
        let mut checked = false;
        for filler in 20..80 {
            let (doc, strip) = strip_document(filler);
            let anchors = anchors_of(&doc);
            let at = anchors.slot(0, strip).expect("strip anchor");
            let next = anchors.slot(0, strip + 1).expect("next anchor");
            // The strip moved whole to a new page: its anchor line opened that page.
            if at.starts_page && at.v_pos == 0 {
                let gap_top = (para_geometry(&doc, &doc.sections[0].paragraphs[strip + 1])
                    .spacing_top
                    * 100.0)
                    .round() as i32;
                let advance = crate::lineseg::inline_table_line_advance(
                    &doc,
                    &doc.sections[0].paragraphs[strip],
                )
                .expect("inline anchor");
                let bottom = (para_geometry(&doc, &doc.sections[0].paragraphs[strip])
                    .spacing_bottom
                    * 100.0)
                    .round() as i32;
                assert_eq!(
                    next.v_pos,
                    advance + bottom + gap_top,
                    "filler={filler}: after a whole-table move the next paragraph starts one B11 \
                     line advance below the new body top"
                );
                checked = true;
                break;
            }
        }
        assert!(
            checked,
            "no filler count moved the strip whole to the next page"
        );
    }

    /// Rule A on the cacheless path with an object block taller than the row grid (a stored
    /// object height, #644): the B11 line must fit the body, so a table whose rows would still
    /// fit below the anchor's text line moves whole to the next page (the `objects_split`
    /// branch), and the anchor's one B11 line moves with it: its slot opens the new page, and
    /// the next paragraph starts one B11 advance below the new body top. On the same page the
    /// next paragraph starts one B11 advance below the anchor.
    #[test]
    fn a_b11_line_taller_than_its_grid_moves_the_table_and_keeps_the_advance() {
        let mut moved_by_the_table = false;
        for filler in 20..40 {
            let (mut doc, strip) = strip_document(filler);
            for c in &mut doc.sections[0].paragraphs[strip].controls {
                if let Control::Table(t) = c {
                    t.placement.as_mut().expect("placement").height = 9000;
                }
            }
            let content_h = {
                let pg = doc.sections[0]
                    .section_def()
                    .and_then(|d| d.page.as_ref())
                    .expect("page def");
                crate::lineseg::body_box(pg, pg.height.0).height_hu
            };
            let anchors = anchors_of(&doc);
            let at = anchors.slot(0, strip).expect("strip anchor");
            let next = anchors.slot(0, strip + 1).expect("next anchor");
            let previous = anchors.slot(0, strip - 1).expect("previous anchor");
            let step = b11_step(&doc, strip);
            // Where the anchor's text line lands on the old page: one body advance below the
            // previous one-line paragraph (font-free: the metrics come from the shape tables).
            let entry = previous.v_pos
                + crate::lineseg::paragraph_metrics(&doc, &doc.sections[0].paragraphs[strip - 1])
                    .advance
                + ((para_geometry(&doc, &doc.sections[0].paragraphs[strip - 1]).spacing_bottom
                    + para_geometry(&doc, &doc.sections[0].paragraphs[strip]).spacing_top)
                    * 100.0)
                    .round() as i32;
            if !at.starts_page {
                assert!(
                    at.v_pos + 9000 <= content_h,
                    "filler={filler}: the B11 line ends at {} below the body ({content_h})",
                    at.v_pos + 9000
                );
                // The next paragraph may open the next page itself (the B11 line fits, its
                // advance does not).
                if next.v_pos > at.v_pos {
                    assert_eq!(next.v_pos - at.v_pos, step, "filler={filler}: same page");
                }
            } else if entry + 9000 > content_h && entry + 2268 + 1600 < content_h {
                // The text line alone (and the bare rows) would have fit on the old page: the
                // move came from the table, and the anchor line moved with it.
                assert_eq!(
                    at.v_pos, 0,
                    "filler={filler}: the anchor opens the new page"
                );
                assert_eq!(
                    next.v_pos, step,
                    "filler={filler}: after the table moved whole, the next paragraph starts \
                     one B11 advance below the new body top"
                );
                moved_by_the_table = true;
            }
        }
        assert!(
            moved_by_the_table,
            "no filler count moved the table whole while its text line would have fit"
        );
    }

    /// The table of the strip paragraph.
    fn strip_table(doc: &mut Document, strip: usize) -> &mut Table {
        doc.sections[0].paragraphs[strip]
            .controls
            .iter_mut()
            .find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("the strip table")
    }

    /// A strip whose last cell holds `lines` one-line paragraphs, so its rows outgrow the stored
    /// object height, with outer top and bottom margins.
    fn grown_strip_document(filler: usize, lines: usize, margins: [u16; 2]) -> (Document, usize) {
        let (mut doc, strip) = strip_document(filler);
        let table = strip_table(&mut doc, strip);
        let placement = table.placement.as_mut().expect("placement");
        placement.out_margins[2..].copy_from_slice(&margins);
        let cell = &mut table.cells.last_mut().expect("a cell").paragraphs;
        let line = cell[0].clone();
        cell.resize(lines, line);
        (doc, strip)
    }

    /// The body height of `doc`, and the first line of every body paragraph in the caches
    /// `ahwp` writes for it.
    fn synthesized_lines(doc: &Document) -> (i32, Vec<hwp_model::LineSeg>) {
        let page = doc.sections[0]
            .section_def()
            .and_then(|def| def.page.as_ref())
            .expect("page");
        let body = crate::lineseg::body_box(page, page.height.0).height_hu;
        let mut doc = doc.clone();
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        crate::lineseg::synthesize_linesegs(
            &mut doc,
            &mut store,
            &mut crate::RenderIssueAccumulator::new(),
        );
        let lines = doc.sections[0]
            .paragraphs
            .iter()
            .map(|para| *para.line_segs.first().expect("a synthesized line"))
            .collect();
        (body, lines)
    }

    /// Where the preview puts the table or the paragraph after it elsewhere than the synthesized
    /// cache does, over filler counts that cross the page bottom, where the table moves whole. A
    /// text line that starts within one line of the page bottom is left out: there the two paths
    /// differ without any table.
    fn cache_differences(name: &str, document: impl Fn(usize) -> (Document, usize)) -> Vec<String> {
        let mut wrong = Vec::new();
        let (mut same_page, mut moved) = (0, 0);
        for filler in 1..35 {
            let (doc, strip) = document(filler);
            let (body, lines) = synthesized_lines(&doc);
            let anchors = anchors_of(&doc);
            let at = |i| anchors.slot(0, i).expect("body anchor").v_pos;
            let next_differs =
                lines[strip + 1].v_pos + 1900 <= body && at(strip + 1) != lines[strip + 1].v_pos;
            if at(strip) != lines[strip].v_pos || next_differs {
                wrong.push(format!(
                    "{name}, filler={filler}: {:?}, with the cache {:?}",
                    (at(strip), at(strip + 1)),
                    (lines[strip].v_pos, lines[strip + 1].v_pos)
                ));
            }
            if at(strip) == 0 {
                moved += 1;
            } else if at(strip + 1) > at(strip) {
                same_page += 1;
            }
        }
        assert!(
            same_page > 0 && moved > 0,
            "{name}: {same_page} on the page, {moved} moved"
        );
        wrong
    }

    /// The distance from the start of the table line to the paragraph after it.
    fn table_advance(doc: &Document, strip: usize) -> i32 {
        let anchors = anchors_of(doc);
        let at = |i| anchors.slot(0, i).expect("anchor").v_pos;
        at(strip + 1) - at(strip)
    }

    /// Gives every line of the last cell a line spacing of its own.
    fn cell_spacing(doc: &mut Document, strip: usize, kind: u8, value: i32) {
        let mut shape = doc.header.para_shapes[0].clone();
        (shape.line_spacing_type, shape.line_spacing) = (kind, value);
        doc.header.para_shapes.push(shape);
        let id = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
        let cell = strip_table(doc, strip).cells.last_mut().expect("a cell");
        for paragraph in &mut cell.paragraphs {
            paragraph.para_shape = id;
        }
    }

    /// Keeps the first paragraph with the next one, far from the table.
    fn keep_rule(doc: &mut Document, _: usize) {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 |= 1 << 17;
        doc.header.para_shapes.push(shape);
        doc.sections[0].paragraphs[0].para_shape =
            hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
    }

    /// #969: the outer top and bottom margins belong to the line of a table that outgrew its
    /// stored height, so a paragraph after it starts at the same place with and without the
    /// synthesized cache.
    #[test]
    fn a_grown_inline_table_keeps_its_outer_margins_in_the_line() {
        let wrong: Vec<_> = [[0, 0], [283, 283], [1000, 2000]]
            .into_iter()
            .flat_map(|margins| {
                cache_differences(&format!("margins={margins:?}"), |filler| {
                    grown_strip_document(filler, 4, margins)
                })
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// #969: the first two tables Hangul saved in `s912-a.hwp` (local), stored 1700 tall with
    /// margins of 283 and grown to 16282 and 19482, have 16848 and 20048 lines.
    #[test]
    fn a_grown_inline_table_line_has_the_height_hangul_saved() {
        for (rows, saved) in [(16282, Some(16848)), (19482, Some(20048)), (1700, None)] {
            let (mut doc, strip) = grown_strip_document(1, 1, [283, 283]);
            let table = strip_table(&mut doc, strip);
            table.placement.as_mut().expect("placement").height = 1700;
            for cell in &mut table.cells {
                cell.height = hwp_model::HwpUnit(rows);
            }
            let line = crate::lineseg::grown_inline_table_line(
                &doc,
                &doc.sections[0].paragraphs[strip],
                42520,
                65000,
                &mut crate::FontStore::new_isolated(),
                &mut crate::RenderIssueAccumulator::new(),
            );
            assert_eq!(line, saved, "rows of {rows}");
        }
    }

    /// #969: the fit is decided in HWPUNIT, as synthesis decides it: a line that ends exactly at
    /// the body bottom stays, and one unit more moves the table.
    #[test]
    fn a_grown_inline_table_that_ends_at_the_body_bottom_stays_on_the_page() {
        let mut wrong = Vec::new();
        for lines in 2..6 {
            for filler in 2..30 {
                let (doc, strip) = grown_strip_document(filler, lines, [283, 283]);
                let (body, cached) = synthesized_lines(&doc);
                let at = anchors_of(&doc).slot(0, strip).expect("anchor").v_pos;
                let grid = cached[strip].line_height - 566;
                let bottom = u16::try_from(body - at - grid - 283).expect("a bottom margin");
                for (extra, moves) in [(0, false), (1, true)] {
                    let (doc, _) = grown_strip_document(filler, lines, [283, bottom + extra]);
                    let anchors = anchors_of(&doc);
                    if anchors.slot(0, strip).expect("anchor").starts_page != moves {
                        wrong.push(format!("lines={lines}, filler={filler}, extra={extra}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// `doc` with `space` HWPUNIT before the strip paragraph.
    fn with_space_before((mut doc, strip): (Document, usize), space: i32) -> (Document, usize) {
        let para = doc.sections[0].paragraphs[strip].para_shape.0;
        let mut shape = doc.header.para_shapes[usize::from(para)].clone();
        shape.spacing_top = space * 2;
        doc.header.para_shapes.push(shape);
        doc.sections[0].paragraphs[strip].para_shape =
            hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
        (doc, strip)
    }

    /// A copy of the strip paragraph of `doc` whose table floats.
    fn floating_copy((doc, strip): &(Document, usize)) -> Paragraph {
        let mut host = doc.sections[0].paragraphs[*strip].clone();
        for control in &mut host.controls {
            if let Control::Table(table) = control {
                let placement = table.placement.as_mut().expect("placement");
                placement.treat_as_char = false;
                placement.text_wrap = hwp_model::TextWrap::InFrontOfText;
            }
        }
        host
    }

    /// `doc` on a page whose body ends `short` HWPUNIT above the end of the strip's line.
    fn body_ending_at_the_strip(
        (mut doc, strip): (Document, usize),
        short: i32,
    ) -> (Document, usize) {
        let (body, cached) = synthesized_lines(&doc);
        let end = cached[strip].v_pos + cached[strip].line_height;
        for control in &mut doc.sections[0].paragraphs[0].controls {
            if let Control::SectionDef(def) = control {
                def.page.as_mut().expect("page").margin_bottom.0 += body - end + short;
            }
        }
        (doc, strip)
    }

    /// Whether the preview draws the strip's table at the top of a page or column.
    fn strip_moved(doc: &Document, strip: usize) -> bool {
        let mut doc = doc.clone();
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = crate::RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut store, &mut warnings);
        let paras = &doc.sections[0].paragraphs;
        let page = doc.sections[0]
            .section_def()
            .and_then(|def| def.page.as_ref())
            .expect("page");
        let body_top = (page.margin_top.0 + page.margin_header.0) as f32 / 100.0;
        let columns = paras[0]
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Generic(g) => g.column_def.as_ref(),
                _ => None,
            })
            .map_or(1, |def| usize::from(def.count));
        // The columns of all pages counted in reading order.
        let place = |para: usize| {
            let path = format!("0.{para}");
            let row = map
                .rows
                .iter()
                .find(|row| row.id.split_once('.').is_some_and(|(_, at)| at == path))?;
            let bbox = row.bbox.as_ref()?;
            let right = columns == 2 && bbox.x0 > page.width.0 as f32 / 200.0;
            Some((row.page * columns + usize::from(right), bbox.y0))
        };
        let (at, top) = place(strip).expect("the row of the table");
        // A paragraph that prints nothing has no box: it opens the document here.
        let before = place(strip - 1).map_or(0, |(at, _)| at);
        assert!(at - before <= 1, "{before} to {at}");
        let moved = at > before;
        assert!(
            !moved || (top - body_top).abs() < 10.0,
            "{top} in column {at}"
        );
        moved
    }

    /// The combinations of `tables` (lines in the cell, paragraphs above the table) and of the
    /// space before the table where the table does not stay on a body that ends with its line or one
    /// HWPUNIT below it, or stays on one that ends one HWPUNIT higher: in the synthesized cache, in
    /// the preview, or in the preview of the document with that cache saved in it. `change` takes the document and
    /// the index of the strip before the body is fitted to it.
    fn exact_fit_errors(
        tables: &[(usize, usize)],
        margins: [u16; 2],
        change: impl Fn(&mut Document, usize),
        floating: bool,
    ) -> Vec<(usize, usize, i32, i32, [bool; 3])> {
        let mut wrong = Vec::new();
        for &(lines, filler) in tables {
            for space in (0..400).step_by(19) {
                for short in [-1, 0, 1] {
                    let mut probe =
                        with_space_before(grown_strip_document(filler, lines, margins), space);
                    change(&mut probe.0, probe.1);
                    let host = floating_copy(&probe);
                    let (mut doc, strip) = body_ending_at_the_strip(probe, short);
                    if floating {
                        doc.sections[0].paragraphs.push(host);
                    }
                    let mut saved = doc.clone();
                    crate::lineseg::synthesize_linesegs(
                        &mut saved,
                        &mut crate::fonts::tests::isolated_layout_font(&mut doc.clone()),
                        &mut crate::RenderIssueAccumulator::new(),
                    );
                    let moved = [
                        synthesized_lines(&doc).1[strip].v_pos == 0,
                        strip_moved(&doc, strip),
                        strip_moved(&saved, strip),
                    ];
                    if moved != [short == 1; 3] {
                        wrong.push((lines, filler, space, short, moved));
                    }
                }
            }
        }
        wrong
    }

    /// Gives the strip's table `rows` rows, each `extra` HWPUNIT higher than it was, on a page
    /// that is high enough for them.
    fn repeat_rows(doc: &mut Document, strip: usize, rows: u16, extra: i32) {
        let table = strip_table(doc, strip);
        let cells = table.cells.clone();
        table.row_cell_counts = vec![table.row_cell_counts[0]; usize::from(rows)];
        table.rows = rows;
        table.cells = (0..rows)
            .flat_map(|row| {
                cells.iter().cloned().map(move |mut cell| {
                    cell.row = row;
                    cell.height.0 += extra;
                    cell
                })
            })
            .collect();
        for control in &mut doc.sections[0].paragraphs[0].controls {
            if let Control::SectionDef(def) = control {
                def.page.as_mut().expect("page").height.0 = 800_000;
            }
        }
    }

    /// The page (0-based) that the first row of the table is on.
    fn table_page(doc: &Document, strip: usize) -> usize {
        let mut doc = doc.clone();
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = crate::RenderIssueAccumulator::new();
        let (_, map) = layout_document_with_segments(&doc, &mut store, &mut warnings);
        let path = format!("0.{strip}.");
        map.rows
            .iter()
            .filter(|row| {
                let (_, at) = row.id.split_once('.').expect("a path");
                at.starts_with(&path)
            })
            .map(|row| row.page)
            .min()
            .expect("a table row")
    }

    /// #987: the exact sum of the rows is for inline tables. A floating table that does not split
    /// keeps the sum it is placed with, so these tables, which end at the body bottom, stay.
    #[test]
    fn a_long_floating_table_that_ends_at_the_body_bottom_stays_on_its_page() {
        let moved: Vec<_> = [1, 10, 16, 18]
            .into_iter()
            .filter(|&extra| {
                let (mut doc, strip) = grown_strip_document(1, 1, [0, 0]);
                repeat_rows(&mut doc, strip, 340, extra);
                let table = strip_table(&mut doc, strip);
                table.attr &= !3;
                let placement = table.placement.as_mut().expect("placement");
                placement.treat_as_char = false;
                placement.text_wrap = hwp_model::TextWrap::TopAndBottom;
                let total = 340 * table.cells[0].height.0;
                let line = synthesized_lines(&doc).1[strip].line_height;
                let doc = body_ending_at_the_strip((doc, strip), line - total).0;
                table_page(&doc, strip) != 0
            })
            .collect();
        assert!(moved.is_empty(), "{moved:?}");
    }

    /// Merges the first column over all rows and leaves the sixth row without a cell of its own.
    fn merge_first_column(doc: &mut Document, strip: usize, rows: u16) {
        let table = strip_table(doc, strip);
        table.cells.retain(|cell| match cell.col {
            0 => cell.row == 0,
            _ => cell.row != 5,
        });
        for cell in &mut table.cells {
            if cell.col == 0 {
                cell.row_span = rows;
                cell.height.0 *= i32::from(rows);
            } else if cell.row == 4 {
                cell.row_span = 2;
                cell.height.0 *= 2;
            }
        }
        for row in 0..rows {
            table.row_cell_counts[usize::from(row)] =
                table.cells.iter().filter(|cell| cell.row == row).count() as u16;
        }
    }

    /// #987: a cell merged over many rows is compared with the exact sum of them too. The rounding
    /// of an `f32` sum made the last row higher.
    #[test]
    fn a_long_inline_table_with_a_merged_column_stays_on_its_page() {
        let mut wrong = Vec::new();
        for (rows, extras) in [(200, [1, 3, 20, 21]), (340, [1, 3, 5, 8])] {
            for extra in extras {
                let (mut doc, strip) = grown_strip_document(1, 1, [0, 0]);
                repeat_rows(&mut doc, strip, rows, extra);
                merge_first_column(&mut doc, strip, rows);
                let moved = [0, 1].map(|short| {
                    let doc = body_ending_at_the_strip((doc.clone(), strip), short).0;
                    strip_moved(&doc, strip)
                });
                if moved != [false, true] {
                    wrong.push((rows, extra, moved));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// #987: a cell merged over all rows ends where the cell beside it ends.
    #[test]
    fn a_cell_merged_over_a_long_inline_table_ends_with_its_neighbour() {
        let mut wrong = Vec::new();
        for extra in [1, 3, 5, 8] {
            let (mut doc, strip) = grown_strip_document(1, 1, [0, 0]);
            repeat_rows(&mut doc, strip, 340, extra);
            merge_first_column(&mut doc, strip, 340);
            doc.header.border_fills.push(BorderFill {
                fill_type: 1,
                bg_color: Some(0),
                ..Default::default()
            });
            let fill = hwp_model::BorderFillId(doc.header.border_fills.len() as u16);
            for cell in &mut strip_table(&mut doc, strip).cells {
                cell.border_fill = fill;
            }
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            let (_, map) = layout_document_with_segments(&doc, &mut store, &mut warnings);
            let bottoms: Vec<f32> = map
                .rows
                .iter()
                .filter(|row| row.kind == crate::segment_map::kind::CELL)
                .filter_map(|row| row.bbox.as_ref().map(|b| b.y1))
                .collect();
            let last = bottoms.iter().copied().fold(0.0, f32::max);
            if (bottoms[0] - last).abs() > 0.0005 {
                wrong.push((extra, bottoms[0], last));
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// #987: the paragraph after a long inline table starts where the saved lines put it. An `f32`
    /// sum of the rows would move it by more than three units.
    #[test]
    fn the_line_after_a_long_inline_table_starts_where_the_saved_one_does() {
        let mut wrong = Vec::new();
        for extra in [4, 6, 8, 10] {
            let (mut doc, strip) = grown_strip_document(1, 1, [0, 0]);
            let second = doc.sections[0].paragraphs[strip].clone();
            doc.sections[0].paragraphs.insert(strip + 1, second);
            repeat_rows(&mut doc, strip, 340, extra);
            // The table stores the height of its rows, so the preview reads no growth.
            let table = strip_table(&mut doc, strip);
            let total = 340 * table.cells[0].height.0;
            table.placement.as_mut().expect("placement").height = total;
            let lines = synthesized_lines(&doc).1;
            let anchors = anchors_of(&doc);
            for at in [strip + 1, strip + 2] {
                let preview = anchors.slot(0, at).map(|slot| slot.v_pos);
                if preview != Some(lines[at].v_pos) {
                    wrong.push((extra, at, preview, lines[at].v_pos));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// Makes `para` hold one small picture in its line, and nothing else.
    fn hold_a_picture(para: &mut Paragraph) {
        let picture = hwp_model::Picture {
            width: hwp_model::HwpUnit(4000),
            height: hwp_model::HwpUnit(3000),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            instance_id: None,
            common_data: Vec::new(),
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: None,
            bin_ref: hwp_model::BinRef::ItemRef("image".to_string()),
            extras: Vec::new(),
        };
        para.chars = vec![hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::OBJECT,
            ctrl_id: *b"gso ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        }];
        para.controls = vec![Control::Picture(picture)];
    }

    /// #987: after paragraphs with fixed line spacing 0 the table is saved at position 0 as well, on
    /// the same page. So it is after a picture in its line with that spacing.
    #[test]
    fn a_saved_table_after_a_line_without_advance_stays_on_its_page() {
        for picture in [false, true] {
            let (mut doc, mut strip) = grown_strip_document(1, 1, [0, 0]);
            for shape in &mut doc.header.para_shapes {
                shape.spacing_top = 0;
                shape.spacing_bottom = 0;
            }
            let used = doc.sections[0].paragraphs[0].para_shape.0;
            let mut shape = doc.header.para_shapes[usize::from(used)].clone();
            shape.line_spacing_type = 1;
            shape.line_spacing = 0;
            doc.header.para_shapes.push(shape);
            doc.sections[0].paragraphs[0].para_shape =
                hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
            if picture {
                // The picture opens a page, so it is saved at position 0 itself.
                let mut para = doc.sections[0].paragraphs[0].clone();
                hold_a_picture(&mut para);
                para.header.break_type = 0x04;
                doc.sections[0].paragraphs.insert(1, para);
                strip += 1;
            }
            let mut saved = doc.clone();
            crate::lineseg::synthesize_linesegs(
                &mut saved,
                &mut crate::fonts::tests::isolated_layout_font(&mut doc),
                &mut crate::RenderIssueAccumulator::new(),
            );
            let line = &saved.sections[0].paragraphs[strip].line_segs[0];
            assert_eq!(line.v_pos, 0, "picture {picture}");
            assert_eq!(
                table_page(&saved, strip),
                usize::from(picture),
                "picture {picture}"
            );
        }
    }

    /// #987: a saved line at position 0 that is lower than its table says nothing about the page.
    /// Files exist that hold the same text line at 0 for every paragraph.
    #[test]
    fn a_saved_text_line_at_zero_does_not_move_its_table_to_the_next_page() {
        let (doc, strip) = strip_document(1);
        let height = crate::lineseg::inline_table_line_height(&doc.sections[0].paragraphs[strip])
            .expect("a lone inline table");
        for (line_height, page) in [(height - 1, 0), (height, 1)] {
            let mut saved = doc.clone();
            for (index, para) in saved.sections[0].paragraphs.iter_mut().enumerate() {
                let line_height = if index == strip { line_height } else { 1000 };
                para.line_segs = vec![hwp_model::LineSeg {
                    text_start: 0,
                    v_pos: 0,
                    line_height,
                    text_height: line_height,
                    baseline_gap: line_height * 85 / 100,
                    line_spacing: 600,
                    col_start: 0,
                    seg_width: 42520,
                    flags: 0x60000,
                }];
            }
            assert_eq!(table_page(&saved, strip), page, "line height {line_height}");
        }
    }

    /// #987: the same for a table of many equal rows, whose heights summed in `f32` are off by more
    /// than half a unit.
    #[test]
    fn a_long_inline_table_that_ends_at_the_body_bottom_stays_on_its_page() {
        let wrong = exact_fit_errors(
            &[(1, 1)],
            [0, 0],
            |doc, strip| repeat_rows(doc, strip, 200, 13),
            false,
        );
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// #987: an inline table right after the empty paragraph that opens the section. Where it moves
    /// to the next page, both lines are saved at position 0, and the table fits below the height of
    /// the empty line but not below its advance.
    #[test]
    fn a_saved_table_after_the_opening_paragraph_is_on_the_page_it_was_saved_on() {
        for less in (0..2000).step_by(100) {
            let (mut doc, strip) = grown_strip_document(1, 3, [0, 0]);
            let first = &mut doc.sections[0].paragraphs[0];
            first
                .chars
                .retain(|c| !matches!(c, hwp_model::HwpChar::Text(_)));
            let (doc, strip) = body_ending_at_the_strip((doc, strip), less);
            let mut saved = doc.clone();
            crate::lineseg::synthesize_linesegs(
                &mut saved,
                &mut crate::fonts::tests::isolated_layout_font(&mut doc.clone()),
                &mut crate::RenderIssueAccumulator::new(),
            );
            let moved = [
                synthesized_lines(&doc).1[strip].v_pos == 0,
                strip_moved(&doc, strip),
                strip_moved(&saved, strip),
            ];
            assert_eq!(moved, [less > 0; 3], "{less} units too many");
        }
    }

    /// #987: a line that ends exactly at the body bottom stays and one unit more moves the table,
    /// in the preview and in the synthesized cache alike, whatever the space before the table
    /// does to the `f32` sum: with and without outer margins, and next to a floating table.
    #[test]
    fn an_inline_table_that_ends_at_the_body_bottom_stays_whatever_the_sum_rounds_to() {
        for floating in [false, true] {
            for margins in [[0, 0], [283, 283]] {
                let tables = [(1, 7), (2, 1), (2, 23), (3, 12)];
                let wrong = exact_fit_errors(&tables, margins, |_, _| {}, floating);
                assert!(
                    wrong.is_empty(),
                    "floating={floating}, margins={margins:?}: {wrong:?}"
                );
            }
        }
    }

    /// #987: the same in the first and in the last column of a section with two columns.
    #[test]
    fn an_inline_table_that_ends_at_the_column_bottom_stays_in_its_column() {
        for last in [false, true] {
            let change = |doc: &mut Document, _: usize| {
                let paras = &mut doc.sections[0].paragraphs;
                let columns = hwp_model::ColumnDef {
                    count: 2,
                    kind: 0,
                    direction: 0,
                    same_width: true,
                    gap: 1000,
                    widths: Vec::new(),
                    gaps: Vec::new(),
                    divider: None,
                };
                paras[0]
                    .controls
                    .push(super::cached_equation_flow_tests::column_control(columns));
                if last {
                    paras[1].header.break_type |= 0x08;
                }
            };
            // In the last column the break would be on the table itself if nothing were above it.
            let first = if last { (1, 2) } else { (1, 1) };
            let wrong = exact_fit_errors(&[first, (1, 7), (2, 23), (3, 12)], [0, 0], change, false);
            assert!(wrong.is_empty(), "last={last}: {wrong:?}");
        }
    }

    /// #987: the same for a table whose line is as tall as the empty text line of its paragraph,
    /// which must not open the page before the table is measured.
    #[test]
    fn an_inline_table_as_tall_as_its_text_line_stays_at_the_body_bottom() {
        let change = |doc: &mut Document, strip: usize| {
            let table = strip_table(doc, strip);
            table.placement.as_mut().expect("placement").height = 500;
            for cell in &mut table.cells {
                cell.height.0 = 500;
                cell.margins[2..].copy_from_slice(&[0, 0]);
            }
            let line = synthesized_lines(doc).1[strip].line_height;
            for cell in &mut strip_table(doc, strip).cells {
                cell.margins[3] = u16::try_from(1600 - line).expect("a line below 16 pt");
            }
            assert_eq!(synthesized_lines(doc).1[strip].line_height, 1600);
        };
        let wrong = exact_fit_errors(&[(1, 7), (1, 12), (1, 23)], [0, 0], change, false);
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// #987: the same exact fit decides whether the cells get an anchor, so a floating table in a
    /// cell is drawn where it is on a page with room to spare.
    #[test]
    fn a_floating_table_in_a_cell_stays_when_its_table_ends_at_the_body_bottom() {
        let draw = |doc: &Document| {
            let mut doc = doc.clone();
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            let mut pages = layout_document(&doc, &mut store, &mut warnings).pages;
            pages.swap_remove(0).items
        };
        let bounds = |items: &[Item]| items.iter().map(crate::item_bounds).collect::<Vec<_>>();
        let mut wrong = Vec::new();
        for (filler, space) in [5, 7, 12, 17, 23]
            .into_iter()
            .flat_map(|f| (0..400).step_by(19).map(move |s| (f, s)))
        {
            let (mut doc, strip) =
                with_space_before(grown_strip_document(filler, 2, [0, 0]), space);
            let before = (doc.clone(), strip);
            // Lower than the strip table, so the end of the page is the end of the strip.
            let mut inner = floating_copy(&grown_strip_document(1, 1, [0, 0]));
            for control in &mut inner.controls {
                if let Control::Table(table) = control {
                    let placement = table.placement.as_mut().expect("placement");
                    (placement.vert_rel_to, placement.vert_align) = (2, 0);
                    (placement.vert_offset, placement.horz_offset) = (0, 900);
                }
            }
            let cell = strip_table(&mut doc, strip).cells.first_mut();
            cell.expect("a cell").paragraphs[0] = inner;
            doc.sections[0].paragraphs.truncate(strip + 1);
            let host = floating_copy(&before);
            doc.sections[0].paragraphs.insert(1, host);
            let roomy = bounds(&draw(&doc));
            let drawn_end = roomy.iter().flatten().map(|b| b.3).fold(0.0, f32::max);
            // Half of the last border, 17 units, lies past the end of the table.
            let end = (drawn_end * 100.0).round() as i32 - 17;
            for short in [0, 1] {
                for control in &mut doc.sections[0].paragraphs[0].controls {
                    if let Control::SectionDef(def) = control {
                        let page = def.page.as_mut().expect("page");
                        page.margin_bottom.0 = page.height.0 - page.margin_footer.0 - end + short;
                    }
                }
                if (bounds(&draw(&doc)) == roomy) != (short == 0) {
                    wrong.push((filler, space, short));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// #969: no saved file shows a line whose margins do not fit the page body, so there the
    /// margins neither move the table nor push the paragraph after it.
    #[test]
    fn a_grown_inline_table_whose_margins_do_not_fit_the_body_keeps_its_stored_line() {
        let (bare, strip) = grown_strip_document(1, 29, [0, 0]);
        let (body, cached) = synthesized_lines(&bare);
        let grid = cached[strip].line_height;
        assert!(
            grid + cached[strip].v_pos < body && grid + 6000 > body,
            "the probe must fit without its margins only: grid={grid}, body={body}"
        );
        let (doc, _) = grown_strip_document(1, 29, [3000, 3000]);
        let (bare, anchors) = (anchors_of(&bare), anchors_of(&doc));
        let at = |a: &BodyAnchors, i| a.slot(0, i).expect("anchor").v_pos;
        assert_eq!(at(&anchors, strip), at(&bare, strip));
        assert!(!anchors.slot(0, strip).expect("anchor").starts_page);
        let below = at(&anchors, strip) + grid..at(&anchors, strip) + grid + 6000;
        let next = at(&anchors, strip + 1);
        assert!(below.contains(&next), "{next} is not in {below:?}");
    }

    /// Adds a second row and merges the first column over both, stored `extra` HWPUNIT taller
    /// than the two rows.
    fn merge_two_rows(doc: &mut Document, strip: usize, extra: i32) {
        let table = strip_table(doc, strip);
        assert!(
            table.rows == 1 && table.cells.len() > 1,
            "setup: one row of cells"
        );
        let row = table.cells.iter().skip(1).map(|cell| cell.height.0).max();
        let second: Vec<_> = table.cells[1..]
            .iter()
            .map(|cell| hwp_model::Cell {
                row: 1,
                ..cell.clone()
            })
            .collect();
        table.cells.extend(second);
        table.rows = 2;
        table.cells[0].row_span = 2;
        table.cells[0].height.0 = row.expect("a cell") * 2 + extra;
    }

    /// #987: with a keep rule in the document the line is not synthesized from the rows, so the
    /// paragraph after the table follows the rows the preview draws. They count the stored height
    /// of a merged cell, as the cache does.
    #[test]
    fn a_merged_cell_stored_taller_than_its_rows_pushes_the_next_paragraph() {
        let cached = |extra: i32| {
            let (mut doc, strip) = grown_strip_document(1, 4, [0, 0]);
            merge_two_rows(&mut doc, strip, extra);
            synthesized_lines(&doc).1[strip].line_height
        };
        assert!(
            cached(20000) > cached(0),
            "setup: the merged cell is the taller one"
        );
        let wrong = cache_differences("a merged cell stored taller than its rows", |filler| {
            let (mut doc, strip) = grown_strip_document(filler, 4, [0, 0]);
            merge_two_rows(&mut doc, strip, 20000);
            keep_rule(&mut doc, strip);
            (doc, strip)
        });
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// #987: a paragraph kept with such a table counts the same height, so both stay on a body
    /// that ends with the table and both leave one that ends one HWPUNIT higher.
    #[test]
    fn a_paragraph_kept_with_a_merged_table_stays_at_the_exact_fit() {
        // The space below the table's line does not count, also where the table keeps its own lines.
        for (extra, table_keeps_lines) in [(664, false), (20000, false), (20000, true)] {
            for filler in [5, 7, 12] {
                for space in (0..400).step_by(19) {
                    for short in [-1, 0, 1] {
                        let mut probe =
                            with_space_before(grown_strip_document(filler, 1, [0, 0]), space);
                        merge_two_rows(&mut probe.0, probe.1, extra);
                        let (mut doc, strip) = body_ending_at_the_strip(probe, short);
                        if table_keeps_lines {
                            set_keep(&mut doc, strip, 18);
                        }
                        let host = &doc.sections[0].paragraphs[strip - 1];
                        let mut shape =
                            doc.header.para_shapes[usize::from(host.para_shape.0)].clone();
                        shape.attr1 |= 1 << 17;
                        doc.header.para_shapes.push(shape);
                        doc.sections[0].paragraphs[strip - 1].para_shape =
                            hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
                        let anchors = anchors_of(&doc);
                        let at = |i| anchors.slot(0, i).expect("anchor").v_pos;
                        assert_eq!(
                            at(strip - 1) == 0,
                            short == 1,
                            "extra={extra} {table_keeps_lines} filler={filler} space={space} short={short}"
                        );
                    }
                }
            }
        }
    }

    /// #987: the cell spacing of the table is in its line also when a keep rule in the body leaves
    /// the height of that line to the drawn grid, with or without a merged cell.
    #[test]
    fn a_table_line_counts_the_cell_spacing_beside_a_keep_rule() {
        for merged in [false, true] {
            let name = format!("cell spacing, merged={merged}");
            let wrong = cache_differences(&name, |filler| {
                let (mut doc, strip) = grown_strip_document(filler, 4, [0, 0]);
                if merged {
                    merge_two_rows(&mut doc, strip, 20000);
                }
                strip_table(&mut doc, strip).cell_spacing = 283;
                keep_rule(&mut doc, strip);
                (doc, strip)
            });
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        }
    }

    /// #987: that cell spacing also counts where the table, alone or kept with the paragraph before
    /// it, is fitted to the page.
    #[test]
    fn a_table_with_cell_spacing_beside_a_keep_rule_fits_with_its_whole_line() {
        for with_heading in [false, true] {
            for filler in [5, 12] {
                for short in [-1, 0, 1, 283, 1400] {
                    let (mut doc, strip) = grown_strip_document(filler, 4, [0, 0]);
                    strip_table(&mut doc, strip).cell_spacing = 283;
                    if with_heading {
                        keep_with_next(&mut doc, strip - 1);
                    } else {
                        keep_rule(&mut doc, strip);
                    }
                    let (doc, strip) = body_ending_at_the_strip((doc, strip), short);
                    let anchors = anchors_of(&doc);
                    let at = |i| anchors.slot(0, i).expect("anchor").v_pos;
                    let first = if with_heading { strip - 1 } else { strip };
                    assert_eq!(at(first) == 0, short > 0, "{with_heading} {filler} {short}");
                }
            }
        }
    }

    fn keep_with_next(doc: &mut Document, at: usize) {
        set_keep(doc, at, 17);
    }

    fn set_keep(doc: &mut Document, at: usize, bit: u32) {
        let host = doc.sections[0].paragraphs[at].para_shape.0;
        let mut shape = doc.header.para_shapes[usize::from(host)].clone();
        shape.attr1 |= 1 << bit;
        doc.header.para_shapes.push(shape);
        doc.sections[0].paragraphs[at].para_shape =
            hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
    }

    /// #987: two paragraphs of text that are kept together stay together also where the sum of
    /// their lines rounds to the body bottom.
    #[test]
    fn text_kept_together_is_not_split_by_rounding() {
        for filler in [5, 12, 20] {
            for space in (0..600).step_by(7) {
                let (mut doc, strip) = strip_document(filler);
                doc.sections[0].paragraphs.truncate(strip);
                let text = doc.sections[0].paragraphs[strip - 1].clone();
                doc.sections[0].paragraphs.push(text);
                let (mut doc, last) = with_space_before((doc, strip), space);
                keep_with_next(&mut doc, last - 1);
                // The body ends where the drawn text line does.
                let end = anchors_of(&doc).slot(0, last).expect("anchor").v_pos + 1600;
                let (body, _) = synthesized_lines(&doc);
                for control in &mut doc.sections[0].paragraphs[0].controls {
                    if let Control::SectionDef(def) = control {
                        def.page.as_mut().expect("page").margin_bottom.0 += body - end;
                    }
                }
                let anchors = anchors_of(&doc);
                let at = |i| anchors.slot(0, i).expect("anchor").v_pos;
                assert!(at(last) > 0, "{filler} {space}: the pair is split");
            }
        }
    }

    /// #987: a merged table and the text it is kept with are not split where the line of the text
    /// ends with the body, also where the two fill a page of their own (20 paragraphs above).
    #[test]
    fn a_merged_table_and_the_text_after_it_are_not_split_by_rounding() {
        let mut own_page = 0;
        for filler in [5, 12, 20] {
            for step in 0..90 {
                let (space, extra) = (step * 7, 20000 + step * 13);
                let (mut doc, strip) =
                    with_space_before(grown_strip_document(filler, 1, [0, 0]), space);
                merge_two_rows(&mut doc, strip, extra);
                doc.sections[0].paragraphs.truncate(strip + 1);
                let text = doc.sections[0].paragraphs[strip - 1].clone();
                doc.sections[0].paragraphs.push(text);
                keep_with_next(&mut doc, strip);
                // The body ends where the drawn text line does.
                let end = anchors_of(&doc).slot(0, strip + 1).expect("anchor").v_pos + 1600;
                let (body, _) = synthesized_lines(&doc);
                for control in &mut doc.sections[0].paragraphs[0].controls {
                    if let Control::SectionDef(def) = control {
                        def.page.as_mut().expect("page").margin_bottom.0 += body - end;
                    }
                }
                let anchors = anchors_of(&doc);
                let at = |i| anchors.slot(0, i).expect("anchor").v_pos;
                assert!(at(strip + 1) > 0, "{filler} {space}: the pair is split");
                own_page += usize::from(anchors.slot(0, strip).expect("anchor").starts_page);
            }
        }
        assert!(own_page > 0, "no pair fills a page of its own");
    }

    /// #987: a saved line of the table paragraph keeps its place when only the lines in the cells
    /// are missing, and the next paragraph starts where the whole cache puts it.
    #[test]
    fn a_saved_table_line_stays_when_the_cells_have_no_lines() {
        let (mut doc, strip) = grown_strip_document(3, 4, [0, 0]);
        merge_two_rows(&mut doc, strip, 20000);
        let mut saved = doc.clone();
        crate::lineseg::synthesize_linesegs(
            &mut saved,
            &mut crate::fonts::tests::isolated_layout_font(&mut doc),
            &mut crate::RenderIssueAccumulator::new(),
        );
        let mut without_cells = saved.clone();
        for cell in &mut strip_table(&mut without_cells, strip).cells {
            cell.paragraphs
                .iter_mut()
                .for_each(|para| para.line_segs.clear());
        }
        let places = |doc: &Document| {
            let mut doc = doc.clone();
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            let (_, map) = layout_document_with_segments(&doc, &mut store, &mut warnings);
            let table = map
                .rows
                .iter()
                .find(|r| r.kind == crate::segment_map::kind::TABLE);
            let table = table.and_then(|row| row.bbox).expect("table");
            let tops = [strip, strip + 1].map(|index| {
                let end = format!(".0.{index}");
                let row = map
                    .rows
                    .iter()
                    .find(|row| {
                        row.kind == crate::segment_map::kind::PARA && row.id.ends_with(&end)
                    })
                    .expect("row");
                (row.page, row.bbox.expect("box").y0)
            });
            (tops, table.y1 - table.y0)
        };
        let (tops, height) = places(&without_cells);
        assert_eq!(tops, places(&saved).0);
        // The merged cell still counts with its stored height.
        assert!(height > 200.0, "{height}");
    }

    /// #987: the sum of the rows and of what the merged cell adds to them has a rounding
    /// difference of its own, which must not move a table that ends exactly at the body bottom.
    #[test]
    fn a_merged_cell_stored_taller_than_its_rows_stays_at_the_exact_fit() {
        for extra in [664, 20000] {
            let change = |doc: &mut Document, strip| merge_two_rows(doc, strip, extra);
            let wrong = exact_fit_errors(&[(1, 7), (1, 12), (3, 4)], [0, 0], change, false);
            assert!(wrong.is_empty(), "{extra}: {wrong:?}");
        }
    }

    /// #969: the line comes from the rows cache synthesis measures, so the preview agrees with the
    /// cache also where the painted rows are not those rows.
    #[test]
    fn a_grown_inline_table_line_follows_the_measured_rows() {
        type Change = fn(&mut Document, usize);
        let cases: [(&str, Change); 8] = [
            ("100% line spacing in a cell", |doc, strip| {
                cell_spacing(doc, strip, 0, 100);
            }),
            ("lines closer than their height", |doc, strip| {
                cell_spacing(doc, strip, 0, 99);
            }),
            ("a fixed line spacing", |doc, strip| {
                cell_spacing(doc, strip, 1, 3200);
            }),
            ("a merged cell within its rows", |doc, strip| {
                merge_two_rows(doc, strip, 0);
            }),
            ("a merged cell stored taller than its rows", |doc, strip| {
                merge_two_rows(doc, strip, 20000);
            }),
            ("cell spacing", |doc, strip| {
                strip_table(doc, strip).cell_spacing = 283;
            }),
            ("a row without a stored height", |doc, strip| {
                for cell in &mut strip_table(doc, strip).cells {
                    cell.height = hwp_model::HwpUnit(0);
                }
            }),
            ("a cell that ends in a line break", |doc, strip| {
                let cell = strip_table(doc, strip).cells.last_mut().expect("a cell");
                let last = cell.paragraphs.last_mut().expect("a line");
                let at = last.chars.len();
                last.chars.insert(
                    at,
                    hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK),
                );
            }),
        ];
        // The changes reach the measured rows: line spacing between the lines of the cell, and the
        // merged minimum above the rows it covers.
        let height = |change: Change| {
            let (mut doc, strip) = grown_strip_document(1, 4, [283, 283]);
            change(&mut doc, strip);
            synthesized_lines(&doc).1[strip].line_height
        };
        let [full, close, fixed, within, taller] =
            [0, 1, 2, 3, 4].map(|case| height(cases[case].1));
        let plain = height(|_, _| {});
        assert!(
            close < full && full < fixed && fixed < plain && within < taller,
            "setup: {plain} {full} {close} {fixed} {within} {taller}"
        );
        let wrong: Vec<_> = cases
            .into_iter()
            .flat_map(|(name, change)| {
                cache_differences(name, |filler| {
                    let (mut doc, strip) = grown_strip_document(filler, 4, [283, 283]);
                    change(&mut doc, strip);
                    (doc, strip)
                })
            })
            .collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// One cell of the given width and left and right padding, its row and object stored 1700 tall,
    /// with one paragraph for each text. A `\n` is a line break.
    fn one_cell_document(
        filler: usize,
        (width, padding): (i32, u16),
        margins: [u16; 2],
        texts: &[&str],
    ) -> (Document, usize) {
        let (mut doc, strip) = grown_strip_document(filler, texts.len(), margins);
        let table = strip_table(&mut doc, strip);
        table.cells.drain(..table.cells.len() - 1);
        table.cols = 1;
        table.placement.as_mut().expect("placement").height = 1700;
        table.placement.as_mut().expect("placement").width = width;
        let cell = &mut table.cells[0];
        (cell.col, cell.width.0, cell.height.0) = (0, width, 1700);
        table.inner_margins = [padding, padding, 141, 141];
        cell.margins = table.inner_margins;
        let shapes = cell.paragraphs.iter().flat_map(|p| &p.char_shape_runs);
        let shapes: Vec<_> = shapes.map(|(_, id)| id.0 as usize).collect();
        for (paragraph, text) in cell.paragraphs.iter_mut().zip(texts) {
            paragraph.chars = text
                .chars()
                .map(|c| match c {
                    '\n' => hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK),
                    c => hwp_model::HwpChar::Text(c),
                })
                .collect();
        }
        for id in shapes {
            doc.header.char_shapes[id].base_size = 1000;
        }
        (doc, strip)
    }

    /// #969: painting wraps these cells into another number of lines than synthesis: a cell
    /// narrower than one line height wraps `AA`, and a break at the end of a paragraph paints no
    /// line. The table line has the rows synthesis measures.
    #[test]
    fn a_grown_inline_table_line_does_not_come_from_the_painted_rows() {
        for (name, size, margins, texts, line) in [
            ("narrow", (1920, 510), [400, 600], &["A", "AA"][..], 3882),
            (
                "trailing break",
                (20000, 510),
                [283, 283],
                &["A\nB\n"][..],
                5048,
            ),
        ] {
            let (doc, strip) = one_cell_document(1, size, margins, texts);
            // The bottom border, against that of the same cell with one line, which stays 1700 tall.
            let bottom = |texts| {
                let (mut doc, _) = one_cell_document(1, size, margins, texts);
                let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
                let pages =
                    layout_document(&doc, &mut store, &mut crate::RenderIssueAccumulator::new())
                        .pages;
                let commands = pages[0].items.iter().flat_map(|item| match item {
                    Item::Path { commands, .. } => commands.as_slice(),
                    _ => &[],
                });
                commands.fold(f32::MIN, |bottom, command| match command {
                    PathCmd::MoveTo(_, y) | PathCmd::LineTo(_, y) => bottom.max(*y),
                    _ => bottom,
                })
            };
            let painted = 1700 + ((bottom(texts) - bottom(&["1"])) * 100.).round() as i32;
            let measured = line - i32::from(margins[0]) - i32::from(margins[1]);
            assert_ne!(painted, measured, "setup: the painted rows of {name}");
            let (_, lines) = synthesized_lines(&doc);
            assert_eq!(lines[strip].line_height, line, "{name}");
            let next = para_geometry(&doc, &doc.sections[0].paragraphs[strip + 1]);
            let anchor = para_geometry(&doc, &doc.sections[0].paragraphs[strip]);
            let gap = ((anchor.spacing_bottom + next.spacing_top) * 100.).round() as i32;
            assert_eq!(
                table_advance(&doc, strip),
                line + lines[strip].line_spacing + gap,
                "{name}"
            );
        }
        let wrong: Vec<_> = [
            cache_differences("narrow", |filler| {
                one_cell_document(filler, (1920, 510), [400, 600], &["A", "AA"])
            }),
            cache_differences("trailing break", |filler| {
                one_cell_document(filler, (20000, 510), [283, 283], &["A\nB\n"])
            }),
        ]
        .concat();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The advance of the table paragraph of `doc` against the line synthesis gives the same table
    /// `same`, which stores what its cells are painted with: with the outer margins and the line
    /// spacing where the rule holds, and where it does not the painted rows or the line of the
    /// stored height, whichever is taller.
    fn assert_follows_rule(name: &str, doc: &Document, same: &Document, strip: usize, rule: bool) {
        let line = synthesized_lines(same).1[strip];
        let next = para_geometry(doc, &doc.sections[0].paragraphs[strip + 1]);
        let anchor = para_geometry(doc, &doc.sections[0].paragraphs[strip]);
        let gap = ((anchor.spacing_bottom + next.spacing_top) * 100.).round() as i32;
        let expected = if rule {
            line.line_height + line.line_spacing
        } else {
            let stored = &doc.sections[0].paragraphs[strip];
            let stored = crate::lineseg::inline_table_line_height(stored).expect("a height");
            (line.line_height - 2 * 283).max(stored + line.line_spacing)
        };
        assert_eq!(table_advance(doc, strip), expected + gap, "{name}");
    }

    /// #969: a cell without the own-margin flag has the margins of the table (#878), whatever it
    /// stores. Cache synthesis measures the stored ones (#1022), so a table with such a cell keeps
    /// its line (#997), and one whose cell stores what it is painted with follows the rule.
    #[test]
    fn a_grown_inline_table_keeps_its_line_where_a_cell_stores_other_margins_than_painted() {
        const OWN: u32 = hwp_model::Cell::OWN_MARGIN;
        let (small, large) = ([100, 100, 50, 50], [1200, 1200, 700, 700]);
        for (name, flag, table_margins, cell_margins, painted) in [
            ("clear, as the table", 0, large, large, large),
            ("clear, larger in the cell", 0, small, large, small),
            ("clear, smaller in the cell", 0, large, small, large),
            ("set, larger in the cell", OWN, small, large, large),
            ("set, smaller in the cell", OWN, large, small, small),
        ] {
            let document = |stored| {
                let texts = ["AAAA", "AAAA"];
                let (mut doc, strip) = one_cell_document(1, (4000, 0), [283, 283], &texts);
                let table = strip_table(&mut doc, strip);
                table.inner_margins = table_margins;
                table.cells[0].margins = stored;
                table.cells[0].list_attr = table.cells[0].list_attr & !OWN | flag;
                (doc, strip)
            };
            let (doc, strip) = document(cell_margins);
            let (same, _) = document(painted);
            assert_follows_rule(name, &doc, &same, strip, cell_margins == painted);
        }
    }

    /// #969: a cell can store less width than its column, which the widest cell of the column sets.
    /// Hangul breaks its text at the column width: in a file it saved, a cell of 13571 in a column
    /// of 23811 has lines of 22794, the column less the padding and the paragraph margins. Cache
    /// synthesis breaks it at the stored width (#1022), so a table with such a cell keeps its line
    /// (#997). A merged cell has the sum of its columns.
    #[test]
    fn a_grown_inline_table_keeps_its_line_where_a_cell_stores_less_than_its_column() {
        for (name, span, painted) in [
            ("narrower than its column", 1, 4000),
            ("narrower than its merged columns", 2, 8000),
        ] {
            let document = |width| {
                let texts = ["AAAAAA", "AAAAAA", "AAAAAA"];
                let (mut doc, strip) = one_cell_document(1, (4000, 0), [283, 283], &texts);
                let table = strip_table(&mut doc, strip);
                (table.rows, table.cols) = (2, 2);
                let mut lower = table.cells[0].clone();
                (lower.row, lower.col_span, lower.width.0) = (1, span, width);
                table.cells[0].row = 0;
                table.cells[0].paragraphs.truncate(1);
                let mut right = table.cells[0].clone();
                right.col = 1;
                table.cells.push(right);
                table.cells.push(lower);
                (doc, strip)
            };
            let (doc, strip) = document(2000);
            let (same, _) = document(painted);
            assert_follows_rule(name, &doc, &same, strip, false);
            assert_follows_rule(name, &same, &same, strip, true);
        }
    }

    /// #969: an edit clears the saved line of one paragraph. A table paragraph without a saved line
    /// follows the rule also where its neighbours keep theirs; one with a saved line keeps it.
    #[test]
    fn a_grown_inline_table_without_its_saved_line_follows_the_rule_among_saved_lines() {
        let (bare, strip) = grown_strip_document(3, 4, [283, 283]);
        let mut saved = bare.clone();
        crate::lineseg::synthesize_linesegs(
            &mut saved,
            &mut crate::FontStore::new_isolated(),
            &mut crate::RenderIssueAccumulator::new(),
        );
        let mut mixed = saved.clone();
        mixed.sections[0].paragraphs[strip].line_segs.clear();
        mixed.sections[0].paragraphs[strip + 1].line_segs.clear();
        for doc in [&bare, &mixed] {
            // The painted bottom of 7822, the margins of 566 and the line spacing of 600.
            assert_eq!(table_advance(doc, strip), 8988);
        }

        // 100 units taller than the rule: only the saved line can give this advance.
        let before = table_advance(&saved, strip);
        saved.sections[0].paragraphs[strip].line_segs[0].line_height += 100;
        saved.sections[0].paragraphs[strip + 1].line_segs[0].v_pos += 100;
        assert_eq!(table_advance(&saved, strip), before + 100);
    }

    /// #969: after these tables the next paragraph starts where it started before the rule, at the
    /// bottom of the painted rows, without the outer margins and the line spacing (#997).
    #[test]
    fn a_table_outside_the_measured_case_keeps_its_line() {
        type Change = fn(&mut Document, usize);
        let excluded: [(&str, Change); 7] = [
            ("line spacing taken from the table", |doc, strip| {
                let placement = strip_table(doc, strip).placement.as_mut();
                placement.expect("placement").affect_line_spacing = true;
            }),
            ("a caption", |doc, strip| {
                strip_table(doc, strip).caption = Some(hwp_model::Caption {
                    side: CaptionSide::Bottom,
                    direction: hwp_model::CaptionDirection::Horizontal,
                    gap: 850,
                    width: None,
                    last_width: 0,
                    paragraphs: Vec::new(),
                });
            }),
            ("an object in a cell", |doc, strip| {
                let nested = strip_table(doc, strip).clone();
                let cell = strip_table(doc, strip).cells.last_mut().expect("a cell");
                cell.paragraphs[0].controls.push(Control::Table(nested));
            }),
            ("a picture that lines measure, in a cell", |doc, strip| {
                let cell = strip_table(doc, strip).cells.last_mut().expect("a cell");
                let para = &mut cell.paragraphs[0];
                hold_a_picture(para);
                assert!(crate::lineseg::inline_picture_line_height(para).is_some());
            }),
            ("a keep rule in the section", keep_rule),
            ("a keep rule in another section", |doc, strip| {
                let mut other = doc.clone();
                keep_rule(&mut other, strip);
                doc.header = other.header;
                doc.sections.push(other.sections.remove(0));
            }),
            ("a note in the section", |doc, _| {
                let noted = hwp_convert::from_markdown("본문[^1]\n\n[^1]: 각주\n");
                let paragraph = noted.sections[0]
                    .paragraphs
                    .iter()
                    .find(|p| !footnote::collect_notes(std::slice::from_ref(p)).is_empty());
                doc.sections[0].paragraphs[1] = paragraph.expect("a paragraph with a note").clone();
            }),
        ];
        for (name, change) in excluded {
            let (mut doc, strip) = grown_strip_document(3, 4, [283, 283]);
            let grown = table_advance(&doc, strip);
            change(&mut doc, strip);
            assert_eq!(
                (
                    section_has_keeps(&doc, &doc.sections[0]),
                    !footnote::collect_notes(&doc.sections[0].paragraphs).is_empty()
                ),
                (
                    name == "a keep rule in the section",
                    name.contains("a note")
                ),
                "setup: {name}"
            );
            let expected = match name {
                "an object in a cell" => 13564,
                // The picture is 1700 taller than the line of text it replaces.
                "a picture that lines measure, in a cell" => 7822 + 1700,
                _ => 7822,
            };
            assert_ne!(expected, grown, "setup: {name}");
            assert_eq!(table_advance(&doc, strip), expected, "{name}");
        }
    }

    fn control(ctrl_id: [u8; 4], data: Vec<u8>) -> Control {
        Control::Generic(hwp_model::GenericControl {
            ctrl_id,
            data,
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })
    }

    /// What #1001 puts on the strip paragraph: a page number restart at 7 with its placement, a
    /// list number no other text of the document has, and a paragraph border on all four sides.
    fn dress_strip(doc: &mut Document, strip: usize) {
        let mut restart = vec![0u8; 8];
        restart[4..6].copy_from_slice(&7u16.to_le_bytes());
        let mut position = vec![0u8; 12];
        position[..4].copy_from_slice(&(5u32 << 8).to_le_bytes()); // Bottom center.
        position[10..12].copy_from_slice(&u16::from(b'-').to_le_bytes());

        let header = &mut doc.header;
        let level = hwp_model::NumLevel {
            start: 77,
            fmt: hwp_model::NumFmt::Digit,
            template: String::new(),
        };
        header.numbering_levels.push(vec![level; 7]);
        let side = hwp_model::BorderLine {
            line_type: 1,
            width: 1,
            color: RED,
        };
        header.border_fills.push(hwp_model::BorderFill {
            sides: [side; 4],
            ..Default::default()
        });
        let own = doc.sections[0].paragraphs[strip].para_shape.0 as usize;
        let mut shape = header.para_shapes[own].clone();
        shape.attr1 = (shape.attr1 & !(7 << 23)) | 2 << 23;
        shape.numbering_id = header.numbering_levels.len() as u16 - 1;
        shape.border_fill_id = header.border_fills.len() as u16;
        header.para_shapes.push(shape);

        let para = &mut doc.sections[0].paragraphs[strip];
        para.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
        para.controls.push(control(*b"nwno", restart));
        para.controls.push(control(*b"pgnp", position));
    }

    const RED: u32 = 0x0000_00FF;

    /// Letters of 16 pt and a space after of 24 pt for the strip's own line.
    fn enlarge_line(doc: &mut Document, strip: usize) {
        let header = &mut doc.header;
        let para = &mut doc.sections[0].paragraphs[strip];
        let mut letters = header.char_shapes[0].clone();
        letters.base_size = 1600;
        header.char_shapes.push(letters);
        let id = hwp_model::CharShapeId(header.char_shapes.len() as u16 - 1);
        para.char_shape_runs = vec![(0, id)];
        let mut shape = header.para_shapes[para.para_shape.0 as usize].clone();
        // Stored doubled.
        shape.spacing_top = 1200;
        shape.spacing_bottom = 4800;
        header.para_shapes.push(shape);
        para.para_shape = hwp_model::ParaShapeId(header.para_shapes.len() as u16 - 1);
    }

    /// Puts a control, such as a bookmark or a memo, first in the line of the strip, and first
    /// among its controls.
    fn put_before_the_table(doc: &mut Document, strip: usize, added: Control) {
        let ctrl_id = added.ctrl_id();
        let para = &mut doc.sections[0].paragraphs[strip];
        for c in &mut para.chars {
            if let hwp_model::HwpChar::ExtCtrl { ctrl_index, .. } = c {
                *ctrl_index = ctrl_index.map(|at| at + 1);
            }
        }
        para.controls.insert(0, added);
        let mark = |code| hwp_model::HwpChar::ExtCtrl {
            code,
            ctrl_id,
            payload: vec![0; 12],
            ctrl_index: Some(0),
        };
        if ctrl_id[0] == b'%' {
            let end = hwp_model::HwpChar::InlineCtrl {
                code: 4,
                payload: vec![0; 12],
            };
            para.chars.splice(0..0, [mark(3), end]);
        } else {
            para.chars.insert(0, mark(hwp_model::ctrl_char::BOOKMARK));
        }
    }

    /// The control the HWPX reader makes of an element under `hp:ctrl`.
    fn read_from_hwpx(element: &str) -> Control {
        let xml = format!(
            "<hs:sec xmlns:hs=\"s\" xmlns:hp=\"p\"><hp:p><hp:run><hp:ctrl>{element}</hp:ctrl>\
             </hp:run></hp:p></hs:sec>"
        );
        let (mut section, _) = hwpx::read::section::parse_section(&xml).expect("a section");
        section.paragraphs[0].controls.remove(0)
    }

    /// A dressed strip whose stored object height moves the table, and only the table, to the
    /// next page: its empty text line fits on the page before.
    fn dressed_strip_that_moves() -> (Document, usize) {
        let mut found = None;
        for filler in 20..40 {
            let (mut doc, strip) = strip_document(filler);
            let line_stays = {
                let anchors = anchors_of(&doc);
                !anchors.slot(0, strip).expect("strip anchor").starts_page
            };
            let placement = strip_table(&mut doc, strip).placement.as_mut();
            placement.expect("placement").height = 9000;
            dress_strip(&mut doc, strip);
            let anchors = anchors_of(&doc);
            if line_stays && anchors.slot(0, strip).expect("strip anchor").starts_page {
                found = Some((doc, strip));
            }
        }
        found.expect("a filler count at which the table moves whole and its text line fits")
    }

    /// The text of every page, item by item.
    fn page_glyphs(list: &DisplayList) -> Vec<Vec<(f32, f32, String)>> {
        list.pages
            .iter()
            .map(|page| {
                page.items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs { x, y, run } => Some((*x, *y, run.text.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    fn page_with(list: &DisplayList, text: &str) -> Vec<usize> {
        page_glyphs(list)
            .iter()
            .enumerate()
            .filter(|(_, page)| {
                let page: String = page.iter().map(|(_, _, text)| text.as_str()).collect();
                page.contains(text)
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// The bounds `[x1, y1, x2, y2]` of each red path of a page.
    fn red_paths(page: &PageList) -> Vec<[f32; 4]> {
        page.items
            .iter()
            .filter_map(|item| match item {
                Item::Path {
                    commands,
                    stroke: Some(stroke),
                    ..
                } if stroke.color == RED => {
                    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                    for command in commands {
                        if let PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) = command {
                            bounds[0] = bounds[0].min(*x);
                            bounds[1] = bounds[1].min(*y);
                            bounds[2] = bounds[2].max(*x);
                            bounds[3] = bounds[3].max(*y);
                        }
                    }
                    Some(bounds)
                }
                _ => None,
            })
            .collect()
    }

    fn laid_out(doc: &Document) -> (DisplayList, SegmentMap) {
        let mut doc = doc.clone();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut warnings = RenderIssueAccumulator::new();
        layout_document_with_segments(&doc, &mut fonts, &mut warnings)
    }

    /// #1001: the page number restart of a table-only anchor belongs to the page its table moved
    /// to. The page before keeps its own number, and has none printed: the control that places
    /// the number moved too.
    #[test]
    fn a_whole_moved_table_takes_its_page_number_restart_along() {
        let (doc, strip) = dressed_strip_that_moves();
        let (list, _) = laid_out(&doc);
        assert_eq!(list.pages.len(), 2);
        assert_eq!(page_with(&list, "- 7 -"), [1], "{:?}", page_glyphs(&list));

        // With the number placed from the first page on, the page before prints its own.
        let mut placed = doc;
        let paras = &mut placed.sections[0].paragraphs;
        let position = paras[strip].controls.pop().expect("the pgnp control");
        paras[0].controls.push(position);
        let (list, _) = laid_out(&placed);
        assert_eq!(page_with(&list, "- 1 -"), [0], "{:?}", page_glyphs(&list));
        assert_eq!(page_with(&list, "- 7 -"), [1], "{:?}", page_glyphs(&list));
    }

    /// #1001: the list marker is drawn on the page with the table, as far below the paragraph's
    /// first line top as it is when nothing moves, and the paragraph has no segment row on the
    /// page it left.
    #[test]
    fn a_whole_moved_table_takes_its_list_marker_along() {
        let marker = |list: &DisplayList| -> Vec<(usize, f32, f32)> {
            page_glyphs(list)
                .into_iter()
                .enumerate()
                .flat_map(|(index, page)| {
                    page.into_iter()
                        .filter(|(_, _, text)| text.starts_with("77"))
                        .map(move |(x, y, _)| (index, x, y))
                })
                .collect()
        };
        let (doc, strip) = dressed_strip_that_moves();
        let (list, map) = laid_out(&doc);
        let moved = marker(&list);
        assert_eq!(
            moved.iter().map(|(page, ..)| *page).collect::<Vec<_>>(),
            [1],
            "{:?}",
            page_glyphs(&list)
        );

        // The same paragraph at the top of a page of its own.
        let mut opened = doc.clone();
        opened.sections[0].paragraphs[strip].header.break_type = 4;
        let (opened, opened_map) = laid_out(&opened);
        let stays = marker(&opened);
        assert_eq!(stays.len(), 1);
        assert!(
            (moved[0].1 - stays[0].1).abs() < 0.01 && (moved[0].2 - stays[0].2).abs() < 0.01,
            "{moved:?} {stays:?}"
        );

        let rows = |map: &SegmentMap| -> Vec<_> {
            let id = crate::segment_id::paragraph_id(
                &crate::segment_id::SegmentPath {
                    section: 0,
                    indices: vec![strip],
                },
                &doc.sections[0].paragraphs[strip],
            );
            map.rows
                .iter()
                .filter(|row| row.id == id)
                .map(|row| {
                    let chars = row.chars.as_ref().map(|chars| (chars.start, chars.end));
                    (row.page, row.bbox, chars)
                })
                .collect()
        };
        assert_eq!(rows(&map), rows(&opened_map));
        assert_eq!(rows(&map).len(), 1);
    }

    /// #1001: the paragraph border is whole on the page with the table: it starts at the body
    /// top there, and nothing of it is on the page before.
    #[test]
    fn a_whole_moved_table_takes_the_top_border_along() {
        let (doc, strip) = dressed_strip_that_moves();
        let (list, _) = laid_out(&doc);
        assert_eq!(red_paths(&list.pages[0]), [] as [[f32; 4]; 0]);

        let mut opened = doc.clone();
        opened.sections[0].paragraphs[strip].header.break_type = 4;
        let (opened, _) = laid_out(&opened);
        let whole = red_paths(&opened.pages[1]);
        assert!(!whole.is_empty());
        assert_eq!(red_paths(&list.pages[1]), whole);
    }

    /// #1001: the text line of the anchor may not fit either. The paragraph then opens the next
    /// page by itself, and its restart belongs there as well.
    #[test]
    fn a_paragraph_whose_first_line_opens_a_page_restarts_the_number_there() {
        let mut checked = false;
        for filler in 20..45 {
            let (mut doc, strip) = strip_document(filler);
            dress_strip(&mut doc, strip);
            // The paragraph after the strip: one text line, no table.
            let paras = &mut doc.sections[0].paragraphs;
            let controls = paras[strip].controls.split_off(1);
            paras[strip + 1].controls.extend(controls);
            let anchors = anchors_of(&doc);
            if !anchors.slot(0, strip + 1).expect("next anchor").starts_page {
                continue;
            }
            let (list, _) = laid_out(&doc);
            assert_eq!(
                page_with(&list, "- 7 -"),
                [1],
                "filler={filler}: {:?}",
                page_glyphs(&list)
            );
            checked = true;
        }
        assert!(checked, "no filler count put the paragraph on a new page");
    }

    /// Makes the strip table a table of 60 rows in the text flow, which may split between rows:
    /// its paragraph has an empty text line of its own. An inline table never splits.
    fn let_strip_split(doc: &mut Document, strip: usize) {
        let table = strip_table(doc, strip);
        let rows = 60i32;
        let placement = table.placement.as_mut().expect("placement");
        placement.treat_as_char = false;
        placement.text_wrap = hwp_model::TextWrap::TopAndBottom;
        placement.vert_rel_to = 2;
        placement.horz_rel_to = 3;
        placement.height = rows * 2268;
        table.attr = 1;
        let first: Vec<_> = table.cells.iter().filter(|c| c.row == 0).cloned().collect();
        table.cells = (0..rows as u16)
            .flat_map(|row| {
                first.iter().cloned().map(move |mut cell| {
                    cell.row = row;
                    cell
                })
            })
            .collect();
        table.row_cell_counts = vec![first.len() as u16; rows as usize];
        table.rows = rows as u16;
    }

    /// #1001 changes the move of an inline table only. A table in the text flow is an object of
    /// its paragraph's own text line, so that line's page keeps the restart, the marker and the
    /// top border, whether the first row fits there or not.
    #[test]
    fn a_table_that_splits_leaves_its_paragraph_where_it_starts() {
        for first_row in [2268, 30_000] {
            let (mut doc, strip) = dressed_strip_that_moves();
            let_strip_split(&mut doc, strip);
            for cell in &mut strip_table(&mut doc, strip).cells {
                if cell.row == 0 {
                    cell.height = hwp_model::HwpUnit(first_row);
                }
            }
            let (list, _) = laid_out(&doc);
            assert!(list.pages.len() >= 3, "{}", list.pages.len());
            assert_eq!(page_with(&list, "- 7 -"), [0], "{first_row}");
            assert_eq!(page_with(&list, "- 8 -"), [1], "{first_row}");
            assert_eq!(page_with(&list, "77"), [0], "{first_row}");
            let slices: Vec<_> = list.pages.iter().map(red_paths).collect();
            assert!(!slices[0].is_empty(), "{first_row}");
            assert!(slices[1..].iter().any(|page| !page.is_empty()));
            // The later fragments take no top border: no box, and no level line at their top.
            for page in slices[1..].iter().filter(|page| !page.is_empty()) {
                let top = page.iter().map(|path| path[1]).fold(f32::MAX, f32::min);
                assert!(
                    page.iter()
                        .all(|path| path[0] == path[2] || (path[1] == path[3] && path[1] > top)),
                    "{page:?}"
                );
            }
        }
    }

    /// An inline table never splits. One taller than a page cannot move to a page that holds it,
    /// so it stays where its line starts, and its paragraph with it.
    #[test]
    fn an_inline_table_taller_than_a_page_stays_with_its_paragraph() {
        let (mut doc, strip) = dressed_strip_that_moves();
        let_strip_split(&mut doc, strip);
        let placement = strip_table(&mut doc, strip).placement.as_mut();
        placement.expect("placement").treat_as_char = true;
        let (list, _) = laid_out(&doc);
        assert_eq!(page_with(&list, "- 7 -"), [0]);
        assert_eq!(page_with(&list, "77"), [0]);
        assert!(!red_paths(&list.pages[0]).is_empty());
    }

    /// #1001: a table that moved is drawn like one whose paragraph starts the page: the same items
    /// in the same order (border, marker, table, page number) and the same rows, whether only the
    /// table or its empty line too had no room on the page before.
    #[test]
    fn a_moved_table_is_drawn_like_one_that_starts_the_page() {
        // Hundredths of a point: the two ways add the same lengths in another order.
        let round = |(x0, y0, x1, y1): (f32, f32, f32, f32)| {
            [x0, y0, x1, y1].map(|value| (value * 100.0).round() as i32)
        };
        let drawn = |doc: &Document, strip: usize| {
            let (list, map) = laid_out(doc);
            let items: Vec<String> = list.pages[1]
                .items
                .iter()
                .map(|item| {
                    let bounds = crate::item_bounds(item).map(round);
                    match item {
                        Item::Glyphs { run, .. } => format!("text {:?} {bounds:?}", run.text),
                        Item::Rect { .. } => format!("rect {bounds:?}"),
                        Item::Path { fill, .. } => {
                            format!("path filled={} {bounds:?}", fill.is_some())
                        }
                        _ => format!("other {bounds:?}"),
                    }
                })
                .collect();
            let strip = format!(".0.{strip}");
            let rows: Vec<String> = map
                .rows
                .iter()
                .filter(|row| row.id.contains(&strip))
                .map(|row| {
                    let bounds = row.bbox.map(|b| round((b.x0, b.y0, b.x1, b.y1)));
                    let (id, page, chars) = (&row.id, row.page, row.chars);
                    format!("{id} {page} {chars:?} {} {bounds:?}", row.item_count)
                })
                .collect();
            (list.pages.len(), items, rows)
        };
        let starts_page = |doc: &Document, strip: usize| {
            let anchors = anchors_of(doc);
            anchors.slot(0, strip).expect("strip anchor").starts_page
        };
        // The height of the grid, whether the paragraph and the table paint anything, the letter
        // size and space after of the line, and a control that prints nothing in it.
        type Case = (&'static str, i32, bool, bool, Option<Control>);
        let empty = |ctrl_id| Some(control(ctrl_id, Vec::new()));
        // A field without the command that would make it a memo.
        let Some(Control::Generic(mut field)) = empty(*b"%unk") else {
            unreachable!()
        };
        field.paragraph_lists = vec![hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![hwp_model::Paragraph {
                chars: vec![hwp_model::HwpChar::Text('F')],
                ..Default::default()
            }],
        }];
        let cases: [Case; 10] = [
            ("dressed", 9000, true, false, None),
            ("bookmark", 9000, true, false, empty(*b"bokm")),
            ("memo", 9000, true, false, empty(*b"%unk")),
            (
                "field with a list",
                9000,
                true,
                false,
                Some(Control::Generic(field)),
            ),
            (
                "index mark of a .hwpx",
                9000,
                true,
                false,
                Some(read_from_hwpx(
                    "<hp:indexmark><hp:firstKey>K</hp:firstKey></hp:indexmark>",
                )),
            ),
            (
                "page number control of a .hwpx",
                9000,
                true,
                false,
                Some(read_from_hwpx("<hp:pageNumCtrl pageStartsOn=\"ODD\"/>")),
            ),
            (
                "hidden comment of a .hwpx",
                9000,
                true,
                false,
                Some(read_from_hwpx(
                    "<hp:hiddenComment><hp:subList><hp:p><hp:run><hp:t>H</hp:t></hp:run></hp:p>\
                     </hp:subList></hp:hiddenComment>",
                )),
            ),
            ("no paint at all", 9000, false, false, None),
            (
                "no paint and a bookmark",
                9000,
                false,
                false,
                empty(*b"bokm"),
            ),
            (
                "line and space taller than the table",
                3600,
                true,
                true,
                empty(*b"bokm"),
            ),
        ];
        let mut errors = Vec::new();
        for (name, height, painted, large_text, beside) in cases {
            let mut moved = [0, 0];
            // Also starts between two whole text lines.
            for (filler, space) in
                (20..40).flat_map(|filler| [0, 1000, 2000, 3000].map(|s| (filler, s)))
            {
                let (mut doc, strip) = strip_document(filler);
                let first = &mut doc.sections[0].paragraphs[1];
                let mut shape = doc.header.para_shapes[first.para_shape.0 as usize].clone();
                shape.spacing_bottom += space;
                first.para_shape.0 = doc.header.para_shapes.len() as u16;
                doc.header.para_shapes.push(shape);
                if large_text {
                    enlarge_line(&mut doc, strip);
                }
                let line_moves = starts_page(&doc, strip);
                let table = strip_table(&mut doc, strip);
                table.placement.as_mut().expect("placement").height = height;
                for cell in &mut table.cells {
                    cell.height.0 = height;
                    if !painted {
                        cell.border_fill = hwp_model::BorderFillId(0);
                        cell.paragraphs.truncate(1);
                        cell.paragraphs[0].chars.clear();
                    }
                }
                if painted {
                    dress_strip(&mut doc, strip);
                } else {
                    table.border_fill = hwp_model::BorderFillId(0);
                }
                if !starts_page(&doc, strip) {
                    continue;
                }
                if let Some(beside) = &beside {
                    put_before_the_table(&mut doc, strip, beside.clone());
                }
                let got = drawn(&doc, strip);
                // An explicit break keeps half the space before its paragraph (rule B5). A line
                // that opens a page by itself has none (rule B11).
                let para = &mut doc.sections[0].paragraphs[strip];
                para.header.break_type |= 0x04;
                doc.header.para_shapes[para.para_shape.0 as usize].spacing_top = 0;
                let want = drawn(&doc, strip);
                assert_eq!(painted, want.1.iter().any(|item| item.contains("77")));
                assert!(!want.2.is_empty(), "the strip has rows");
                if got != want {
                    errors.push(format!(
                        "{name}, filler {filler}, line moves: {line_moves}\n got {got:?}\nwant {want:?}"
                    ));
                }
                moved[usize::from(line_moves)] += 1;
            }
            assert!(moved.iter().all(|&count| count > 0), "{name}: {moved:?}");
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }

    /// #1001: the paragraph after a table that moved starts exactly where it does when the table
    /// starts the page, so a line that just fits the page stays on it. The line of the table is
    /// taller than the table here.
    #[test]
    fn the_text_after_a_moved_table_starts_exactly_where_it_does_on_a_fresh_page() {
        let mut moved = [0, 0];
        for filler in 24..34 {
            let spaces = (0..2000).step_by(14).map(|space| (space, None));
            // #1005: and so with a line spacing of its own, tight or loose.
            let spacings = [100, 130, 200].map(Some);
            let pairs = spacings.map(|percent| (0..2000).step_by(154).map(move |s| (s, percent)));
            for (space, percent) in spaces.chain(pairs.into_iter().flatten()) {
                let (mut doc, strip) = strip_document(filler);
                enlarge_line(&mut doc, strip);
                if let Some(percent) = percent {
                    let line = doc.sections[0].paragraphs[strip].para_shape.0;
                    let shape = &mut doc.header.para_shapes[line as usize];
                    (shape.line_spacing_type, shape.line_spacing) = (0, percent);
                }
                set_table_height(&mut doc, strip, 3600);
                put_before_the_table(&mut doc, strip, control(*b"bokm", Vec::new()));
                // Other fractions of a point in the start and in the height of the line.
                let first = &mut doc.sections[0].paragraphs[1];
                let mut shape = doc.header.para_shapes[first.para_shape.0 as usize].clone();
                shape.spacing_bottom += space;
                first.para_shape.0 = doc.header.para_shapes.len() as u16;
                doc.header.para_shapes.push(shape);
                let line = doc.sections[0].paragraphs[strip].para_shape.0;
                doc.header.para_shapes[line as usize].spacing_bottom += space;
                let text = |doc: &Document| page_glyphs(&laid_out(doc).0);
                let got = text(&doc);
                if got.len() < 2 || strip_page(&doc, strip) != 1 {
                    continue;
                }
                let mut line_only = doc.clone();
                set_table_height(&mut line_only, strip, 100);
                let line_moves = strip_page(&line_only, strip) == 1;
                let para = &mut doc.sections[0].paragraphs[strip];
                para.header.break_type |= 0x04;
                doc.header.para_shapes[para.para_shape.0 as usize].spacing_top = 0;
                assert_eq!(
                    got[1],
                    text(&doc)[1],
                    "filler {filler}, space {space}, {percent:?}"
                );
                moved[usize::from(line_moves)] += 1;
            }
        }
        // The table moved alone, and its text line by itself.
        assert!(moved.iter().all(|&count| count > 0), "{moved:?}");
    }

    fn strip_page(doc: &Document, strip: usize) -> usize {
        place_of(doc, crate::segment_map::kind::TABLE, strip).0
    }

    fn put_in_two_columns(doc: &mut Document) {
        let Control::Generic(mut columns) = control(*b"cold", Vec::new()) else {
            unreachable!()
        };
        columns.column_def = Some(hwp_model::ColumnDef {
            count: 2,
            kind: 0,
            direction: 0,
            same_width: true,
            gap: 1000,
            widths: Vec::new(),
            gaps: Vec::new(),
            divider: None,
        });
        let first = &mut doc.sections[0].paragraphs[0];
        first.controls.push(Control::Generic(columns));
    }

    /// #1001: in columns too, every row of a table that moved is on the page of the table, also
    /// when nothing of it paints.
    #[test]
    fn a_moved_table_in_a_column_leaves_no_row_on_the_page_before() {
        let mut moves = 0;
        for filler in 40..90 {
            let (mut doc, strip) = strip_document(filler);
            let table = strip_table(&mut doc, strip);
            table.border_fill = hwp_model::BorderFillId(0);
            // Taller than the rows: the line fits the column and the table then leaves it.
            table.placement.as_mut().expect("placement").height = 9000;
            for cell in &mut table.cells {
                cell.border_fill = hwp_model::BorderFillId(0);
                cell.paragraphs.truncate(1);
                cell.paragraphs[0].chars.clear();
            }
            put_in_two_columns(&mut doc);
            // Wide enough for every table: only the kind of content is checked here.
            assert!(flowing_columns(&doc.sections[0], 10_000.0), "setup");
            let (_, map) = laid_out(&doc);
            if pages_of(&map, crate::segment_map::kind::TABLE, strip) != [1] {
                continue;
            }
            moves += 1;
            let strip = format!(".0.{strip}");
            let rows = map.rows.iter().filter(|row| row.id.contains(&strip));
            let left: Vec<_> = rows
                .filter(|row| row.page != 1)
                .map(|row| (&row.id, row.kind))
                .collect();
            assert!(left.is_empty(), "filler {filler}: {left:?}");
        }
        assert!(moves > 0, "no filler count moved the table");
    }

    /// `doc` with 6 pt more space before the paragraph at `index`.
    fn with_six_points_before(doc: &Document, index: usize) -> Document {
        let mut doc = doc.clone();
        let para = &mut doc.sections[0].paragraphs[index];
        let mut shape = doc.header.para_shapes[para.para_shape.0 as usize].clone();
        shape.spacing_top += 1200;
        para.para_shape.0 = doc.header.para_shapes.len() as u16;
        doc.header.para_shapes.push(shape);
        doc
    }

    /// (page, left, top) of the first row of a kind that the paragraph at `index` has.
    fn place_of(doc: &Document, kind: &str, index: usize) -> (usize, f32, f32) {
        let (_, map) = laid_out(doc);
        let end = format!(".0.{index}");
        let row = map
            .rows
            .iter()
            .find(|row| row.kind == kind && row.id.contains(&end))
            .expect("row");
        let area = row.bbox.expect("box");
        (row.page, area.x0, area.y0)
    }

    /// The places of the paragraph before the table at `strip`, of the table and of the
    /// paragraph after it.
    fn places_around(doc: &Document, strip: usize) -> [(usize, f32, f32); 3] {
        use crate::segment_map::kind::{PARA, TABLE};
        [
            place_of(doc, PARA, strip - 1),
            place_of(doc, TABLE, strip),
            place_of(doc, PARA, strip + 1),
        ]
    }

    fn set_table_height(doc: &mut Document, strip: usize, height: i32) {
        let table = strip_table(doc, strip);
        table.placement.as_mut().expect("placement").height = height;
        table
            .cells
            .iter_mut()
            .for_each(|cell| cell.height.0 = height);
    }

    /// #1001: a table that leaves its column starts at the top of the next one, without the space
    /// before its paragraph, as in the saved lines. So does the paragraph after it.
    #[test]
    fn a_table_that_leaves_its_column_drops_its_space_before() {
        let (mut next_column, mut next_page, mut saved) = (0, 0, 0);
        for filler in 20..90 {
            let (mut plain, strip) = strip_document(filler);
            set_table_height(&mut plain, strip, 9000);
            put_in_two_columns(&mut plain);
            let mut spaced = with_six_points_before(&plain, strip);
            assert!(flowing_columns(&spaced.sections[0], 10_000.0), "setup");

            let [before, table, after] = places_around(&spaced, strip);
            let [_, plain_table, plain_after] = places_around(&plain, strip);
            if table.2 >= before.2 || (table.0, table.1) != (plain_table.0, plain_table.1) {
                continue;
            }
            if table.0 == before.0 {
                next_column += 1;
            } else {
                next_page += 1;
            }
            assert!(
                (table.2 - plain_table.2).abs() < 0.01,
                "{filler}: {table:?} {plain_table:?}"
            );
            assert!(
                (after.2 - plain_after.2).abs() < 0.01,
                "{filler}: {after:?} {plain_after:?}"
            );

            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut spaced);
            let mut warnings = crate::RenderIssueAccumulator::new();
            crate::lineseg::synthesize_linesegs(&mut spaced, &mut fonts, &mut warnings);
            // The saved lines may put one body line more in a column, so the table can stay there.
            let at = |index: usize| spaced.sections[0].paragraphs[index].line_segs[0].v_pos;
            if at(strip) < at(strip - 1) {
                assert_eq!(at(strip), 0, "{filler}");
                saved += 1;
            }
        }
        assert!(
            next_column > 0 && next_page > 0 && saved > 0,
            "{next_column} {next_page} {saved}"
        );
    }

    /// #1001: only the table drops that space. A picture after a column break keeps it, also when it
    /// does not fit in the column before.
    #[test]
    fn a_picture_after_a_column_break_keeps_its_space_before() {
        for filler in 1..60 {
            let (mut plain, strip) = strip_document(filler);
            let para = &mut plain.sections[0].paragraphs[strip];
            hold_a_picture(para);
            let Control::Picture(picture) = &mut para.controls[0] else {
                unreachable!()
            };
            picture.height.0 = 9000;
            para.header.break_type |= 0x08;
            put_in_two_columns(&mut plain);
            let spaced = with_six_points_before(&plain, strip);
            assert!(flowing_columns(&spaced.sections[0], 10_000.0), "setup");

            let after = |doc: &Document| place_of(doc, crate::segment_map::kind::PARA, strip + 1);
            let (plain, spaced) = (after(&plain), after(&spaced));
            assert_eq!((spaced.0, spaced.1), (plain.0, plain.1), "{filler}");
            assert!(
                (spaced.2 - plain.2 - 6.0).abs() < 0.01,
                "{filler}: {spaced:?} {plain:?}"
            );
        }
    }

    /// #1001: a table that an explicit column break puts at the top of a column keeps its space
    /// before, as in the saved lines.
    #[test]
    fn a_table_after_a_column_break_keeps_its_space_before() {
        for filler in [3, 30] {
            let (mut plain, strip) = strip_document(filler);
            set_table_height(&mut plain, strip, 9000);
            plain.sections[0].paragraphs[strip].header.break_type |= 0x08;
            put_in_two_columns(&mut plain);
            let spaced = with_six_points_before(&plain, strip);
            let [_, table, after] = places_around(&spaced, strip);
            let [_, plain_table, plain_after] = places_around(&plain, strip);
            assert!((table.2 - plain_table.2 - 6.0).abs() < 0.01, "{table:?}");
            assert!((after.2 - plain_after.2 - 6.0).abs() < 0.01, "{after:?}");
            let saved = |doc: &Document| synthesized_lines(doc).1[strip].v_pos;
            assert_eq!(saved(&spaced) - saved(&plain), 600);
        }
    }

    /// #1001: a table that fits in the next column without its space before goes there, and does
    /// not skip the column.
    #[test]
    fn a_table_that_fits_the_next_column_without_its_space_goes_there() {
        let mut next_column = 0;
        for filler in 1..40 {
            let (mut plain, strip) = strip_document(filler);
            let Control::SectionDef(def) = &mut plain.sections[0].paragraphs[0].controls[0] else {
                unreachable!()
            };
            let page = def.page.as_mut().expect("page definition");
            let margins = page.margin_top.0
                + page.margin_bottom.0
                + page.margin_header.0
                + page.margin_footer.0;
            page.height.0 = margins + 50_000;
            set_table_height(&mut plain, strip, 49_500);
            put_in_two_columns(&mut plain);
            let spaced = with_six_points_before(&plain, strip);
            assert!(flowing_columns(&spaced.sections[0], 10_000.0), "setup");

            let [before, table, _] = places_around(&spaced, strip);
            let [_, expected, _] = places_around(&plain, strip);
            assert_eq!((table.0, table.1), (expected.0, expected.1), "{filler}");
            assert!((table.2 - expected.2).abs() < 0.01, "{filler}");
            next_column += usize::from(table.0 == before.0 && table.1 > before.1);
        }
        assert!(next_column > 0);
    }

    /// #1001: a table drops the space before it also when the line spacing above it already passed
    /// the end of the page, so that no page stays empty.
    #[test]
    fn a_table_after_a_full_page_starts_the_next_one() {
        let (mut doc, strip) = strip_document(1);
        let Control::SectionDef(def) = &mut doc.sections[0].paragraphs[0].controls[0] else {
            unreachable!()
        };
        let page = def.page.as_mut().expect("page definition");
        let margins =
            page.margin_top.0 + page.margin_bottom.0 + page.margin_header.0 + page.margin_footer.0;
        page.height.0 = margins + 50_000;
        // The first table takes the page with its line spacing, the second one all but 5 pt.
        set_table_height(&mut doc, strip, 49_600);
        let second = doc.sections[0].paragraphs[strip].clone();
        doc.sections[0].paragraphs.insert(strip + 1, second);
        set_table_height(&mut doc, strip + 1, 49_500);
        let spaced = with_six_points_before(&doc, strip + 1);
        let table = |doc: &Document, at| place_of(doc, crate::segment_map::kind::TABLE, at);
        let first = table(&spaced, strip);
        assert_eq!(table(&spaced, strip + 1).0, first.0 + 1);
        assert_eq!(table(&spaced, strip + 1), table(&doc, strip + 1));
    }

    /// #1001: controls that print nothing do not keep that space, and a printed hyphen does, in a
    /// kept paragraph as well.
    #[test]
    fn only_a_line_that_is_its_table_drops_the_space_before() {
        let mut moves = 0;
        for filler in 20..50 {
            for (code, kept) in [(None, 0.0), (Some(*b"bokm"), 0.0), (Some(*b"    "), 6.0)] {
                let (mut plain, strip) = strip_document(filler);
                set_table_height(&mut plain, strip, 9000);
                match code {
                    Some(id) if id == *b"bokm" => {
                        put_before_the_table(&mut plain, strip, control(id, Vec::new()));
                    }
                    Some(_) => plain.sections[0].paragraphs[strip].chars.insert(
                        0,
                        hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::HYPHEN),
                    ),
                    None => {}
                }
                let para = &mut plain.sections[0].paragraphs[strip];
                let mut shape = plain.header.para_shapes[para.para_shape.0 as usize].clone();
                shape.attr1 |= 1 << 18;
                para.para_shape.0 = plain.header.para_shapes.len() as u16;
                plain.header.para_shapes.push(shape);
                let spaced = with_six_points_before(&plain, strip);
                let [before, table, after] = places_around(&spaced, strip);
                let [_, plain_table, plain_after] = places_around(&plain, strip);
                if table.0 == before.0 || table.0 != plain_table.0 {
                    continue;
                }
                moves += 1;
                let gaps = [table.2 - plain_table.2, after.2 - plain_after.2];
                assert!(
                    gaps.iter().all(|gap| (gap - kept).abs() < 0.01),
                    "{filler} {code:?}: {gaps:?}"
                );
            }
        }
        assert!(moves > 3, "{moves}");
    }

    /// #1001: a table in a paragraph that keeps its lines together drops that space too, in one
    /// column, and its saved line is at the top of the page.
    #[test]
    fn a_kept_table_that_leaves_its_page_drops_its_space_before() {
        let mut moves = 0;
        for filler in 20..50 {
            let (mut plain, strip) = strip_document(filler);
            set_table_height(&mut plain, strip, 9000);
            let mut spaced = with_six_points_before(&plain, strip);
            for doc in [&mut plain, &mut spaced] {
                let para = &mut doc.sections[0].paragraphs[strip];
                let mut shape = doc.header.para_shapes[para.para_shape.0 as usize].clone();
                shape.attr1 |= 1 << 18;
                para.para_shape.0 = doc.header.para_shapes.len() as u16;
                doc.header.para_shapes.push(shape);
            }
            let [before, table, after] = places_around(&spaced, strip);
            let [_, plain_table, plain_after] = places_around(&plain, strip);
            if table.0 == before.0 || table.0 != plain_table.0 {
                continue;
            }
            moves += 1;
            assert!(
                (table.2 - plain_table.2).abs() < 0.01,
                "{filler}: {table:?} {plain_table:?}"
            );
            assert!(
                (after.2 - plain_after.2).abs() < 0.01,
                "{filler}: {after:?} {plain_after:?}"
            );

            let mut fonts = crate::fonts::tests::isolated_layout_font(&mut spaced);
            let mut warnings = crate::RenderIssueAccumulator::new();
            crate::lineseg::synthesize_linesegs(&mut spaced, &mut fonts, &mut warnings);
            let at = |index: usize| spaced.sections[0].paragraphs[index].line_segs[0].v_pos;
            assert_eq!(at(strip), 0, "{filler}");
        }
        assert!(moves > 0);
    }

    /// #1001: a table of the second column that moves to the next page is drawn in that column,
    /// and the border of its paragraph with it.
    #[test]
    fn a_moved_border_stays_in_the_column_of_its_table() {
        let mut checked = false;
        for filler in 40..90 {
            let (mut doc, strip) = strip_document(filler);
            let placement = strip_table(&mut doc, strip).placement.as_mut();
            placement.expect("placement").height = 9000;
            dress_strip(&mut doc, strip);
            put_in_two_columns(&mut doc);
            let (list, _) = laid_out(&doc);
            // The marker's x and the border's left edge, both on the last page.
            let Some(page) = list.pages.get(1) else {
                continue;
            };
            let marker = page.items.iter().find_map(|item| match item {
                Item::Glyphs { x, run, .. } if run.text.starts_with("77") => Some(*x),
                _ => None,
            });
            let Some(marker) = marker.filter(|x| *x > page.width_pt / 2.0) else {
                continue;
            };
            let red = red_paths(page);
            let left = red.iter().map(|path| path[0]).fold(f32::MAX, f32::min);
            let right = red.iter().map(|path| path[2]).fold(f32::MIN, f32::max);
            assert!(
                left > page.width_pt / 2.0 && left <= marker && marker < right,
                "filler={filler}: {marker} {red:?}"
            );
            checked = true;
        }
        assert!(
            checked,
            "no filler count moved the table out of the second column"
        );
    }

    /// #1001: a control that hides the page number moves with the table as its restart does. The
    /// page before keeps its number, the table's page prints none and counts as 7.
    #[test]
    fn a_hidden_page_number_moves_with_the_table() {
        let (mut doc, strip) = dressed_strip_that_moves();
        let paras = &mut doc.sections[0].paragraphs;
        let position = paras[strip].controls.pop().expect("the pgnp control");
        let Control::Generic(mut hide) = position.clone() else {
            unreachable!()
        };
        hide.ctrl_id = *b"pghd";
        hide.data = (1u32 << 5).to_le_bytes().to_vec();
        paras[strip].controls.push(Control::Generic(hide));
        paras[0].controls.push(position);
        paras[strip + 1].header.break_type = 4;
        // Beside this control the table is as tall as its rows, not as its object.
        for cell in &mut strip_table(&mut doc, strip).cells {
            cell.height = hwp_model::HwpUnit(9000);
        }
        let (list, _) = laid_out(&doc);
        assert_eq!(list.pages.len(), 3);
        assert_eq!(page_with(&list, "77"), [1]);
        assert_eq!(page_with(&list, "- 1 -"), [0], "{:?}", page_glyphs(&list));
        assert_eq!(page_with(&list, "- 7 -"), [] as [usize; 0]);
        assert_eq!(page_with(&list, "- 8 -"), [2], "{:?}", page_glyphs(&list));
    }

    /// #1001: each part of the paragraph moves by itself, without help from the other two.
    #[test]
    fn a_whole_moved_table_takes_each_part_along_alone() {
        let (doc, strip) = dressed_strip_that_moves();
        let shape = doc.sections[0].paragraphs[strip].para_shape.0 as usize;
        let mut number = doc.clone();
        number.header.para_shapes[shape].attr1 &= !(7 << 23);
        number.header.para_shapes[shape].border_fill_id = 0;
        let (number, _) = laid_out(&number);
        assert_eq!(page_with(&number, "- 7 -"), [1]);
        assert_eq!(page_with(&number, "77"), [] as [usize; 0]);

        let mut marker = doc.clone();
        marker.header.para_shapes[shape].border_fill_id = 0;
        marker.sections[0].paragraphs[strip].controls.truncate(1);
        let (marker, _) = laid_out(&marker);
        assert_eq!(page_with(&marker, "77"), [1]);

        let mut border = doc.clone();
        border.header.para_shapes[shape].attr1 &= !(7 << 23);
        border.sections[0].paragraphs[strip].controls.truncate(1);
        let (border, _) = laid_out(&border);
        let (all, _) = laid_out(&doc);
        assert!(red_paths(&border.pages[0]).is_empty());
        assert_eq!(red_paths(&border.pages[1]), red_paths(&all.pages[1]));
    }

    /// #1001 changes the preview of a paragraph without saved lines only. A saved line says where
    /// its paragraph is, so the page of that line keeps the restart, the marker and the border.
    #[test]
    fn a_saved_line_keeps_its_page_state_when_the_table_moves() {
        let (mut doc, strip) = dressed_strip_that_moves();
        let placement = |doc: &mut Document, height: i32| {
            let placement = strip_table(doc, strip).placement.as_mut();
            placement.expect("placement").height = height;
        };
        placement(&mut doc, 1000);
        let line = anchors_of(&doc).slot(0, strip).expect("strip anchor").v_pos;
        placement(&mut doc, 9000);
        // With a saved line the height of the grid decides whether the table moves.
        for cell in &mut strip_table(&mut doc, strip).cells {
            cell.height.0 = 9000;
        }
        doc.sections[0].paragraphs[strip].line_segs = vec![hwp_model::LineSeg {
            text_start: 0,
            v_pos: line,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: 42520,
            flags: 0x0006_0000,
        }];
        let (list, map) = laid_out(&doc);
        assert_eq!(pages_of(&map, crate::segment_map::kind::TABLE, strip), [1]);
        assert_eq!(page_with(&list, "- 7 -"), [0]);
        assert_eq!(page_with(&list, "77"), [0]);
        // The border goes around the table, not around the line.
        let borders: Vec<bool> = list
            .pages
            .iter()
            .map(|p| !red_paths(p).is_empty())
            .collect();
        assert_eq!(borders, [false, true]);
    }

    /// The pages of the rows of `kind` that belong to body paragraph `para`.
    fn pages_of(map: &SegmentMap, kind: &str, para: usize) -> Vec<usize> {
        let own = format!(".0.{para}");
        map.rows
            .iter()
            .filter(|row| row.kind == kind)
            .filter(|row| row.id.ends_with(&own) || row.id.contains(&format!("{own}.")))
            .map(|row| row.page)
            .collect()
    }

    /// #1001: a character that prints is text of the line, so the line keeps its place and its
    /// source range when the table moves.
    #[test]
    fn a_printed_hyphen_beside_the_table_keeps_its_source_range() {
        let (mut doc, strip) = dressed_strip_that_moves();
        let hyphen = hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::HYPHEN);
        doc.sections[0].paragraphs[strip].chars.insert(0, hyphen);
        let (_, map) = laid_out(&doc);
        assert_eq!(pages_of(&map, crate::segment_map::kind::TABLE, strip), [1]);
        let own = format!(".0.{strip}");
        let ranges: Vec<_> = map
            .rows
            .iter()
            .filter(|row| row.kind == crate::segment_map::kind::PARA && row.id.ends_with(&own))
            .filter_map(|row| row.chars.map(|chars| (row.page, chars.start, chars.end)))
            .collect();
        assert_eq!(ranges, [(0, 0, 1)]);
    }

    /// #1001: a bookmark in the line of a table that moved is on the page of the table.
    #[test]
    fn a_bookmark_beside_the_table_moves_with_it() {
        let (mut doc, strip) = dressed_strip_that_moves();
        // The height of the grid decides for a line that holds a bookmark.
        for cell in &mut strip_table(&mut doc, strip).cells {
            cell.height.0 = 9000;
        }
        put_before_the_table(&mut doc, strip, control(*b"bokm", Vec::new()));
        let (_, map) = laid_out(&doc);
        assert_eq!(pages_of(&map, crate::segment_map::kind::TABLE, strip), [1]);
        assert_eq!(
            pages_of(&map, crate::segment_map::kind::BOOKMARK, strip),
            [1]
        );
    }
}

#[cfg(test)]
mod page_layers_tests {
    use super::*;

    #[test]
    fn the_caption_pre_measure_never_charges_past_its_allowance() {
        let doc = hwp_convert::from_markdown(
            "| a | b | c |\n|---|---|---|\n| d | e | f |\n| g | h | i |\n| j | k | l |\n",
        );
        let cap = Caption {
            side: CaptionSide::Bottom,
            direction: hwp_model::CaptionDirection::Horizontal,
            gap: 850,
            width: None,
            last_width: 0,
            paragraphs: doc.sections[0].paragraphs.clone(),
        };
        let page = PageList {
            width_pt: 595.0,
            height_pt: 842.0,
            items: Vec::new(),
        };
        let mut store = FontStore::new_isolated();
        let (_, unbounded) = measure_caption_height(&doc, &mut store, &page, &cap, 300.0, None);
        assert!(unbounded > 2, "setup: the caption draws {unbounded} items");
        for allowance in 0..unbounded {
            let (_, charged) =
                measure_caption_height(&doc, &mut store, &page, &cap, 300.0, Some(allowance));
            assert!(
                charged <= allowance,
                "allowance {allowance}: the measure charged {charged}"
            );
        }
    }

    #[test]
    fn bg_inserted_appends_and_shifts_only_the_fills_at_or_after_the_insert() {
        let mut layers = PageLayers::default();
        // The common case: each slice appends after the earlier ones.
        layers.bg_inserted(2, 1);
        layers.bg_inserted(5, 2);
        assert_eq!(layers.bg_fills, vec![2, 5, 6]);
        // An insert before existing fills shifts them and keeps the list sorted.
        layers.bg_inserted(3, 2);
        assert_eq!(layers.bg_fills, vec![2, 3, 4, 7, 8]);
        // An insert at a fill's own index pushes that fill right.
        layers.bg_inserted(2, 1);
        assert_eq!(layers.bg_fills, vec![2, 3, 4, 5, 8, 9]);
        layers.bg_inserted(0, 0);
        assert_eq!(layers.bg_fills, vec![2, 3, 4, 5, 8, 9]);
    }
}

#[cfg(test)]
mod merged_cell_growth_tests {
    use super::*;
    use hwp_model::{BorderFillId, Cell, HwpUnit, LineSeg, Paragraph};

    const ROW: i32 = 1000 + 141 + 141;

    /// `cells` as (first row, row span, last line `v_pos`), each cell in its own column. Rows are
    /// stored one line tall, as a cacheless source gives them.
    fn table(rows: u16, cells: &[(u16, u16, i32)]) -> Table {
        let cells: Vec<_> = cells
            .iter()
            .enumerate()
            .map(|(col, &(row, row_span, v_pos))| Cell {
                list_attr: 0,
                col: col as u16,
                row,
                col_span: 1,
                row_span,
                width: HwpUnit(5000),
                height: HwpUnit(ROW * i32::from(row_span)),
                margins: [141; 4],
                border_fill: BorderFillId::default(),
                header_tail: Vec::new(),
                paragraphs: vec![Paragraph {
                    line_segs: vec![LineSeg {
                        text_start: 0,
                        v_pos,
                        line_height: 1000,
                        text_height: 1000,
                        baseline_gap: 850,
                        line_spacing: 600,
                        col_start: 0,
                        seg_width: 4700,
                        flags: 0,
                    }],
                    ..Default::default()
                }],
            })
            .collect();
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr: 0,
            rows,
            cols: cells.len() as u16,
            cell_spacing: 0,
            inner_margins: [141; 4],
            row_cell_counts: vec![1; usize::from(rows)],
            border_fill: BorderFillId::default(),
            table_tail: Vec::new(),
            cells,
            caption: None,
            extras: Vec::new(),
        }
    }

    /// #912: the body flow saved to `.hwp` and the renderer give a table with merged cells the
    /// same height, whatever order the cells come in.
    #[test]
    fn rows_grown_by_merged_cells_match_the_synthesized_table_height() {
        let doc = hwp_convert::from_markdown("Body\n");
        let page = PageList {
            width_pt: 595.0,
            height_pt: 842.0,
            items: Vec::new(),
        };
        let singles = [(0, 1, 0), (1, 1, 0), (2, 1, 0)];
        let need = 8000 + ROW;
        for (merged, expected) in [
            (vec![(0, 2, 8000)], need + ROW),
            (vec![(0, 2, 8000), (1, 2, 8000)], need + ROW),
            (vec![(0, 3, 8000), (0, 2, 8000)], need + ROW),
            (vec![(0, 3, 1000)], 3 * ROW),
        ] {
            let mut cells = merged.clone();
            cells.extend(singles);
            let table = table(3, &cells);
            let mut store = FontStore::new();
            let rendered = measured_table_height(&doc, &mut store, &page, &table, 400.0, None, &[]);
            // 566 is the space the body flow adds below a table.
            let synthesized = crate::lineseg::table_height(&table) - 566;
            assert_eq!(synthesized, expected, "{merged:?}");
            assert!(
                (rendered * 100.0 - expected as f32).abs() < 1.0,
                "{merged:?}: rendered {rendered} pt, synthesized {synthesized}"
            );
        }
    }

    /// Cells of a table Hangul saved or drew: (first row, row span, stored height).
    type Shape<'a> = &'a [(u16, u16, i32)];

    /// Rows of 20, 2 and 20 mm; no cell starts and ends in the middle one.
    const STAGGERED: Shape = &[(0, 2, 6236), (2, 1, 5669), (0, 1, 5669), (1, 2, 6236)];

    /// `shape` as an inline table. A cell with a text entry (its index, last line `v_pos`) holds a
    /// saved line, the others nothing. The rows' bottoms as drawn, and the synthesized height.
    fn drawn_and_synthesized(rows: u16, shape: Shape, text: &[(usize, i32)]) -> (Vec<i32>, i32) {
        let table = inline_table(rows, shape, text);
        let synthesized = crate::lineseg::uncached_inline_table_height(&table).expect("inline");
        (drawn(&table), synthesized)
    }

    fn inline_table(rows: u16, shape: Shape, text: &[(usize, i32)]) -> Table {
        let lines: Vec<_> = shape.iter().map(|&(row, span, _)| (row, span, 0)).collect();
        let mut table = table(rows, &lines);
        table.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            ..Default::default()
        });
        table.inner_margins = [141, 141, 140, 140];
        for (index, (cell, &(_, _, height))) in table.cells.iter_mut().zip(shape).enumerate() {
            cell.height = HwpUnit(height);
            cell.margins = table.inner_margins;
            match text.iter().find(|&&(at, _)| at == index) {
                Some(&(_, v_pos)) => cell.paragraphs[0].line_segs[0].v_pos = v_pos,
                None => cell.paragraphs.clear(),
            }
        }
        table
    }

    /// The rows' bottoms as the renderer draws them.
    fn drawn(table: &Table) -> Vec<i32> {
        drawn_with(&mut FontStore::new(), table)
    }

    fn drawn_with(store: &mut FontStore, table: &Table) -> Vec<i32> {
        // The heights are remembered by address, and another table may have had this one's.
        store.measured_cells.clear();
        let doc = hwp_convert::from_markdown("Body\n");
        let page = PageList {
            width_pt: 595.0,
            height_pt: 842.0,
            items: Vec::new(),
        };
        let (col_w, row_h, row_stored, _) = table_grid(table, 400.0);
        let (row_h, _, _) = measure_table_rows(
            &doc,
            store,
            &page,
            table,
            &col_w,
            &row_stored,
            row_h,
            false,
            &[],
            &[],
            None,
        );
        prefix_sums(&row_h, 0.0)[1..]
            .iter()
            .map(|bottom| (bottom * 100.0).round() as i32)
            .collect()
    }

    /// #1011: a row that no single-row cell sizes gets the height the merged cells leave it, not
    /// the average of the other rows. The first two are Hangul 12.30.0's drawn borders, the last
    /// two the object heights in tables it saved (issue-610 of the local corpus).
    #[test]
    fn rows_only_merged_cells_size_follow_their_stored_heights() {
        let chained: Shape = &[
            (0, 2, 4819),
            (2, 3, 5385),
            (0, 1, 4252),
            (1, 3, 1700),
            (4, 1, 4252),
            (0, 3, 5669),
            (3, 2, 4535),
        ];
        let saved_27: Shape = &[
            (0, 1, 3715),
            (1, 1, 1582),
            (2, 1, 3037),
            (3, 1, 3037),
            (4, 1, 3902),
            (5, 1, 3230),
            (6, 1, 13224),
            (7, 1, 6398),
            (8, 1, 2450),
            (24, 1, 1483),
            (25, 1, 3366),
            (26, 1, 3964),
            (8, 2, 3429),
            (9, 2, 2549),
            (9, 3, 2550),
            (10, 3, 3429),
            (11, 3, 2549),
            (12, 3, 2549),
            (13, 5, 3429),
            (14, 2, 2549),
            (15, 2, 2549),
            (16, 3, 2450),
            (17, 3, 2450),
            (18, 3, 3429),
            (19, 3, 2549),
            (20, 3, 2549),
            (21, 3, 3428),
            (21, 4, 4911),
            (22, 3, 3531),
            (23, 2, 3530),
        ];
        // The last row's text ends at 15400, below its stored 7876.
        let saved_12: Shape = &[
            (11, 1, 7876),
            (0, 1, 1280),
            (2, 1, 2056),
            (3, 1, 1490),
            (4, 1, 1280),
            (5, 1, 8611),
            (6, 1, 1490),
            (7, 1, 1280),
            (8, 1, 8230),
            (9, 1, 1490),
            (10, 1, 1280),
            (0, 2, 1889),
            (1, 2, 2738),
        ];
        let lines_everywhere = |shape: Shape| (0..shape.len()).map(|i| (i, 0)).collect::<Vec<_>>();
        for (rows, shape, last, height) in [
            (3, STAGGERED, 0, 11905),
            (5, chained, 0, 10204),
            (27, saved_27, 0, 64082),
            (12, saved_12, 14400, 44849),
        ] {
            let mut lines = lines_everywhere(shape);
            lines[0].1 = last;
            for text in [&lines[..1], &lines[..]] {
                let (bottoms, synthesized) = drawn_and_synthesized(rows, shape, text);
                assert_eq!(bottoms.last(), Some(&height), "{rows} rows: {bottoms:?}");
                assert_eq!(synthesized, height, "{rows} rows");
            }
        }
        let bottoms = |rows, shape| drawn_and_synthesized(rows, shape, &[]).0;
        assert_eq!(bottoms(3, STAGGERED), [5669, 6236, 11905]);
        assert_eq!(bottoms(5, chained), [4252, 4819, 5669, 5952, 10204]);
    }

    /// Text that needs more than the stored heights grows the rows once, in the order of the
    /// synthesis (#1011): a row its own text grew already serves the merged cells over it.
    #[test]
    fn text_grows_rows_only_merged_cells_size_as_the_synthesis_does() {
        for (text, expected) in [
            // The lower merged cell needs 7000 + 1000 + 280.
            ([(3, 7000)], [5669, 6236, 13949]),
            // The first row needs 9000 + 1000 + 280, more than the upper merged cell stores.
            ([(2, 9000)], [10280, 10280, 16516]),
        ] {
            let (bottoms, synthesized) = drawn_and_synthesized(3, STAGGERED, &text);
            assert_eq!(bottoms, expected, "{text:?}");
            assert_eq!(synthesized, expected[2], "{text:?}");
        }
    }

    /// An edit clears the saved lines of the paragraph it changes. A merged cell over a
    /// merged-only row still makes room for that paragraph (#1011).
    #[test]
    fn a_partly_cached_merged_cell_makes_room_for_its_edited_paragraph() {
        let mut table = inline_table(3, STAGGERED, &[(3, 7000)]);
        assert_eq!(drawn(&table), [5669, 6236, 13949]);
        table.cells[3].paragraphs.push(Paragraph {
            chars: "edited".chars().map(hwp_model::HwpChar::Text).collect(),
            ..Default::default()
        });
        let bottoms = drawn(&table);
        assert!(bottoms[2] >= 13949 + 1000, "{bottoms:?}");
    }

    /// The drawing and the synthesis measure some cell contents differently. A table with one of
    /// them keeps the rows it had before #1011 in both: the drawn row that only merged cells
    /// cover is the average of the others. The same content outside the columns, or a break that
    /// text follows, does not count.
    #[test]
    fn content_the_synthesis_does_not_measure_keeps_the_fallback_rows() {
        let object = |ctrl_id: [u8; 4]| hwp_model::HwpChar::ExtCtrl {
            code: 11,
            ctrl_id,
            payload: vec![0; 12],
            ctrl_index: Some(0),
        };
        let generic = |ctrl_id| {
            Control::Generic(hwp_model::GenericControl {
                ctrl_id,
                data: Vec::new(),
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: None,
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            })
        };
        let nested = Control::Table(inline_table(1, &[(0, 1, 8504)], &[]));
        let text = hwp_model::HwpChar::Text('a');
        let line_break = hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK);
        let para_break = hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::PARA_BREAK);
        let field_end = hwp_model::HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::FIELD_END,
            payload: vec![0; 12],
        };
        for (name, chars, controls, fallback) in [
            ("table", vec![object(*b"tbl ")], vec![nested], true),
            (
                "shape",
                vec![object(*b"gso ")],
                vec![generic(*b"gso ")],
                true,
            ),
            (
                "equation",
                vec![object(*b"eqed")],
                vec![generic(*b"eqed")],
                true,
            ),
            (
                "chart",
                vec![object(*b"chrt")],
                vec![generic(*b"chrt")],
                true,
            ),
            (
                "break",
                vec![text.clone(), line_break.clone()],
                vec![],
                true,
            ),
            (
                "break before the marks a file adds",
                vec![text.clone(), line_break.clone(), field_end, para_break],
                vec![],
                true,
            ),
            ("break before text", vec![line_break, text], vec![], false),
        ] {
            let mut table = inline_table(3, STAGGERED, &[(0, 0)]);
            table.cells[0].paragraphs[0].chars = chars;
            table.cells[0].paragraphs[0].controls = controls;
            let mut outside = table.clone();
            let rows = if fallback {
                [5669, 11338, 17007]
            } else {
                [5669, 6236, 11905]
            };
            assert_eq!(drawn(&table), rows, "{name}");
            let synthesized = crate::lineseg::uncached_inline_table_height(&table);
            assert_eq!(
                synthesized,
                Some(if fallback { 12620 } else { 11905 }),
                "{name}"
            );

            let mut moved = outside.cells[0].clone();
            outside.cells[0].paragraphs[0].chars.clear();
            outside.cells[0].paragraphs[0].controls.clear();
            moved.col = outside.cols;
            outside.cells.push(moved);
            assert_eq!(drawn(&outside), [5669, 6236, 11905], "{name} outside");
            let synthesized = crate::lineseg::uncached_inline_table_height(&outside);
            assert_eq!(synthesized, Some(11905), "{name} outside");
        }
    }

    /// Every table of 3 rows and up to 4 cells with a row that only merged cells size: the cell
    /// order changes neither the drawn rows nor the synthesized height, and both agree (#1011).
    /// The needs pass the stored height by 1.01, 1.61 and 0.11 pt: with the 1 pt tolerance of rows
    /// that all have their own height, the second would count only when it comes before the first.
    #[test]
    fn rows_only_merged_cells_size_do_not_depend_on_the_cell_order() {
        const SPANS: [(u16, u16); 6] = [(0, 1), (1, 1), (2, 1), (0, 2), (1, 2), (0, 3)];
        const LAST_LINES: [i32; 3] = [4490, 4550, 4400];
        let mut store = FontStore::new_isolated();
        let mut tables = 0;
        // Each digit in base 6 is one cell, so every order of the same cells comes up.
        for cells in 2..=4u32 {
            for code in 0..6u32.pow(cells) {
                let kinds: Vec<_> = (0..cells)
                    .map(|at| (code / 6u32.pow(at) % 6) as usize)
                    .collect();
                if !kinds.is_sorted() {
                    continue;
                }
                let shape: Vec<_> = kinds
                    .iter()
                    .map(|&kind| (SPANS[kind].0, SPANS[kind].1, 5669))
                    .collect();
                let text: Vec<_> = (0..shape.len())
                    .map(|at| (at, LAST_LINES[at % 3]))
                    .collect();
                let mut table = inline_table(3, &shape, &text);
                // A row no cell covers is drawn at 0 and synthesized as a line of text.
                let covered = |row| {
                    let mut spans = shape.iter();
                    spans.any(|&(first, span, _)| (first..first + span).contains(&row))
                };
                if !(0..3).all(covered) || !crate::lineseg::merged_only_rows(&table).contains(&true)
                {
                    continue;
                }
                tables += 1;
                let mut expected = None;
                for order in 0..24usize {
                    // The factorial digits of `order` pick one permutation each.
                    let mut left = table.cells.clone();
                    left.sort_by_key(|cell| cell.col);
                    let mut digits = order;
                    let mut ordered = Vec::new();
                    while !left.is_empty() {
                        ordered.push(left.remove(digits % left.len()));
                        digits /= left.len() + 1;
                    }
                    table.cells = ordered;
                    let bottoms = drawn_with(&mut store, &table);
                    let synthesized = crate::lineseg::uncached_inline_table_height(&table);
                    assert_eq!(synthesized, bottoms.last().copied(), "{shape:?} {order}");
                    let expected = expected.get_or_insert_with(|| bottoms.clone());
                    assert_eq!(&bottoms, expected, "{shape:?} {order}");
                }
            }
        }
        assert!(tables > 50, "setup: {tables} tables");
    }

    /// A cell that starts outside the columns is not drawn, so it sizes no row in the drawn grid
    /// or in the synthesis, and does not give a merged-only row a height of its own (#1011).
    #[test]
    fn a_cell_outside_the_columns_sizes_no_row() {
        for (row, row_span) in [(0, 1), (1, 1), (0, 2), (1, 2)] {
            let mut table = inline_table(3, STAGGERED, &[]);
            let mut outside = table.cells[0].clone();
            (outside.col, outside.row, outside.row_span) = (table.cols, row, row_span);
            outside.height = HwpUnit(20000);
            table.cells.push(outside);
            assert_eq!(drawn(&table), [5669, 6236, 11905], "{row} {row_span}");
            let synthesized = crate::lineseg::uncached_inline_table_height(&table);
            assert_eq!(synthesized, Some(11905), "{row} {row_span}");
        }
        // Its saved lines do not keep a merged cell from counting its stored height either (#987).
        let shape: Shape = &[(0, 1, 2000), (1, 1, 2000), (0, 2, 9000), (0, 1, 2000)];
        let mut table = inline_table(2, shape, &[(3, 0)]);
        let saved = drawn(&table);
        table.cells[3].col = table.cols;
        assert_ne!(saved.last(), Some(&9000), "setup: the saved line counts");
        assert_eq!(drawn(&table).last(), Some(&9000));
    }

    /// A row is sized by merged cells only when no other cell starts there and one of them stores
    /// a height. Spans and rows past the grid come from untrusted files.
    #[test]
    fn only_rows_without_another_height_take_the_merged_cells_heights() {
        let merged_only = |rows, shape: &[(u16, u16, i32)]| {
            let lines: Vec<_> = shape.iter().map(|&(row, span, _)| (row, span, 0)).collect();
            let mut table = table(rows, &lines);
            for (cell, &(_, _, height)) in table.cells.iter_mut().zip(shape) {
                cell.height = HwpUnit(height);
            }
            crate::lineseg::merged_only_rows(&table)
        };
        assert_eq!(merged_only(3, STAGGERED), [false, true, false]);
        assert_eq!(merged_only(2, &[(0, 2, 0)]), [false, false]);
        assert_eq!(merged_only(2, &[(0, 1, 0), (0, 2, 900)]), [false, true]);
        assert_eq!(
            merged_only(3, &[(1, u16::MAX, 900), (9, 2, 900), (9, 1, 900)]),
            [false, true, true]
        );
        // A merged cell outside the columns is not drawn, so its rows keep their fallback height.
        let mut table = inline_table(3, STAGGERED, &[]);
        table.cells[0].col = table.cols;
        table.cells[3].col = u16::MAX;
        assert_eq!(crate::lineseg::merged_only_rows(&table), [false; 3]);
    }
}

#[cfg(test)]
mod text_box_inset_tests {
    use super::text_box_inset;

    /// `f32` puts some of these widths just under 8.0, and then the text lost its side margins.
    #[test]
    fn margins_that_leave_exactly_8_pt_hold() {
        for side in 0..=6000u16 {
            let inset = |left_over: u16| {
                let box_width = f32::from(2 * side + left_over) / 100.0;
                text_box_inset(Some([side, side, 0, 0]), box_width)
            };
            assert_eq!(inset(800).0, f32::from(side) / 100.0, "{side}");
            assert_eq!(inset(799).0, 0.0, "{side}");
        }
    }
}
