//! Synthesize line layout (PARA_LINE_SEG) for authored documents originating from Markdown/HWPX.
//!
//! Hangul 5.1.x renders body text at zero height without line-layout caches,
//! producing black bars, blank content or corruption. One-line-per-paragraph synthesis
//! causes overlap and collapsed heights in multiline paragraphs and long table cells.
//! Measure character widths with font shaping (shape_range), wrap greedily at body width,
//! and generate one PARA_LINE_SEG per line. Body v_pos starts at the page or
//! column region. Cell v_pos is cumulative.
//!
//! Accurate wrapping requires the same font as Hangul (HCR Batang).

use hwp_model::{CaptionSide, Control, Document, HwpChar, LineSeg, Paragraph, Section, Table};
use std::collections::HashMap;

use crate::fonts::FontStore;
use crate::issues::RenderIssueAccumulator;
use crate::layout::cached_tab_advance;
use crate::shape::{InlineItem, glyph_source_sequences, source_has_no_break_space};

/// Contexts excluded from the plain-body section-start spacing rule.
/// Hangul 12.30.0 saved a paragraph-anchored floating table host with no added space-before
/// (#570). Pictures, GSOs and unknown placement remain conservative exclusions, not measured claims.
pub(crate) fn hosts_floating_body_object(para: &Paragraph) -> bool {
    para.controls.iter().any(|control| match control {
        Control::Table(table) => table.placement.as_ref().is_none_or(|p| !p.treat_as_char),
        Control::Picture(picture) => !picture.treat_as_char,
        Control::Generic(generic) if generic.ctrl_id == *b"gso " => {
            crate::gso::parse_gso_box(&generic.data).is_none_or(|b| !b.treat_as_char())
        }
        _ => false,
    })
}

/// Fixed vertical table-block padding in HWPUNIT, added by genuine Hangul to the whole table.
/// It is the sum of the default outer margins (283 + 283, #954). An inline table without a saved
/// line uses its own margins instead ([`uncached_inline_table_line_height`]).
///
/// Measurements of the genuine first-paragraph sample (5.1.1.0) and work_report.hwp (5.0.2.4)
/// both yield table advance minus summed row heights = 566 (2.0mm is 566.93 HWPUNIT).
/// It stays constant regardless of table top/bottom margins (141 each) or cell side margins,
/// so treat it as table-specific outer padding added once, separately from row heights.
const TABLE_BLOCK_PADDING: i32 = 566;

/// One page's body box in HWPUNIT: the paper less its top and bottom margins and its header and
/// footer bands. Both paginating paths read the sums from here, so the cache and the renderer
/// cannot drift on where the body ends (#423).
pub(crate) struct BodyBox {
    /// Paper top edge to body top edge: the top margin plus the header band.
    pub(crate) top_hu: i32,
    /// Bottom margin plus footer band: subtract this from the paper height to reach the body
    /// bottom.
    pub(crate) bottom_hu: i32,
    /// Body height, at least one HWPUNIT.
    pub(crate) height_hu: i32,
}

/// `paper_height_hu` is the paper extent the caller paginates on: the renderer passes the
/// landscape-resolved height, the body cache its page height.
pub(crate) fn body_box(page: &hwp_model::PageDef, paper_height_hu: i32) -> BodyBox {
    let top_hu = page.margin_top.0 + page.margin_header.0;
    let bottom_hu = page.margin_bottom.0 + page.margin_footer.0;
    BodyBox {
        top_hu,
        bottom_hu,
        height_hu: paper_height_hu
            .saturating_sub(top_hu)
            .saturating_sub(bottom_hu)
            .max(1),
    }
}

/// Synthesize line layout for the whole authored document, including body and table-cell paragraphs.
/// Native HWP5 sources without keep constraints retain their base cursor path. The base path
/// still restarts its cursor at an explicit page break, as genuine caches do.
/// To match Hangul's line breaks, store must have HCR Batang loaded.
///
/// Floating tables and kept groups read their anchors from the prepass. If that pass did not finish
/// (a page or display-item budget stop, or a paragraph it never visited), the section is laid
/// out by the base cursor path instead and reports `anchor_prepass_incomplete`: default zero
/// anchors are never published as measured positions (#426).
pub fn synthesize_linesegs(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) {
    synthesize_linesegs_inner(doc, store, warnings, None, &BodyFlow::default(), None);
}

/// One section's body flow continues at a caller-supplied cursor instead of restarting at the
/// section top: an edited HWP5 document keeps the saved caches of the paragraphs before the edit,
/// so the re-synthesized suffix has to start where that prefix ends (#462).
#[derive(Clone, Copy, Debug)]
pub struct BodySeed {
    pub section: usize,
    /// Body paragraph index the cursor applies to.
    pub paragraph: usize,
    /// Page-relative cursor the paragraph's flow starts from, in HWPUNIT: the kept prefix's bottom.
    /// The paragraph's own space-before is added by the walk, as for any other paragraph.
    pub v_pos_hu: i32,
}

/// The cursor the walk below carries past one body paragraph, in HWPUNIT: the paragraph's entry
/// position plus the tables it anchors when it has any (text cannot follow a table at the line
/// cursor, which is what Hangul flags as corruption), otherwise `line_cursor`, the position
/// `compute_linesegs` left the caller at; plus the paragraph's space-after.
///
/// `line_cursor` is passed in rather than re-derived from the committed segs on purpose: the
/// serialized `line_spacing` is `max(advance - base, 0)`, so `v_pos + line_height + line_spacing`
/// reads back `max(base, advance)`. With FIXED spacing below the base line, or FIXED 0, that is not
/// the advance the synthesizer committed, and re-deriving it would change unseeded synthesis
/// (HWPX/markdown -> HWP) that this rule is not allowed to touch (#509).
fn body_cursor(entry_v_pos: i32, line_cursor: i32, table_total: i32, space_after: i32) -> i32 {
    let bottom = if table_total > 0 {
        entry_v_pos.saturating_add(table_total)
    } else {
        line_cursor
    };
    bottom.saturating_add(space_after)
}

/// The anchor line of a paragraph that holds nothing but one inline (treat-as-char) table, as
/// Hangul saves it (#644, rule B11): the line is as tall as the table object plus its outer top and
/// bottom margins, and keeps the paragraph's own line spacing, so the next paragraph starts at
/// `v_pos + line_height + line_spacing` plus the paragraph spacing. Measured over 315 genuine
/// table-only anchor paragraphs: the advance held in 315 of 315, the height in 300 (the rest are
/// large multi-row tables whose saved line is taller than the object; unexplained). Returns the
/// object block height, or `None` when the paragraph is not that shape.
///
/// This takes the stored object height, which Hangul keeps current in the files it saves. A table
/// without a saved line follows [`uncached_inline_table_line_height`].
pub(crate) fn inline_table_line_height(para: &Paragraph) -> Option<i32> {
    let (_, (height, top, bottom)) = inline_table_anchor(para)?;
    (height > 0).then(|| height.saturating_add(top).saturating_add(bottom))
}

/// The same line for a table without a saved line (#954, [`uncached_inline_table_height`]). `None`
/// also when the table is taller than the body: Hangul's height is not measured there, so the
/// caller keeps the stored object height ([`inline_table_line_height`]).
fn uncached_inline_table_line_height(para: &Paragraph, body_height: i32) -> Option<i32> {
    let (table, _) = inline_table_anchor(para)?;
    uncached_inline_table_height(table).filter(|&height| height <= body_height)
}

/// Use the same #954 row and caption measurement as the writer before a
/// column change. HWPX may have no nested lines yet. Measure those on a
/// temporary anchor, keeping saved cell lines and the document unchanged.
pub(crate) fn region_table_height(
    doc: &Document,
    para: &Paragraph,
    width: i32,
    height: i32,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> Option<i32> {
    let (table, _) = inline_table_anchor(para)?;
    let mut measured;
    let anchor = if table
        .cells
        .iter()
        .flat_map(|c| &c.paragraphs)
        .chain(table.caption.iter().flat_map(|c| &c.paragraphs))
        .any(|p| p.line_segs.is_empty())
    {
        measured = para.clone();
        fill_nested(
            &mut measured,
            ListBody {
                width,
                measured: false,
            },
            doc,
            store,
            warnings,
            ListCaches::KeepMeasured,
        );
        &measured
    } else {
        para
    };
    uncached_inline_table_line_height(anchor, height)
}

/// The line of a body paragraph without a saved line whose inline table outgrew its stored height
/// (#969): the height [`region_table_height`] gives it, outer margins included, as cache synthesis
/// writes it. `None` where the table did not grow, so that a stored height above the rows stays a
/// floor in the preview, and for a table taller than the body.
///
/// ponytail: these keep the line they had, listed in #997: a table with a caption, with spacing
/// taken from its line, with any object in a cell, or with a cell painted with other margins or
/// another width than it stores ([`paints_what_it_stores`]). So does every table of a document with
/// a keep rule and of a section with notes, which the caller leaves out.
pub(crate) fn grown_inline_table_line(
    doc: &Document,
    para: &Paragraph,
    width: i32,
    height: i32,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> Option<i32> {
    let (table, _) = inline_table_anchor(para)?;
    let stored = inline_table_line_height(para)?;
    let placement = table.placement.as_ref()?;
    if placement.affect_line_spacing
        || table.caption.is_some()
        || holds_object(table)
        || !paints_what_it_stores(table)
    {
        return None;
    }
    region_table_height(doc, para, width, height, store, warnings).filter(|&line| line > stored)
}

/// Whether every cell is painted with the margins and the width it stores. Cache synthesis measures
/// with the stored ones and the preview paints [`hwp_model::Cell::resolved_margins`] and
/// [`crate::layout::table_col_widths`], so the two can break the text of any other cell differently
/// (#1022).
fn paints_what_it_stores(table: &Table) -> bool {
    let defaults = table.default_cell_margins();
    let columns = crate::layout::table_col_widths(table, table.cols.max(1).into(), 0.0);
    let mut cells = table.cells.iter().filter(|cell| in_columns(table, cell));
    cells.all(|cell| {
        let columns = columns.iter().skip(cell.col.into());
        let width: f32 = columns.take(cell.col_span.into()).sum();
        cell.margins == cell.resolved_margins(defaults)
            && cell.width.0 == (width * 100.0).round() as i32
    })
}

/// The height an inline table without a saved line takes in its line (#954): the sum of its rows,
/// each as tall as its stored cells or its text, the cell spacing counted once per row plus one,
/// the table's own outer top and bottom margins, and a caption above or below with its gap. A caption
/// below with horizontal text reaches to the bottom of its last line, over all its lines and
/// paragraphs, as a file saved by Hangul has it. One above, or one with vertical text, counts only
/// while it is one line: several lines of those were not measured (#994). The stored object height is not used: Hangul replaces it whether
/// it is smaller or larger than the rows. A caption beside the table adds nothing. The nested
/// caches of the table must be filled first. `None` for a table that is not inline.
///
/// A cell's synthesized lines are only as tall as its text. A table with an object in a cell
/// therefore keeps its stored object height as a minimum, a fallback and not a measured rule.
pub(crate) fn uncached_inline_table_height(table: &Table) -> Option<i32> {
    let (stored, top, bottom) = inline_table_object_extent(table)?;
    let floor = if holds_unmeasured_object(table) {
        stored
    } else {
        0
    };
    let spacing = i32::from(table.cell_spacing).saturating_mul(i32::from(table.rows) + 1);
    let caption = table
        .caption
        .as_ref()
        .filter(|caption| matches!(caption.side, CaptionSide::Top | CaptionSide::Bottom))
        .filter(|caption| {
            (caption.side == CaptionSide::Bottom
                && caption.direction == hwp_model::CaptionDirection::Horizontal)
                || matches!(&caption.paragraphs[..], [text] if text.line_segs.len() == 1)
        })
        .and_then(|caption| Some((caption.gap, caption.paragraphs.last()?)))
        .map_or(0, |(gap, text)| {
            para_line_block(text).saturating_add(gap.max(0))
        });
    Some(
        table_rows_height(table, true)
            .saturating_add(spacing)
            .max(floor)
            .saturating_add(top)
            .saturating_add(bottom)
            .saturating_add(caption),
    )
}

/// The first object of a cell paragraph whose height its synthesized lines do not include: a
/// nested table, a chart, an equation, a drawing of a `.hwp`, or a picture other than the one
/// [`inline_picture_line_height`] measures. Compose refuses such an object in a section with
/// several columns, where the next region would start inside the table (#881, #1000).
pub fn unmeasured_cell_object(para: &Paragraph) -> Option<&Control> {
    para.controls.iter().find(|control| match control {
        Control::Table(_) => true,
        Control::Picture(_) => inline_picture_line_height(para).is_none(),
        // ponytail: a chart of an `.hwpx` has its own id, and so do its shapes, which this does not
        // see. Compose puts no shape in a cell; add the shape ids with the row heights of #1000.
        Control::Generic(g) => g.chart.is_some() || matches!(&g.ctrl_id, b"gso " | b"eqed"),
        Control::SectionDef(_) => false,
    })
}

/// Whether a cell holds an object of [`unmeasured_cell_object`]. Cells the renderer leaves out
/// ([`in_columns`]) do not count.
fn holds_unmeasured_object(table: &Table) -> bool {
    let mut cells = table.cells.iter().filter(|cell| in_columns(table, cell));
    cells.any(|cell| {
        let mut paragraphs = cell.paragraphs.iter();
        paragraphs.any(|para| unmeasured_cell_object(para).is_some())
    })
}

/// Whether a cell holds any object, a picture that [`inline_picture_line_height`] measures
/// included. Cells the renderer leaves out ([`in_columns`]) do not count.
fn holds_object(table: &Table) -> bool {
    let mut cells = table.cells.iter().filter(|cell| in_columns(table, cell));
    cells.any(|cell| {
        let mut paragraphs = cell.paragraphs.iter();
        paragraphs.any(|para| has_object_char(para) || unmeasured_cell_object(para).is_some())
    })
}

/// Whether a paragraph holds an object. The object character stands for all of them: tables,
/// charts, equations, shapes and form fields have no common control id.
fn has_object_char(para: &Paragraph) -> bool {
    para.chars.iter().any(|c| {
        matches!(c, hwp_model::HwpChar::ExtCtrl { code, .. }
            if *code == hwp_model::ctrl_char::OBJECT)
    })
}

/// Whether a cell paragraph holds an object other than the picture [`inline_picture_line_height`]
/// measures.
fn has_unmeasured_object(para: &Paragraph) -> bool {
    has_object_char(para) && inline_picture_line_height(para).is_none()
}

/// The body height of a section's pages in HWPUNIT, at least 1.
fn section_body_height(section: &Section) -> i32 {
    section
        .section_def()
        .and_then(|d| d.page.as_ref())
        .map_or(75686, |pg| body_box(pg, pg.paper().1).height_hu)
        .max(1)
}

/// Gives the table of a prepass copy the object height of [`uncached_inline_table_line_height`],
/// so layout, which reads the stored height, places the following paragraphs below the same line.
fn store_uncached_object_height(para: &mut Paragraph, body_height: i32) {
    let Some(line) = uncached_inline_table_line_height(para, body_height) else {
        return;
    };
    for control in &mut para.controls {
        if let Control::Table(table) = control
            && let Some(placement) = &mut table.placement
        {
            let [_, _, top, bottom] = placement.out_margins;
            placement.height = line
                .saturating_sub(i32::from(top))
                .saturating_sub(i32::from(bottom));
        }
    }
}

/// The table of a paragraph that holds nothing but one inline table, with its object extent
/// ([`inline_table_object_extent`]).
fn inline_table_anchor(para: &Paragraph) -> Option<(&Table, (i32, i32, i32))> {
    let mut tables = para.controls.iter().filter_map(|c| match c {
        Control::Table(t) => Some(t),
        _ => None,
    });
    let table = tables.next()?;
    if tables.next().is_some()
        || para.chars.iter().any(|c| match c {
            hwp_model::HwpChar::Text(_) => true,
            // A line break or tab makes the paragraph more than one table line, which
            // synthesis (one saved line) and layout must both leave to the ordinary path.
            hwp_model::HwpChar::CharCtrl(code) => *code == hwp_model::ctrl_char::LINE_BREAK,
            hwp_model::HwpChar::InlineCtrl { code, .. } => *code == hwp_model::ctrl_char::TAB,
            _ => false,
        })
        || para.controls.iter().any(|c| {
            !matches!(c, Control::Table(_) | Control::SectionDef(_))
                && !matches!(&c.ctrl_id(), b"cold" | b"pgnp" | b"nwno")
        })
    {
        return None;
    }
    Some((table, inline_table_object_extent(table)?))
}

/// The anchor line's spacing when the table's "affect line spacing" bit (object attr bit 2) is
/// set: Hangul then applies the paragraph's percentage line spacing to the table line's own
/// height rather than the font's (the Hangul re-save of the #620 T4 strip: block 2268 at 160%
/// saved `line_spacing` 1360 = 2268 * 60 / 100). With the bit clear, the anchor uses the
/// font-based spacing. The B11 corpus had 315 HWP5 and 451 HWPX inline tables with the bit
/// clear. Both inline tables in each public parity source have it set. `None` leaves the
/// synthesized spacing alone (bit clear, or not a percentage mode).
fn inline_table_affected_spacing(doc: &Document, para: &Paragraph, block: i32) -> Option<i32> {
    let table = para.controls.iter().find_map(|c| match c {
        Control::Table(t) => Some(t),
        _ => None,
    })?;
    let affects = match &table.placement {
        Some(placement) => placement.affect_line_spacing,
        None => table
            .common_data
            .get(0..4)
            .is_some_and(|b| u32::from_le_bytes(b.try_into().unwrap()) & 0b100 != 0),
    };
    if !affects {
        return None;
    }
    let kind = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |p| p.line_spacing_type);
    (kind == 0).then(|| {
        paragraph_advance(doc, para, block)
            .saturating_sub(block)
            .max(0)
    })
}

/// Height plus line spacing of a table-only inline anchor line (rule B11), as both the synthesized
/// cache and the cacheless layout cursor advance it. `None` when the paragraph is not that shape.
pub(crate) fn inline_table_line_advance(doc: &Document, para: &Paragraph) -> Option<i32> {
    let block = inline_table_line_height(para)?;
    Some(block.saturating_add(inline_table_line_spacing(doc, para, block)))
}

/// The line spacing of a table-only inline anchor line `block` tall.
fn inline_table_line_spacing(doc: &Document, para: &Paragraph, block: i32) -> i32 {
    inline_table_affected_spacing(doc, para, block).unwrap_or_else(|| {
        let metrics = paragraph_metrics(doc, para);
        metrics.advance.saturating_sub(metrics.height).max(0)
    })
}

/// `(height, outer top, outer bottom)` of an inline table's object box: the placement for
/// HWPX/authored tables, the object-common payload (HWP 5.0 §4.3.9 table 69: attr, vertical and
/// horizontal offset, width, height, z-order, outer margins left/right/top/bottom) for HWP5 ones.
pub(crate) fn inline_table_object_extent(table: &Table) -> Option<(i32, i32, i32)> {
    if let Some(placement) = &table.placement {
        if !placement.treat_as_char {
            return None;
        }
        let height = if placement.height > 0 {
            placement.height
        } else {
            // The HWP5 writer's grid rule (`table_grid_totals`): the per-row maximum over
            // every single-row cell, summed, so a merged column-0 cell cannot under-count.
            let mut rows = vec![0i32; usize::from(table.rows.max(1))];
            for c in table.cells.iter().filter(|c| c.row_span == 1) {
                if let Some(h) = rows.get_mut(usize::from(c.row)) {
                    *h = (*h).max(c.height.0);
                }
            }
            rows.iter().fold(0i32, |sum, h| sum.saturating_add(*h))
        };
        return Some((
            height,
            i32::from(placement.out_margins[2]),
            i32::from(placement.out_margins[3]),
        ));
    }
    let data = &table.common_data;
    let u32_at = |o: usize| {
        data.get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let u16_at = |o: usize| {
        data.get(o..o + 2)
            .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
    };
    if u32_at(0)? & 1 == 0 {
        return None;
    }
    Some((
        u32_at(16)? as i32,
        i32::from(u16_at(28)?),
        i32::from(u16_at(30)?),
    ))
}

/// [`body_cursor`] measured from a paragraph's saved record, for a caller continuing a flow from
/// kept caches: the saved first line stands for the entry position, and the tables are measured
/// from their saved nested caches, which is what the renderer draws for that kept paragraph.
///
/// A saved record carries no separate advance field, so the line cursor is reconstructed as
/// `v_pos + line_height + line_spacing` of the last line. That is the only reading a saved cache
/// offers, and it is exact for every mode but FIXED spacing below the base line, which a genuine
/// record cannot express without also losing the committed position (#509).
///
/// This is the body reading: a table-only inline anchor follows rule B11 (#644). Nested paragraph
/// lists use [`saved_list_cursor`], since B11 was measured on body anchors only (#410).
pub fn saved_body_cursor(paragraph: &Paragraph, space_after: i32) -> Option<i32> {
    saved_cursor(paragraph, space_after, true)
}

/// [`saved_body_cursor`] for a kept paragraph inside a nested list (a cell, caption or text
/// box): the pre-#644 reading, with no B11 line advance.
fn saved_list_cursor(paragraph: &Paragraph, space_after: i32) -> Option<i32> {
    saved_cursor(paragraph, space_after, false)
}

fn saved_cursor(paragraph: &Paragraph, space_after: i32, body: bool) -> Option<i32> {
    let entry = paragraph.line_segs.first()?;
    let table_total = paragraph
        .controls
        .iter()
        .filter_map(|control| match control {
            Control::Table(table) => Some(table_height(table)),
            _ => None,
        })
        .fold(0i32, |total, height| total.saturating_add(height));
    let last = paragraph.line_segs.last()?;
    let line_cursor = last
        .v_pos
        .saturating_add(last.line_height)
        .saturating_add(last.line_spacing);
    // A kept table anchor keeps the table inside its own line block: genuine records store the
    // extent in the anchor line's height, which can end below the summed cell heights (a 4412 HU
    // table under a 5100 HU line in the #462 fixture). Resuming at the smaller of the two would
    // start the next paragraph inside the line the output keeps (#509).
    let line_bottom = last.v_pos.saturating_add(last.line_height);
    // A table-only inline anchor (rule B11, #644) advances by its line height plus line spacing;
    // the measured block counts only when the cell grid outgrew the object (an edited cell),
    // exactly as the synthesizer decides it.
    if body && let Some(block) = inline_table_line_height(paragraph) {
        let grid = table_total.saturating_sub(TABLE_BLOCK_PADDING);
        let table_total = if grid > block { table_total } else { 0 };
        // Floor at the block: an anchor ahwp saved before #644 kept the font line height, and
        // the next paragraph must still clear its table. A no-op on genuine caches, whose line
        // is at least the block (315 of 315).
        return Some(body_cursor(
            entry.v_pos,
            line_cursor,
            table_total
                .max(block)
                .max(line_cursor.saturating_sub(entry.v_pos)),
            space_after,
        ));
    }
    Some(
        body_cursor(entry.v_pos, line_cursor, table_total, space_after)
            .max(line_bottom.saturating_add(space_after)),
    )
}

/// [`synthesize_linesegs`] with body-flow seeds, so an edited document can re-synthesize only the
/// paragraphs after an edit while keeping the genuine caches before it (#462). A seeded paragraph
/// starts at its seed; an explicit page break in that paragraph still restarts the page.
pub fn synthesize_linesegs_seeded(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    flow: &BodyFlow<'_>,
) {
    synthesize_linesegs_inner(doc, store, warnings, None, flow, None);
}

/// Immutable source match for one edited body paragraph. Moved/new paragraphs have no
/// same-position source cache and must establish a new flow (#540 G3).
#[derive(Clone, Copy, Debug)]
pub struct NativeBodyCache<'a> {
    pub original: Option<&'a Paragraph>,
    pub unchanged: bool,
    /// Position-independent unchanged source candidate, used only to recognise a floating host.
    /// This never permits a shifted paragraph to enter the #585 verbatim-keep path.
    pub floating_original: Option<&'a Paragraph>,
    /// First stored position of this source paragraph's successor, even if the edited successor
    /// is new or changed. This is a source offset, not a floating-table pagination formula (#590).
    pub successor_v_pos: Option<i32>,
}

fn native_floating_host<'a>(source: NativeBodyCache<'a>) -> Option<&'a Paragraph> {
    source
        .floating_original
        .or_else(|| source.original.filter(|_| source.unchanged))
        .filter(|p| {
            !p.line_segs.is_empty()
                && p.line_segs.iter().all(|line| line.seg_width == 0)
                && p.controls.iter().any(|c| match c {
                    Control::Table(t) => t.placement.as_ref().is_some_and(|p| !p.treat_as_char),
                    _ => false,
                })
        })
}

/// A host delta belongs to one source page/column. Any boundary or overflowing line makes
/// this whole paragraph use ordinary synthesis from the pending body cursor instead (#590 F1).
fn native_translation_fits(
    original: &Paragraph,
    delta: i32,
    mut previous_v: i32,
    content_h: i32,
) -> bool {
    original.line_segs.iter().all(|line| {
        let continues = line.flags & 3 == 0 && line.v_pos > previous_v;
        previous_v = line.v_pos;
        continues
            && i64::from(line.v_pos) + i64::from(delta) + i64::from(line.line_height)
                <= i64::from(content_h)
    })
}

fn translated_native_lines(original: &Paragraph, delta: i32) -> Vec<LineSeg> {
    original
        .line_segs
        .iter()
        .map(|line| LineSeg {
            v_pos: line.v_pos.saturating_add(delta),
            ..*line
        })
        .collect()
}

/// #590 ruling: carry the source successor offset, without guessing the table's page split.
/// The main loop adds the next paragraph's top spacing, so remove it from this cursor once.
fn native_floating_cursor(
    source: NativeBodyCache<'_>,
    delta: i32,
    next_top: i32,
    line_cursor: i32,
    space_after: i32,
) -> i32 {
    source.successor_v_pos.map_or_else(
        || line_cursor.saturating_add(space_after),
        |next| next.saturating_add(delta).saturating_sub(next_top),
    )
}

struct NativeBodyWalk<'a, 'b> {
    source: &'a [Vec<NativeBodyCache<'b>>],
    kept: Vec<(usize, usize)>,
}

/// Native edit synthesis with source-aware body preservation. Source metadata is in
/// section/paragraph order. Return the body indices whose complete source records the writer
/// should retain. A moved unchanged zero-width floating host instead translates source successor
/// caches until the next edit, source page/column boundary or body-height limit (#590); these
/// are not returned as verbatim records. Nested lists
/// keep the existing seam policy, and authored synthesis is unchanged.
pub fn synthesize_native_linesegs_seeded(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    flow: &BodyFlow<'_>,
    source: &[Vec<NativeBodyCache<'_>>],
) -> Vec<(usize, usize)> {
    let mut native = NativeBodyWalk {
        source,
        kept: Vec::new(),
    };
    synthesize_linesegs_inner(doc, store, warnings, None, flow, Some(&mut native));
    native.kept
}

fn body_cache_extent(lines: &[LineSeg]) -> Option<i64> {
    let first = lines.first()?;
    let last = lines.last()?;
    Some(
        i64::from(last.v_pos) + i64::from(last.line_height) + i64::from(last.line_spacing)
            - i64::from(first.v_pos),
    )
}

fn same_native_list_caches(original: &[Paragraph], current: &[Paragraph]) -> bool {
    original.len() == current.len()
        && original.iter().zip(current).all(|(a, b)| {
            a.line_segs == b.line_segs && same_native_control_extents(&a.controls, &b.controls)
        })
}

fn same_native_caption(a: Option<&hwp_model::Caption>, b: Option<&hwp_model::Caption>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.side == b.side
                && a.direction == b.direction
                && a.gap == b.gap
                && a.width == b.width
                && a.last_width == b.last_width
                && same_native_list_caches(&a.paragraphs, &b.paragraphs)
        }
        _ => false,
    }
}

// Unknown raw object/context changes cannot establish equal extent. Keep the prior reflow
// in those cases rather than interpreting opaque headers or a new geometry rule (#509).
fn same_native_control_extents(original: &[Control], current: &[Control]) -> bool {
    original.len() == current.len()
        && original.iter().zip(current).all(|(a, b)| match (a, b) {
            (Control::SectionDef(a), Control::SectionDef(b)) => a == b,
            (Control::Table(a), Control::Table(b)) => {
                a.common_data == b.common_data
                    && a.placement == b.placement
                    && a.table_tail == b.table_tail
                    && a.extras == b.extras
                    && a.attr == b.attr
                    && a.cell_spacing == b.cell_spacing
                    && table_height(a) == table_height(b)
                    && a.cells.len() == b.cells.len()
                    && a.cells.iter().zip(&b.cells).all(|(a, b)| {
                        a.width == b.width
                            && a.height == b.height
                            && a.margins == b.margins
                            && a.list_attr == b.list_attr
                            && a.header_tail == b.header_tail
                            && same_native_list_caches(&a.paragraphs, &b.paragraphs)
                    })
                    && same_native_caption(a.caption.as_ref(), b.caption.as_ref())
            }
            (Control::Picture(a), Control::Picture(b)) => {
                a.common_data == b.common_data
                    && a.extras == b.extras
                    && a.effects_raw == b.effects_raw
                    && a.width == b.width
                    && a.height == b.height
                    && a.treat_as_char == b.treat_as_char
                    && a.vert_offset == b.vert_offset
                    && a.horz_offset == b.horz_offset
                    && same_native_caption(a.caption.as_ref(), b.caption.as_ref())
            }
            (Control::Generic(a), Control::Generic(b)) => {
                a.ctrl_id == b.ctrl_id
                    && a.data == b.data
                    && a.raw_children == b.raw_children
                    && a.extras == b.extras
                    && a.equation == b.equation
                    && a.container_box == b.container_box
                    && a.gso_shapes.len() == b.gso_shapes.len()
                    && a.gso_shapes
                        .iter()
                        .zip(&b.gso_shapes)
                        .all(|(a, b)| a.w == b.w && a.h == b.h)
                    && a.paragraph_lists.len() == b.paragraph_lists.len()
                    && a.paragraph_lists
                        .iter()
                        .zip(&b.paragraph_lists)
                        .all(|(a, b)| {
                            a.header_data == b.header_data
                                && same_native_list_caches(&a.paragraphs, &b.paragraphs)
                        })
                    && same_native_caption(a.caption.as_ref(), b.caption.as_ref())
            }
            _ => false,
        })
}

// Match the existing page/column-aware forward relation, not absolute position equality.
// Source backsteps represent an existing implicit boundary; a new shifted line must not
// place the next same-page source cache inside its synthesized block (#540 G3).
fn native_body_suffix_fits(
    original: &Paragraph,
    next: Option<NativeBodyCache<'_>>,
    synthesized_bottom: i64,
) -> bool {
    let Some(next) = next else {
        return true;
    };
    if !next.unchanged {
        return true;
    }
    let Some(saved) = next.original else {
        return false;
    };
    let Some(first) = saved.line_segs.first() else {
        return false;
    };
    let source_boundary = saved.header.break_type & 0x0c != 0
        || first.flags & 3 != 0
        || first.v_pos == 0
        || original
            .line_segs
            .last()
            .is_some_and(|last| first.v_pos < last.v_pos);
    source_boundary || synthesized_bottom <= i64::from(first.v_pos)
}

fn native_body_height_neutral(original: &Paragraph, current: &Paragraph) -> bool {
    !original.line_segs.is_empty()
        && (original.header.break_type & 0x0c) == (current.header.break_type & 0x0c)
        && original.line_segs.len() == current.line_segs.len()
        && body_cache_extent(&original.line_segs) == body_cache_extent(&current.line_segs)
        // PARA_LINE_SEG page/column-start bits, as used by layout.rs (#540 G3).
        && original.line_segs.iter().zip(&current.line_segs).all(|(a,b)| a.flags & 3 == b.flags & 3)
        && same_native_control_extents(&original.controls, &current.controls)
}

/// How an edited document's body flow is synthesized (#462, #509).
#[derive(Clone, Copy, Debug, Default)]
pub struct BodyFlow<'a> {
    /// One seed per section, each taken from [`saved_body_cursor`] over the paragraphs before the
    /// edit that the output keeps.
    pub seeds: &'a [BodySeed],
    /// The document already carries the caches the output will retain (their nested cells,
    /// captions and lists restored from the saved record), so a nested list that has one is
    /// measured as it is rather than re-synthesized. That is what keeps a kept table's height the
    /// one the paragraphs below it were placed against (#509).
    pub preserve_nested: bool,
}

/// [`synthesize_linesegs`] with an explicit prepass page budget, so a test can prove how an
/// interrupted prepass is reported and where layout falls back to. Production passes no limit.
/// Returns the prepass result the section policies were decided from.
#[cfg(test)]
fn synthesize_linesegs_with_prepass_page_limit(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    page_limit: usize,
) -> Option<crate::layout::BodyAnchors> {
    synthesize_linesegs_inner(
        doc,
        store,
        warnings,
        Some(page_limit),
        &BodyFlow::default(),
        None,
    )
}

/// Body offsets stay relative to the active region. Both columns on the
/// switch page share a reduced height. The first column on a new page
/// regains the full body (B22, #789 jtv3, and the #881 return control).
#[derive(Default)]
struct ColumnPage {
    count: u16,
    column: u16,
    top: i32,
    bottom: i32,
}

impl ColumnPage {
    fn start_region(&mut self, count: u16) {
        self.top = crate::layout::region_origin(
            (self.bottom > self.top).then_some(self.bottom),
            self.bottom,
        );
        self.bottom = self.top;
        self.count = count;
        self.column = 0;
    }

    // A retained line does not go through fit(). Its flags or a restart
    // of the stored vertical positions mark the same boundaries as layout.
    // `opened` says that the paragraph header (a break or a column definition)
    // already opened the column of the first line, so its column flag marks
    // that same boundary. A page flag still moves a region to the next page.
    fn replay(
        &mut self,
        lines: &[LineSeg],
        opened: bool,
        mut previous: Option<i32>,
        table_height: Option<i32>,
    ) {
        for (i, line) in lines.iter().enumerate() {
            // In one column a second zero follows a line that filled the page.
            if line.flags & 1 != 0 {
                self.next_page();
            } else if (line.flags & 2 != 0 && !(opened && i == 0))
                || previous.is_some_and(|v| {
                    line.v_pos < v || (line.v_pos == v && (self.count > 1 || v == 0))
                })
            {
                self.next_column();
            }
            self.record_line(line, table_height);
            previous = Some(line.v_pos);
        }
    }

    // The B11 line keeps its stored object height after a cell grows.
    // Both retained and rewritten anchors must clear the measured grid and
    // caption (#954), excluding line spacing, paragraph spacing and flow padding.
    fn record_line(&mut self, line: &LineSeg, table_height: Option<i32>) {
        let extent = table_height.map_or(line.line_height, |h| h.max(line.line_height));
        self.bottom = self
            .bottom
            .max(self.top.saturating_add(line.v_pos).saturating_add(extent));
    }

    fn next_page(&mut self) {
        self.column = 0;
        self.top = 0;
        self.bottom = 0;
    }

    fn next_column(&mut self) -> bool {
        self.column += 1;
        if self.column < self.count {
            return false;
        }
        self.next_page();
        true
    }

    /// Move an intact line or table. If even an empty column in the
    /// remaining space is too short, skip to the next page.
    fn fit(&mut self, v: &mut i32, height: i32, body: i32) -> bool {
        let available = body.saturating_sub(self.top);
        if v.saturating_add(height) <= available {
            return false;
        }
        if height > available && self.top > 0 {
            self.next_page();
            *v = 0;
            return true;
        }
        if *v > 0 {
            *v = 0;
            return self.next_column();
        }
        false
    }

    /// Hangul's flow-hangul-saved.hwp keeps 0x60000 on natural resets
    /// (paragraphs 11 and 19). Only a forced skip of the remaining
    /// columns needs a page marker, since a reset would imply one column.
    /// `space_before` is part of `v` and also counts in an empty column.
    fn fit_for_cache(&mut self, v: &mut i32, height: i32, space_before: i32, body: i32) -> bool {
        let available = body.saturating_sub(self.top);
        let overflows = v.saturating_add(height) > available;
        if overflows && self.top > 0 && height.saturating_add(space_before) > available {
            self.next_page();
            *v = 0;
            return true;
        }
        self.fit(v, height, body);
        false
    }
}

fn synthesize_linesegs_inner(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    prepass_page_limit: Option<usize>,
    flow: &BodyFlow<'_>,
    native: Option<&mut NativeBodyWalk<'_, '_>>,
) -> Option<crate::layout::BodyAnchors> {
    // The renderer numbers the notes of each section on its own. The addresses hold only
    // while this pass runs, so they never outlive it.
    warnings.note_numbers = doc
        .sections
        .iter()
        .flat_map(|section| crate::footnote::collect_notes(&section.paragraphs))
        .map(|note| (std::ptr::from_ref(note.content).addr(), note.number))
        .collect();
    let anchors = synthesize_linesegs_pass(doc, store, warnings, prepass_page_limit, flow, native);
    warnings.note_numbers.clear();
    anchors
}

fn synthesize_linesegs_pass(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    prepass_page_limit: Option<usize>,
    flow: &BodyFlow<'_>,
    mut native: Option<&mut NativeBodyWalk<'_, '_>>,
) -> Option<crate::layout::BodyAnchors> {
    let snap = doc.clone();
    let seeds = flow.seeds;
    let nested_caches = if flow.preserve_nested {
        ListCaches::KeepMeasured
    } else {
        ListCaches::Recompute
    };
    let use_fragment_flow = doc.meta.source_format != "hwp5";
    // The cache must start each kept group in the region chosen by layout.
    // Existing native records still go through the unchanged-cache checks below.
    let flow_sections: Vec<bool> = doc
        .sections
        .iter()
        .map(|section| {
            if crate::layout::section_has_keeps(doc, section) {
                return true;
            }
            use_fragment_flow
                && section.paragraphs.iter().flat_map(|p| &p.controls).any(|c| {
                    matches!(c, Control::Table(t) if t.placement.as_ref().is_some_and(|p| !p.treat_as_char))
                })
        })
        .collect();
    let flow_anchors = if flow_sections.iter().any(|&needs_flow| needs_flow) {
        for (si, section) in doc.sections.iter_mut().enumerate() {
            if !flow_sections[si] {
                continue;
            }
            let width = section
                .section_def()
                .and_then(|d| d.page.as_ref())
                .map_or(42520, |pg| pg.body_width());
            let body = ListBody {
                width,
                measured: has_measured_body(&snap.sections[si]),
            };
            for para in &mut section.paragraphs {
                fill_nested(para, body, &snap, store, warnings, nested_caches);
            }
        }
        let mut flow = doc.clone();
        for section in &mut flow.sections {
            let body_height = section_body_height(section);
            for para in &mut section.paragraphs {
                para.line_segs.clear();
                if native.is_none() {
                    store_uncached_object_height(para, body_height);
                }
            }
        }
        Some(match prepass_page_limit {
            Some(limit) => crate::layout::synthesized_body_anchors_with_page_limit(
                &flow, store, warnings, limit,
            ),
            None => crate::layout::synthesized_body_anchors(&flow, store, warnings),
        })
    } else {
        None
    };
    for (si, needs_flow) in flow_sections.iter().copied().enumerate() {
        // An incomplete prepass must not publish its default entries as measured anchors:
        // that section keeps the base cursor path and reports the fallback once.
        let section_anchors = flow_anchors
            .as_ref()
            .filter(|prepass| needs_flow && prepass.section_complete(si));
        if needs_flow && flow_anchors.is_some() && section_anchors.is_none() {
            warnings.push(
                crate::issues::RenderIssueCode::AnchorPrepassIncomplete,
                format!("section={si}"),
            );
        }
        let page = snap.sections[si]
            .section_def()
            .and_then(|d| d.page.as_ref());
        let body_width = page.map_or(42520, |pg| pg.body_width());
        // B13: the measured paragraph geometry is for a single-column body. A binding gutter and
        // a rotated page keep the rounding (#881, rule 07 "Page body: orientation and gutter").
        let measured_body = has_measured_body(&snap.sections[si]);
        let measured_body_width =
            single_column(&snap.sections[si]).then(|| body_width.div_euclid(4) * 4);
        // Body height excludes the top/bottom margins and, as of #423, the header/footer bands:
        // the same box `layout_document_pages` draws in. Genuine multipage caches are
        // page-relative: body vertpos resets on every page, and its maximum 59668 is below body
        // height. Without resetting, accumulated v_pos can greatly exceed page height (such as
        // 354408), which Hangul flags as corruption.
        let content_h = section_body_height(&snap.sections[si]);
        // In the Hangul save for #881 (BodyText/Section0, paragraphs 2, 11 and 13),
        // PARA_LINE_SEG restarts at v_pos 0 on each COLDEF and explicit column break.
        // With 49324 HU available and a 2268 HU gap, both columns store seg_width
        // 23528 and col_start 0. The one-column return restores 49324. The journal
        // resave starts its switch at 150 HU, the new paragraph's space-before.
        let mut region =
            crate::layout::flowing_columns(&snap.sections[si], body_width as f32 / 100.0)
                .then(ColumnPage::default);
        let mut column_width = None;
        let mut v_pos = 0i32;
        let native_mode = native.is_some() && !use_fragment_flow;
        let mut keep_body_suffix = native_mode;
        // After an unchanged native floating host moves, carry source successor positions on
        // the same source page/column until an edit or capacity boundary. These translated
        // caches are not whole-record verbatim keeps (#590).
        let mut floating_delta = None;
        for pi in 0..doc.sections[si].paragraphs.len() {
            // #540 G1 / #584: serialized body spacing is twice its HWPUNIT value on every
            // source path. Nested cache/list rules are independent and stay unchanged.
            let (sp_top, sp_bottom) = snap
                .header
                .para_shapes
                .get(snap.sections[si].paragraphs[pi].para_shape.0 as usize)
                .map_or((0, 0), |ps| (ps.spacing_top / 2, ps.spacing_bottom / 2));
            let source = native
                .as_ref()
                .and_then(|n| n.source.get(si))
                .and_then(|section| section.get(pi))
                .copied();
            let unchanged = source.is_some_and(|s| s.unchanged && s.original.is_some());
            let src = &snap.sections[si].paragraphs[pi];
            let explicit_break = src.header.break_type & 0x04 != 0;
            let definition = region
                .as_ref()
                .and_then(|_| crate::layout::body_column_definition(src));
            let column_break = region.is_some() && src.header.break_type & 0x08 != 0;
            let anchor = section_anchors.and_then(|prepass| prepass.slot(si, pi));
            if let Some(page) = &mut region {
                if explicit_break || anchor.is_some_and(|a| a.starts_page) {
                    page.next_page();
                } else if column_break {
                    page.next_column();
                }
            }
            if let Some(page) = &mut region
                && let Some(def) = definition
            {
                page.start_region(def.count);
                let count = i32::from(def.count.max(1));
                // The #881 picture, chart and hyperlink saves round each
                // line box down to 4 HU (22960 in columns, 48188 on return).
                column_width = Some(
                    (body_width.saturating_sub(def.gap.saturating_mul(count - 1)) / count)
                        .div_euclid(4)
                        * 4,
                );
            }
            let opened = explicit_break
                || column_break
                || definition.is_some()
                || anchor.is_some_and(|a| a.starts_page);
            let replay_previous = if region.is_some() && pi > 0 && !opened {
                doc.sections[si].paragraphs[pi - 1]
                    .line_segs
                    .last()
                    .map(|line| line.v_pos)
            } else {
                None
            };
            let mut replay = |page: &mut ColumnPage, current: &Paragraph| {
                let height =
                    region_table_height(&snap, current, body_width, content_h, store, warnings);
                page.replay(&current.line_segs, opened, replay_previous, height);
            };
            if keep_body_suffix && unchanged {
                let original = source
                    .and_then(|s| s.original)
                    .expect("matched source body paragraph");
                if !original.line_segs.is_empty() {
                    doc.sections[si].paragraphs[pi].line_segs = original.line_segs.clone();
                    v_pos = saved_body_cursor(&doc.sections[si].paragraphs[pi], sp_bottom)
                        .expect("nonempty source cache");
                    if let Some(page) = &mut region {
                        replay(page, &doc.sections[si].paragraphs[pi]);
                    }
                    native.as_mut().expect("native mode").kept.push((si, pi));
                    continue;
                }
                // A cache-less source record still stays cache-less in the output. Measure its
                // ephemeral flow below, exactly as the existing cache-less-prefix fallback did.
            }
            let next_top = snap.sections[si]
                .paragraphs
                .get(pi + 1)
                .and_then(|p| snap.header.para_shapes.get(p.para_shape.0 as usize))
                .map_or(0, |shape| shape.spacing_top / 2);
            if let Some((delta, previous_v)) = floating_delta {
                if let Some(source) = source.filter(|s| s.unchanged)
                    && let Some(original) = source.original.filter(|p| !p.line_segs.is_empty())
                    && native_translation_fits(original, delta, previous_v, content_h)
                {
                    let current = &mut doc.sections[si].paragraphs[pi];
                    current.line_segs = translated_native_lines(original, delta);
                    if let Some(page) = &mut region {
                        replay(page, current);
                    }
                    let last = current.line_segs.last().expect("nonempty source cache");
                    let line_cursor = last
                        .v_pos
                        .saturating_add(last.line_height)
                        .saturating_add(last.line_spacing);
                    v_pos = if native_floating_host(source).is_some() {
                        native_floating_cursor(source, delta, next_top, line_cursor, sp_bottom)
                    } else {
                        saved_body_cursor(current, sp_bottom).expect("nonempty translated cache")
                    };
                    floating_delta = Some((
                        delta,
                        original.line_segs.last().expect("source cache").v_pos,
                    ));
                    continue;
                }
                // A changed/new neighbour, source boundary or overflowing translated line
                // resumes ordinary synthesis. Later unchanged records cannot re-enable this run.
                floating_delta = None;
            }
            // A seeded paragraph continues the flow a caller measured before it, so an edited
            // document's re-synthesized suffix begins where its kept prefix ends (#462) instead
            // of at a section-top cursor that contradicts the kept caches. An explicit page
            // break still wins: it restarts the page regardless of the seed. The seed comes from
            // a saved record, so the arithmetic saturates: an out-of-page cursor must degrade to
            // a page start, never to a panic or a release-mode wrap (#509).
            if let Some(seed) = seeds
                .iter()
                .find(|seed| seed.section == si && seed.paragraph == pi)
                && (0..=content_h).contains(&seed.v_pos_hu)
            {
                v_pos = seed.v_pos_hu;
            }
            if definition.is_some() || explicit_break || column_break {
                v_pos = 0;
            }
            if pi > 0 || !hosts_floating_body_object(&snap.sections[si].paragraphs[pi]) {
                v_pos = v_pos.saturating_add(sp_top);
            }
            // The body-anchor prepass already populated nested caches.
            if section_anchors.is_none() {
                fill_nested(
                    &mut doc.sections[si].paragraphs[pi],
                    ListBody {
                        width: body_width,
                        measured: measured_body,
                    },
                    &snap,
                    store,
                    warnings,
                    nested_caches,
                );
            }
            // Total table height in this paragraph.
            let mut table_total = 0i32;
            for ctrl in &doc.sections[si].paragraphs[pi].controls {
                if let Control::Table(t) = ctrl {
                    table_total = table_total.saturating_add(table_height(t));
                }
            }
            let floating_source = source.filter(|s| {
                native_mode
                    && (!keep_body_suffix || s.original.is_none())
                    && native_floating_host(*s).is_some()
            });
            // Native floating hosts stay in body flow; table pagination does not reset their
            // anchor or consume the entire table as a body-line advance (#590 saved bytes).
            if floating_source.is_some() {
                table_total = 0;
            }
            // Rule B11 (#644): a table-only inline anchor's saved line is the object block, which
            // can be taller than the measured grid (fixed rows, a stored object height). Rule A
            // fits that line height at the body bottom, so test the larger of the two.
            // Without a native source no line was saved, so the rows decide the height (#954).
            let current = &doc.sections[si].paragraphs[pi];
            let uncached_block = native
                .is_none()
                .then(|| uncached_inline_table_line_height(current, content_h))
                .flatten();
            let inline_fit = uncached_block.or_else(|| {
                floating_source
                    .is_none()
                    .then(|| inline_table_line_height(current))
                    .flatten()
            });
            // A picture or chart that fits no page is placed like its text line, so it changes page
            // only when not even that line fits (#994). The preview without saved lines keeps the
            // space before at the top of a page or column, so it counts here too.
            let space_before = list_space_before(&snap, src);
            let visual = column_visual(src)
                .filter(|&(_, height)| height.saturating_add(space_before) <= content_h);
            let fit_total = visual
                .map(|(_, h)| h)
                .or(uncached_block)
                .unwrap_or_else(|| inline_fit.map_or(table_total, |block| table_total.max(block)));
            // Other table blocks retain the existing whole-table page-fit fallback.
            let mut force_page = false;
            if region.is_none()
                && section_anchors.is_none()
                && fit_total > 0
                && v_pos > 0
                && v_pos.saturating_add(fit_total) > content_h
            {
                v_pos = 0;
            }
            // A table anchor's cache starts at the incoming cursor after the preceding paragraph.
            // Genuine first-paragraph sample: body advance 1600, then table-anchor v_pos=1600.
            if let Some(anchor) = anchor {
                v_pos = anchor.v_pos;
            }
            if let Some(page) = &mut region
                && fit_total > 0
            {
                // The preview keeps the space before a picture at a column top (#994).
                let space_before = visual.map_or(0, |_| space_before);
                force_page = page.fit_for_cache(&mut v_pos, fit_total, space_before, content_h);
            }
            let anchor_v = v_pos;
            let mut segs = if let Some(source) = floating_source {
                let original = native_floating_host(source).expect("matched floating host");
                let delta = anchor_v.saturating_sub(original.line_segs[0].v_pos);
                let lines = translated_native_lines(original, delta);
                let last = lines.last().expect("nonempty source floating cache");
                v_pos = last
                    .v_pos
                    .saturating_add(last.line_height)
                    .saturating_add(last.line_spacing);
                floating_delta = Some((
                    delta,
                    original.line_segs.last().expect("source cache").v_pos,
                ));
                lines
            } else {
                let line_width = column_width
                    .or(measured_body_width)
                    .map_or(body_width, |width| {
                        let Some(shape) = snap.header.para_shapes.get(src.para_shape.0 as usize)
                        else {
                            return width;
                        };
                        // Paragraph shape margins are stored in twice HWPUNIT.
                        width
                            .saturating_sub(shape.margin_left.max(0) / 2)
                            .saturating_sub(shape.margin_right.max(0) / 2)
                    });
                synthesize_paragraph(
                    store,
                    &snap,
                    &mut doc.sections[si].paragraphs[pi],
                    LineBox::full(&snap, src, line_width),
                    CacheArea::Body(content_h),
                    region.as_mut(),
                    &mut v_pos,
                    warnings,
                )
            };
            // Capture the line cursor before applying table/source-offset flow. Ordinary
            // compute_linesegs may advance less than its serialized cache can express: FIXED
            // spacing below the base (or 0) must not gain the cache's base-height floor (#509).
            // A translated floating host instead uses the stored line advance above (#590).
            if region.is_some()
                && let Some((_, height)) = column_visual(src)
                && let [line] = segs.as_mut_slice()
            {
                raise_visual_line(line, height, &mut v_pos);
            }
            let mut line_cursor = v_pos;
            // Rule B11 (#644): a paragraph holding only an inline table saves one line as tall as
            // the table object block, keeping the paragraph's line spacing, and the next paragraph
            // starts after that line's height and spacing (315 of 315 genuine anchors). Without
            // this the line kept the font height and the flow advanced by the table height alone,
            // so every following line sat one line spacing (and the object/cell-grid difference)
            // higher than in Hangul.
            if let Some(block) = inline_fit.filter(|_| segs.len() == 1)
                && let Some(line) = segs.first_mut()
            {
                line.line_height = block;
                line.text_height = block;
                // Baseline at 85% of the line, rounded half up (`paragraph_metrics` truncates).
                // Evidence: the #620 T4 strip and TOC anchors and the #644 inline-table sample
                // matched Hangul's re-saved caches byte-for-byte, text height and baseline included.
                line.baseline_gap = ((i64::from(block) * 85 + 50) / 100) as i32;
                line.line_spacing = inline_table_line_spacing(&snap, src, block);
                line_cursor = line
                    .v_pos
                    .saturating_add(block)
                    .saturating_add(line.line_spacing);
                // The line advance replaces the measured block (whose 566 padding the anchor line
                // does not carry), except when the cell grid itself outgrew the object (an edited
                // cell): then the flow still clears the grown table, as `saved_body_cursor` does.
                // An uncached block already is the grid (#954).
                let grid = table_total.saturating_sub(TABLE_BLOCK_PADDING);
                table_total = if uncached_block.is_none() && grid > block {
                    table_total.max(line_cursor.saturating_sub(anchor_v))
                } else {
                    0
                };
            }
            if (force_page || anchor.is_some_and(|anchor| anchor.starts_page))
                && let Some(first) = segs.first_mut()
            {
                // HWP 5.0 §4.3.4 (PARA_LINE_SEG): bit0 marks the first line of a page.
                first.flags |= 0x1;
            }
            // A table paragraph advances by table height rather than one line_advance, keeping
            // following text from overlapping the table (which Hangul flags as corruption), and
            // space-after moves the next paragraph's first line down. `body_cursor` holds both
            // readings, so measuring a kept prefix from its saved record cannot drift from this.
            v_pos = if let Some(source) = floating_source {
                native_floating_cursor(
                    source,
                    floating_delta.expect("translated host").0,
                    next_top,
                    line_cursor,
                    sp_bottom,
                )
            } else {
                body_cursor(anchor_v, line_cursor, table_total, sp_bottom)
            };
            // B11 replaces the anchor line height after wrapping. Measure
            // that final height, without paragraph or line spacing (#881 C).
            if let Some(page) = &mut region
                && let Some(line) = segs.last()
            {
                let height = uncached_block.or_else(|| {
                    uncached_inline_table_line_height(&doc.sections[si].paragraphs[pi], content_h)
                });
                page.record_line(line, height);
            }
            doc.sections[si].paragraphs[pi].line_segs = segs;
            if keep_body_suffix {
                if unchanged {
                    native.as_mut().expect("native mode").kept.push((si, pi));
                } else {
                    let next = native
                        .as_ref()
                        .and_then(|n| n.source.get(si))
                        .and_then(|section| section.get(pi + 1))
                        .copied();
                    let current = &doc.sections[si].paragraphs[pi];
                    let cache_bottom = current.line_segs.last().map_or(i64::MAX, |line| {
                        i64::from(line.v_pos)
                            + i64::from(line.line_height)
                            + i64::from(line.line_spacing)
                    });
                    // Exclude paragraph space-after: the source cache already owns that gap.
                    // Include a hosted table's full measured block, not only its anchor line.
                    let bottom = cache_bottom.max(i64::from(body_cursor(
                        anchor_v,
                        line_cursor,
                        table_total,
                        0,
                    )));
                    keep_body_suffix = source.and_then(|s| s.original).is_some_and(|original| {
                        native_body_height_neutral(original, current)
                            && native_body_suffix_fits(original, next, bottom)
                    });
                }
            }
        }
    }
    drop(snap);
    refresh_dynamic_tabs(doc, store, warnings);
    flow_anchors
}

/// What a nested paragraph list does with the line caches it already carries (#509). The three
/// readings are separate switches: which paragraphs keep their own cache, what a descendant table
/// cell does, and whether a kept cache moves the list cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListCaches {
    /// Re-synthesize every paragraph. Table cells default to this because their line counts decide
    /// the table height, and a stale pre-edit cache would misalign the table.
    Recompute,
    /// Keep a paragraph's own cache and leave the list cursor where it was, which is the unedited
    /// convention for captions and generic paragraph lists. A kept cache does not move the cursor
    /// here, so unseeded synthesis publishes the same positions it always did (#509). A header or
    /// footer that follows the measured rule reads its own list as [`Self::KeepMeasured`] instead
    /// ([`Self::for_list`]).
    KeepInPlace,
    /// Keep the cached prefix of the list, advancing the cursor by each kept paragraph's block, and
    /// re-synthesize from the first paragraph without a cache (#509). An edited document whose
    /// retained caches were restored first uses this for every nested list: the prefix is what the
    /// output keeps, so it is what the table height must be measured from, and a cache after the
    /// seam is stale because an earlier paragraph in the same list moved. A measured header or
    /// footer uses it for its own paragraphs in any document (#912).
    KeepMeasured,
}

impl ListCaches {
    /// What a caption or a generic control's paragraph list nested under this policy does: both are
    /// text containers the base synthesis keeps in place.
    fn text_list(self) -> Self {
        match self {
            Self::KeepMeasured => Self::KeepMeasured,
            Self::Recompute | Self::KeepInPlace => Self::KeepInPlace,
        }
    }

    /// What a table cell list nested under this policy does.
    fn cell(self) -> Self {
        match self {
            Self::KeepMeasured => Self::KeepMeasured,
            Self::Recompute | Self::KeepInPlace => Self::Recompute,
        }
    }

    /// How the paragraphs of a list in `area` read this policy. Under the measured rule each start
    /// includes the space before it, so text placed without counting a kept line would overlap it
    /// (#912). Lists nested in those paragraphs still get the unchanged policy.
    fn for_list(self, area: CacheArea) -> Self {
        if self == Self::KeepInPlace && area.follows_list_rule() {
            Self::KeepMeasured
        } else {
            self
        }
    }
}

/// Native-cache rule (#540 G2, #576): only 0xffff inherits the same table margin side.
/// Explicit zero stays zero. Horizontal inheritance is observed; vertical inheritance is
/// inferred. Work on copied arrays so raw IR margins remain available for identity writes.
fn native_cache_cell_margins(margins: [u16; 4], inner_margins: [u16; 4]) -> [u16; 4] {
    std::array::from_fn(|side| {
        if margins[side] == u16::MAX {
            inner_margins[side]
        } else {
            margins[side]
        }
    })
}

/// Native list widths measured from the hwp-swift Hancom fixtures. The text-box
/// LIST_HEADER stores width at 16 and left/right margins at 8/10. The inner
/// width is rounded down to a multiple of four HWPUNIT: 22936 - 283 - 283
/// -> 22368 in text-box and 17925 - 283 - 283 -> 17356 in work_report.hwp.
/// The header/footer width at 8 is 42520; notes use the same section
/// text width and their 16-byte list header has no width. HWP 5.0 §4.3.4 defines
/// the nine PARA_LINE_SEG fields in order. First lines in these saved lists:
/// (0, 0, 1000, 1000, 850, 600, 0, 22368, 0x60000) for a text box,
/// (0, 0, 900, 900, 765, 452, 0, 42520, 0x60000) for header/footer, and
/// (0, 0, 900, 900, 765, 272, 0, 42520, 0x60000) for footnote/endnote.
/// The second text-box paragraph starts at 1600. Cache synthesis reuses the
/// existing box line walker. The saved bytes establish width at offset 28 and
/// flags at offset 32.
/// Header/footer and note spacing uses the generic fallback (450 and 270 in
/// these examples) pending the Hancom Office layout check.
fn saved_generic_list_width(ctrl_id: [u8; 4], header: &[u8], body_width: i32) -> Option<i32> {
    let read_width = |offset| {
        Some(i32::from_le_bytes(
            header.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    let width = match &ctrl_id {
        b"gso " => {
            let left = i32::from(u16::from_le_bytes(header.get(8..10)?.try_into().ok()?));
            let right = i32::from(u16::from_le_bytes(header.get(10..12)?.try_into().ok()?));
            // The rounding fits the two saved rectangle widths above.
            read_width(16)?.checked_sub(left + right)? & !3
        }
        b"head" | b"foot" => read_width(8)?,
        b"fn  " | b"en  " => body_width,
        _ => return None,
    };
    (width > 0).then_some(width)
}

/// Whether a section has the page geometry rule B13 was measured on: portrait, one column, no
/// gutter. The header and footer list rule (#912) was measured on the same geometry only.
pub(crate) fn has_measured_body(section: &hwp_model::Section) -> bool {
    section
        .section_def()
        .and_then(|d| d.page.as_ref())
        .is_some_and(|pg| pg.attr & 1 == 0 && pg.gutter.0 == 0)
        && single_column(section)
}

fn single_column(section: &hwp_model::Section) -> bool {
    !section
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .any(|control| {
            matches!(control, Control::Generic(g)
                if g.column_def.as_ref().is_some_and(|columns| columns.count != 1))
        })
}

/// The section body a nested list belongs to.
#[derive(Clone, Copy)]
struct ListBody {
    /// Body width in HWPUNIT, before rounding.
    width: i32,
    /// [`has_measured_body`] of the section.
    measured: bool,
}

/// Where a paragraph's lines sit in their container, in HWPUNIT.
#[derive(Clone, Copy)]
struct LineBox {
    col_start: i32,
    width: i32,
}

impl LineBox {
    /// The given width as it is, starting at the paragraph's left margin.
    fn full(doc: &Document, para: &Paragraph, width: i32) -> Self {
        Self {
            col_start: paragraph_left_margin(doc, para),
            width,
        }
    }
}

/// Half the stored left margin (paragraph shape margins are stored in twice HWPUNIT).
fn paragraph_left_margin(doc: &Document, para: &Paragraph) -> i32 {
    doc.header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |shape| (shape.margin_left / 2).max(0))
}

/// Line width Hangul falls back to when the margins leave less than this (#912). The value is
/// measured; as a limit it is fitted: 1380 falls back and 1480 does not.
const NARROW_LIST_LINE: i32 = 1440;

/// Line box of a header, footer or table-cell paragraph (#912): the container width is rounded
/// down to a multiple of 4 HWPUNIT, then both paragraph margins come off, unrounded. Evidence: 465
/// of 465 nested LINE_SEG records in three Hancom Save As files
/// (`corpus/hancom-repro/issue-912/`).
fn list_line_box(doc: &Document, para: &Paragraph, container: i32) -> LineBox {
    let left = paragraph_left_margin(doc, para);
    let right = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |shape| (shape.margin_right / 2).max(0));
    let width = (container.div_euclid(4) * 4)
        .saturating_sub(left)
        .saturating_sub(right);
    if width < NARROW_LIST_LINE {
        return LineBox {
            col_start: 0,
            width: NARROW_LIST_LINE,
        };
    }
    LineBox {
        col_start: left,
        width,
    }
}

/// Space before a header, footer or table-cell paragraph (#912). The first paragraph of the list
/// has it too, unlike the first body paragraph of a page that hosts a floating object. The page fit
/// of a body paragraph that holds only an inline picture counts it as well (#994).
pub(crate) fn list_space_before(doc: &Document, para: &Paragraph) -> i32 {
    doc.header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |shape| (shape.spacing_top / 2).max(0))
}

/// #933 and #950: s912-a tables 10 and 11 and the s912-b header and footer
/// add space-after to the next start, never to the final line height.
pub(crate) fn list_space_after(doc: &Document, para: &Paragraph) -> i32 {
    doc.header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |shape| (shape.spacing_bottom / 2).max(0))
}

/// Synthesize every nested paragraph list: table captions/cells, controls within cells
/// (including nested tables), picture captions, object paragraph lists and object captions.
/// This matches the lists where hwp-convert walk_para_lists can insert paragraphs.
/// Leaving an inserted paragraph cacheless makes Hangul draw it at zero height (B2);
/// a final list paragraph also contradicts bit31 with an empty PARA_LINE_SEG (B3).
///
/// snap is a separate clone of doc, so doc can be borrowed freely here without conflict
/// while looking up paragraph and character properties.
fn fill_nested(
    para: &mut Paragraph,
    body: ListBody,
    snap: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
    caches: ListCaches,
) {
    for ctrl in &mut para.controls {
        match ctrl {
            Control::Table(t) => {
                if let Some(cap) = &mut t.caption {
                    let w = caption_width(cap.width, body.width);
                    fill_list(
                        &mut cap.paragraphs,
                        w,
                        CacheArea::Nested,
                        caches.text_list(),
                        body,
                        snap,
                        store,
                        warnings,
                    );
                }
                for cell in &mut t.cells {
                    let margins = native_cache_cell_margins(cell.margins, t.inner_margins);
                    // Saturating: a file can state any i32 as the width.
                    let w = cell
                        .width
                        .0
                        .saturating_sub(i32::from(margins[0]) + i32::from(margins[1]))
                        .max(1);
                    fill_list(
                        &mut cell.paragraphs,
                        w,
                        CacheArea::Cell,
                        caches.cell(),
                        body,
                        snap,
                        store,
                        warnings,
                    );
                }
            }
            Control::Picture(pic) => {
                if let Some(cap) = &mut pic.caption {
                    let w = caption_width(cap.width, body.width);
                    fill_list(
                        &mut cap.paragraphs,
                        w,
                        CacheArea::Nested,
                        caches.text_list(),
                        body,
                        snap,
                        store,
                        warnings,
                    );
                }
            }
            Control::Generic(g) => {
                let fallback_width = g
                    .gso_shapes
                    .first()
                    .map_or(body.width, |s| s.w.saturating_sub(566).max(1));
                let own_widths = shape_text_widths(g);
                for (list, own_width) in g.paragraph_lists.iter_mut().zip(own_widths) {
                    let width = if g.raw_children.is_empty() {
                        own_width.unwrap_or(fallback_width)
                    } else {
                        saved_generic_list_width(g.ctrl_id, &list.header_data, body.width)
                            .unwrap_or(fallback_width)
                    };
                    fill_list(
                        &mut list.paragraphs,
                        width,
                        if matches!(&g.ctrl_id, b"head" | b"foot") {
                            CacheArea::HeaderFooter {
                                measured: body.measured,
                            }
                        } else {
                            CacheArea::Nested
                        },
                        caches.text_list(),
                        body,
                        snap,
                        store,
                        warnings,
                    );
                }
                if let Some(cap) = &mut g.caption {
                    let w = caption_width(cap.width, body.width);
                    fill_list(
                        &mut cap.paragraphs,
                        w,
                        CacheArea::Nested,
                        caches.text_list(),
                        body,
                        snap,
                        store,
                        warnings,
                    );
                }
            }
            Control::SectionDef(_) => {}
        }
    }
}

/// The width each paragraph list of a drawing object has for its text; `None` for a list no shape
/// with known text margins owns. A shape that states its text margins gives its own text the width
/// between them; the children of a group differ in size (#879). A child without margins gives its
/// whole width, as `layout::text_box_inset` does.
pub(crate) fn shape_text_widths(object: &hwp_model::GenericControl) -> Vec<Option<i32>> {
    object
        .text_owners()
        .into_iter()
        .map(|owner| {
            let shape = &object.gso_shapes[owner?];
            let [left, right, ..] = match shape.text_margins {
                None if object.container_box.is_some() => [0; 4],
                margins => margins?,
            };
            let sides = i32::from(left) + i32::from(right);
            Some(shape.w.saturating_sub(sides).max(1))
        })
        .collect()
}

/// Lays out the text of the document's drawing objects the way Hangul saves a text box (#879).
/// The line boxes and the space before a paragraph follow the rule of the other nested lists
/// (#912); the space after a paragraph adds to the space before the next one; and a line is as
/// tall as the largest character size on it, with the line spacing taken from that size.
/// Evidence: 24 text boxes saved by Hangul 12.30 (mixed sizes, manual breaks, paragraph spacing
/// and margins, narrow and uneven widths).
///
/// Only for a drawing's own picture and fit check. Text boxes in a document keep the lines
/// [`synthesize_linesegs`] writes, which take every height from the paragraph's first run.
pub(crate) fn synthesize_drawing_text(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) {
    let snap = doc.clone();
    let objects = doc
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
        .flat_map(|paragraph| &mut paragraph.controls)
        .filter_map(|control| match control {
            Control::Generic(object) => Some(object),
            _ => None,
        });
    for object in objects {
        let widths = shape_text_widths(object);
        for (list, width) in object.paragraph_lists.iter_mut().zip(widths) {
            let Some(width) = width else { continue };
            let mut v = 0i32;
            for para in &mut list.paragraphs {
                v = v.saturating_add(list_space_before(&snap, para));
                let line_box = list_line_box(&snap, para, width);
                let mut segs = synthesize_paragraph(
                    store,
                    &snap,
                    para,
                    line_box,
                    CacheArea::Nested,
                    None,
                    &mut 0,
                    warnings,
                );
                size_lines_by_largest_run(&snap, para, &mut segs, &mut v);
                para.line_segs = segs;
                v = v.saturating_add(
                    snap.header
                        .para_shapes
                        .get(para.para_shape.0 as usize)
                        .map_or(0, |shape| (shape.spacing_bottom / 2).max(0)),
                );
            }
        }
    }
}

/// Stacks a paragraph's lines from `v`, each as tall as the largest character size on it. A line
/// that holds no character takes the size in effect where it starts.
fn size_lines_by_largest_run(doc: &Document, para: &Paragraph, segs: &mut [LineSeg], v: &mut i32) {
    let starts: Vec<u32> = segs.iter().map(|seg| seg.text_start).collect();
    let length = para.wchar_len();
    for (i, seg) in segs.iter_mut().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(u32::MAX);
        let runs = &para.char_shape_runs;
        let first = runs
            .partition_point(|(from, _)| *from <= seg.text_start)
            .saturating_sub(1);
        // The run after the last character shapes only the paragraph's end.
        let end = end.min(length.max(seg.text_start + 1));
        let size = runs[first.min(runs.len())..]
            .iter()
            .enumerate()
            .take_while(|(k, (from, _))| *k == 0 || *from < end)
            .filter_map(|(_, (_, id))| doc.header.char_shapes.get(id.0 as usize))
            .map(|shape| shape.base_size)
            .max()
            .filter(|size| *size > 0)
            .unwrap_or(1000);
        let advance = paragraph_advance(doc, para, size);
        seg.v_pos = *v;
        seg.line_height = size;
        seg.text_height = size;
        seg.baseline_gap = (i64::from(size) * 85 / 100) as i32;
        seg.line_spacing = advance.saturating_sub(size);
        *v = v.saturating_add(advance);
    }
}

/// Caption text width. None means extending into margins, so use body width.
fn caption_width(width: Option<u32>, body_width: i32) -> i32 {
    width
        .and_then(|w| i32::try_from(w).ok())
        .filter(|w| *w > 0)
        .unwrap_or(body_width)
}

/// Fill one paragraph list. Accumulate v_pos per list rather than resetting each paragraph;
/// table_height reads the last paragraph's v_pos as the whole cell's height on that basis.
/// [`ListCaches::KeepInPlace`] keeps a paragraph's own cache without moving the cursor, and
/// [`ListCaches::KeepMeasured`] keeps the cached prefix while advancing by it and re-synthesizes
/// from the first paragraph without a cache. [`ListCaches::for_list`] picks between them for a
/// header or footer; `caches` itself goes on to the lists nested in the paragraphs.
#[allow(clippy::too_many_arguments)]
fn fill_list(
    paras: &mut [Paragraph],
    width: i32,
    area: CacheArea,
    caches: ListCaches,
    body: ListBody,
    snap: &Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) {
    let own = caches.for_list(area);
    let mut v = 0i32;
    // Set once KeepMeasured re-synthesized a paragraph: an earlier paragraph in this list moved, so
    // every later cache was measured against a position that no longer holds (#509).
    let mut past_seam = false;
    for para in paras.iter_mut() {
        fill_nested(para, body, snap, store, warnings, caches);
        let after = if area.follows_list_rule() {
            list_space_after(snap, para)
        } else {
            0
        };
        let keep = match own {
            ListCaches::Recompute => false,
            ListCaches::KeepInPlace => !para.line_segs.is_empty(),
            ListCaches::KeepMeasured => !past_seam && !para.line_segs.is_empty(),
        };
        if keep {
            if own == ListCaches::KeepMeasured {
                // The retained prefix moves the cursor: the paragraph after it has to start below
                // it, and that is the height the table is measured from.
                if let Some(bottom) = saved_list_cursor(para, after) {
                    v = bottom;
                }
            }
            continue;
        }
        past_seam = true;
        // Do not paginate inside lists (content_h=MAX); synthesize_linesegs handles overflow
        // at the table/object level.
        let line_box = if area.follows_list_rule() {
            v = v.saturating_add(list_space_before(snap, para));
            list_line_box(snap, para, width)
        } else {
            LineBox::full(snap, para, width)
        };
        let mut segs =
            synthesize_paragraph(store, snap, para, line_box, area, None, &mut v, warnings);
        if matches!(area, CacheArea::Cell) {
            raise_inline_picture_line(para, &mut segs, &mut v);
        }
        v = v.saturating_add(after);
        para.line_segs = segs;
    }
}

/// The line of a table-cell paragraph that holds nothing but one inline (treat-as-char) picture,
/// as Hangul saves it (#888): the line is as tall as the picture, `text_height` equals it, the
/// baseline gap is 85% of it rounded half up, and the line spacing stays the paragraph's
/// font-based value. Evidence: four Hancom Save As probes (`corpus/hancom-repro/issue-888/`,
/// pictures 3402 and 6803 HU high at 160% and 130% line spacing, outer margins 0, the
/// affect-line-spacing bit clear) store `(3402, 3402, 2892)` and `(6803, 6803, 5783)` with the
/// font spacing 600 or 300. Only that shape is raised: a picture shorter than the text line, outer
/// margins, the affect bit, a caption, text or a second object leave the text-only line, since no
/// sample covers them (#410). The caller adds paragraph spacing after this adjustment
/// (#933), including the 300 HU of space-after in all four picture probes.
pub(crate) fn raise_inline_picture_line(para: &Paragraph, segs: &mut [LineSeg], v: &mut i32) {
    let [seg] = segs else {
        return;
    };
    let Some(height) = inline_picture_line_height(para) else {
        return;
    };
    raise_visual_line(seg, height, v);
}

fn raise_visual_line(seg: &mut LineSeg, height: i32, v: &mut i32) {
    if height <= seg.line_height {
        return;
    }
    let grow = height - seg.line_height;
    seg.line_height = height;
    seg.text_height = height;
    seg.baseline_gap = ((i64::from(height) * 85 + 50) / 100) as i32;
    *v = v.saturating_add(grow);
}

/// Standalone column visuals measured in the Hangul 12.30 picture,
/// chart and right-column return probes (#881). A definition can precede
/// the object in its paragraph. Text and captions need different geometry.
pub(crate) fn column_visual(para: &Paragraph) -> Option<(i32, i32)> {
    let mut objects = para
        .controls
        .iter()
        .filter(|c| !matches!(&c.ctrl_id(), b"cold" | b"pgnp" | b"nwno"));
    let object = objects.next()?;
    if objects.next().is_some() || para.line_segs.len() > 1 {
        return None;
    }
    match object {
        Control::Picture(p) if p.width.0 > 0 => {
            Some((p.width.0, inline_picture_line_height(para)?))
        }
        Control::Generic(g) if g.caption.is_none() => {
            let chart = g.chart.as_ref()?;
            let b = &chart.placement;
            (chart.data.is_some()
                && b.treat_as_char
                && !b.affect_line_spacing
                && b.width > 0
                && b.height > 0
                && b.out_margins == [0; 4]
                && !has_visual_siblings(para))
            .then_some((b.width, b.height))
        }
        _ => None,
    }
}

fn has_visual_siblings(para: &Paragraph) -> bool {
    para.chars.iter().any(|c| match c {
        hwp_model::HwpChar::Text(_) => true,
        hwp_model::HwpChar::CharCtrl(code) => *code == hwp_model::ctrl_char::LINE_BREAK,
        hwp_model::HwpChar::InlineCtrl { code, .. } => *code == hwp_model::ctrl_char::TAB,
        _ => false,
    })
}

/// Height of the one inline picture a cell paragraph holds alone, for [`raise_inline_picture_line`].
/// `None` when the paragraph is not that measured shape.
pub(crate) fn inline_picture_line_height(para: &Paragraph) -> Option<i32> {
    let mut pictures = para.controls.iter().filter_map(|c| match c {
        Control::Picture(p) => Some(p),
        _ => None,
    });
    let picture = pictures.next()?;
    if pictures.next().is_some()
        || !picture.treat_as_char
        || picture.caption.is_some()
        || has_visual_siblings(para)
        || para.controls.iter().any(|c| {
            !matches!(c, Control::Picture(_))
                && !matches!(&c.ctrl_id(), b"cold" | b"pgnp" | b"nwno")
        })
    {
        return None;
    }
    let (margins_zero, affects) = match &picture.placement {
        Some(placement) => (
            placement.out_margins == [0; 4],
            placement.affect_line_spacing,
        ),
        None => {
            // HWP 5.0 object-common payload (§4.3.9 table 69): attr @0, outer margins @24..32.
            // An authored picture has no payload; the writers give it zero margins and a clear bit.
            let data = &picture.common_data;
            let attr = data
                .get(0..4)
                .map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
            let margins = data.get(24..32).is_none_or(|b| b.iter().all(|&x| x == 0));
            (margins, attr & 0b100 != 0)
        }
    };
    (margins_zero && !affects && picture.height.0 > 0).then_some(picture.height.0)
}

/// Compute one table's vertical height in HWPUNIT using measured genuine Hangul rules.
///
/// fill_nested must populate cell paragraph line_segs before this function runs.
/// Formula derived from genuine first-paragraph and work_report.hwp measurements:
///
/// ```text
/// Row height rowH = cell.top_margin + cell.bottom_margin + line block.
/// Line block of N lines = last line.v_pos + last line.line_height.
/// With uniform line metrics: (N-1)*line_advance + line_height.
/// Table height = sum over rows of max(rowH among that row's cells) + TABLE_BLOCK_PADDING(566).
/// ```
///
/// Evidence: first-paragraph sample (3 rows, one line/cell, margins top141/bottom141, lh=1000, la=1600)
/// gives 3*(141+1000+141)+566 = 4412, the genuine advance (6012-1600). work_report.hwp's
/// first table (one row, two columns, two lines in one cell) gives (141+(3200+2000)+141)+566
/// = 5482+566 = 6048, also matching genuine advance. Both yield the same 566 (2.0mm) constant.
///
/// Derive row heights from row_span==1 cells, matching genuine single-row height measurements.
/// If a row has no single-row cells because all are merged, use a safe fallback height.
/// A merged cell that needs more than the rows it covers adds the difference to its last row,
/// taking merged cells by their end row (#912: 71 tables saved by Hangul grow by exactly that
/// difference, and none leaves it out).
///
/// Stored cell heights are left out here: this measures tables that have a saved line, or that are
/// not alone in their paragraph. [`uncached_inline_table_line_height`] takes them as row floors.
pub(crate) fn table_height(table: &Table) -> i32 {
    table_rows_height(table, false).saturating_add(TABLE_BLOCK_PADDING)
}

/// Whether the text of `cell` ends in a forced line break. The synthesized lines count the empty
/// line after it and the preview of a cell without saved lines does not. Tells it from the
/// characters alone, so a file and its converted copy agree: a control after the break does not
/// count as text, and neither does a field without a value (#1013).
fn ends_in_line_break(cell: &hwp_model::Cell) -> bool {
    let chars = cell.paragraphs.last().map_or(&[][..], |para| &para.chars);
    chars
        .iter()
        .rev()
        .find_map(|c| match c {
            HwpChar::Text(_) => Some(false),
            HwpChar::CharCtrl(hwp_model::ctrl_char::PARA_BREAK) => None,
            HwpChar::CharCtrl(code) => Some(*code == hwp_model::ctrl_char::LINE_BREAK),
            HwpChar::InlineCtrl { code, .. } if *code == hwp_model::ctrl_char::TAB => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

/// Rows that only the stored heights of merged cells size: no single-row cell starts there, and a
/// merged cell with a stored height covers them. Hangul starts such a row at 0 and lets the merged
/// cells grow it by their end row (#1011). Cells outside the table's columns do not count.
///
/// None in a table with a cell that the preview and the synthesized lines measure differently
/// ([`has_unmeasured_object`], [`ends_in_line_break`]). Its rows keep the fallback height, which
/// `ahwp compose` relies on too when it stores the heights of merged cells.
// ponytail: remove the content condition when both measurements agree on such a cell (#1013).
pub fn merged_only_rows(table: &Table) -> Vec<bool> {
    let mut rows = covered_rows(table);
    let measured_differently = |cell: &hwp_model::Cell| {
        ends_in_line_break(cell) || cell.paragraphs.iter().any(has_unmeasured_object)
    };
    let mut cells = table.cells.iter().filter(|cell| in_columns(table, cell));
    if rows.contains(&true) && cells.any(measured_differently) {
        rows.fill(false);
    }
    rows
}

/// Whether a cell ends in a forced line break in a table where only merged cells cover a row. The
/// synthesized line of such a table can be lower than its grid (#1013), so compose refuses it in a
/// section with several columns, where the next region would start inside the table (#881).
pub fn line_break_beside_merged_rows(table: &Table) -> bool {
    let mut cells = table.cells.iter().filter(|cell| in_columns(table, cell));
    covered_rows(table).contains(&true) && cells.any(ends_in_line_break)
}

/// The rows of [`merged_only_rows`] whatever the cells hold.
fn covered_rows(table: &Table) -> Vec<bool> {
    let mut rows = vec![false; usize::from(table.rows)];
    let cells = || table.cells.iter().filter(|cell| in_columns(table, cell));
    for cell in cells().filter(|cell| cell.row_span > 1) {
        let end = (usize::from(cell.row) + usize::from(cell.row_span)).min(rows.len());
        if let Some(covered) = rows.get_mut(usize::from(cell.row)..end)
            && cell.height.0 > 0
        {
            covered.fill(true);
        }
    }
    for cell in cells().filter(|cell| cell.row_span <= 1) {
        if let Some(row) = rows.get_mut(usize::from(cell.row)) {
            *row = false;
        }
    }
    rows
}

/// Whether the renderer draws `cell`: one that starts outside the table's columns is left out, so
/// it sizes no row either.
fn in_columns(table: &Table, cell: &hwp_model::Cell) -> bool {
    cell.col < table.cols.max(1)
}

/// The sum of the row heights of [`table_height`], without the padding. With `stored_floor` a row
/// is at least as tall as the stored height of its single-row cells, a merged cell needs at
/// least its own stored height (#954), [`merged_only_rows`] start at 0 (#1011), and cells the
/// renderer leaves out ([`in_columns`]) size nothing.
fn table_rows_height(table: &Table, stored_floor: bool) -> i32 {
    // Maximum cell height per row (rowH), indexed by Cell.row.
    let mut row_heights = vec![0i32; usize::from(table.rows)];
    // (end row, first row, needed height) of every merged cell.
    let mut merged = Vec::new();
    for cell in &table.cells {
        let r = usize::from(cell.row);
        if r >= row_heights.len() || (stored_floor && !in_columns(table, cell)) {
            continue;
        }
        // The cell line block is that of its last paragraph alone. fill_nested accumulates
        // v_pos across the cell rather than resetting each paragraph, so the final line's
        // v_pos + line_height is already the whole cell height. Summing paragraph heights
        // would count earlier paragraphs twice because their heights are included in later v_pos.
        let block = cell.paragraphs.last().map_or(0, para_line_block);
        let margins = native_cache_cell_margins(cell.margins, table.inner_margins);
        let cell_h = i32::from(margins[2])
            .saturating_add(block)
            .saturating_add(i32::from(margins[3]));
        // A negative stored height is corrupt and never counts.
        let stored = if stored_floor { cell.height.0 } else { 0 };
        if cell.row_span > 1 {
            let end = (r + usize::from(cell.row_span)).min(row_heights.len());
            merged.push((end, r, cell_h.max(stored)));
        } else if cell.row_span == 1 {
            row_heights[r] = row_heights[r].max(cell_h).max(stored);
        }
    }
    merged.sort_unstable();
    let mut merged = merged.into_iter().peekable();
    let merged_only = if stored_floor {
        merged_only_rows(table)
    } else {
        Vec::new()
    };
    // Any other row without a height gets one fallback line to prevent overlap.
    let fallback = 141 + 1000 + 141; // Top margin + one line (lh) + bottom margin, using genuine defaults.
    // `tops[r]` is where row r starts; the last entry is the height of all rows.
    let mut tops = vec![0i32];
    for (row, &height) in row_heights.iter().enumerate() {
        let height = if height > 0 || merged_only.get(row) == Some(&true) {
            height
        } else {
            fallback
        };
        let mut bottom = tops[row].saturating_add(height);
        while let Some((_, first, needed)) = merged.next_if(|&(end, ..)| end == row + 1) {
            bottom = bottom.max(tops[first].saturating_add(needed));
        }
        tops.push(bottom);
    }
    tops[row_heights.len()]
}

/// One cell paragraph's line-block height (HWPUNIT): last line.v_pos + last line.line_height.
/// Cell-local v_pos accumulates across paragraphs in fill_nested. The uniform-line
/// shortcut (line count - 1) * line_advance applies only when all line metrics match;
/// mixed sizes use the actual final v_pos plus line height.
fn para_line_block(para: &Paragraph) -> i32 {
    match para.line_segs.last() {
        // Saved caches are untrusted input: saturate so a corrupt position cannot wrap or panic.
        Some(seg) => seg.v_pos.saturating_add(seg.line_height),
        // Without line layout (theoretically impossible), fall back to one default line.
        None => 1000,
    }
}

fn line_advance_hu(base: i32, kind: u8, value: i32) -> i32 {
    let base = i64::from(base.max(0));
    let value = i64::from(value.max(0));
    let advance = match kind {
        // FIXED is exact and may intentionally overlap adjacent lines.
        1 => value / 2,
        // BETWEEN_LINES adds the serialized margin to the natural line height.
        2 => base + value / 2,
        // AT_LEAST cannot be smaller than the natural line height.
        3 => (value / 2).max(base),
        // PERCENT defaults to Hancom's observed 160% when unspecified.
        _ if value > 0 => base * value / 100,
        _ => base * 160 / 100,
    };
    advance.clamp(0, i64::from(i32::MAX)) as i32
}

fn source_wchar_len(source: &str) -> u32 {
    source.chars().fold(0u32, |length, ch| {
        length.saturating_add(ch.len_utf16() as u32)
    })
}

/// Shared fallback and cache metrics, in HWPUNIT.
pub(crate) struct ParagraphMetrics {
    pub height: i32,
    pub advance: i32,
    pub baseline_gap: i32,
}

/// Whether the paragraph holds a character larger than its first one. Its saved lines are as tall as
/// the first character ([`paragraph_metrics`]), while the preview draws each line as tall as its
/// largest one (#987).
pub fn outgrows_first_size(doc: &Document, para: &Paragraph) -> bool {
    let size = |id: hwp_model::CharShapeId| {
        let shape = doc.header.char_shapes.get(usize::from(id.0));
        shape.map_or(1000, |shape| shape.base_size)
    };
    let length = para.wchar_len();
    let mut runs = para.char_shape_runs.iter();
    let Some(&(_, first)) = runs.next() else {
        return false;
    };
    // The run after the last character shapes only the paragraph's end.
    runs.any(|&(from, id)| from < length && size(id) > size(first))
}

pub(crate) fn paragraph_metrics(doc: &Document, para: &Paragraph) -> ParagraphMetrics {
    let base = para
        .char_shape_runs
        .first()
        .and_then(|(_, id)| doc.header.char_shapes.get(id.0 as usize))
        .map_or(
            1000,
            |cs| if cs.base_size > 0 { cs.base_size } else { 1000 },
        );
    let advance = paragraph_advance(doc, para, base);
    let baseline_gap = (i64::from(base) * 85 / 100).clamp(0, i64::from(i32::MAX)) as i32;
    ParagraphMetrics {
        height: base,
        advance,
        baseline_gap,
    }
}

// Derive synthesized line spacing from the version-aware ParaShape fields
// (GG-18, specification table 46). Length-based modes serialize at twice
// the HWPUNIT value. An unspecified percentage retains the observed 160% default.
pub(crate) fn paragraph_advance(doc: &Document, para: &Paragraph, base: i32) -> i32 {
    let ps = doc.header.para_shapes.get(para.para_shape.0 as usize);
    let ls_type = ps.map_or(0, |p| p.line_spacing_type);
    let ls_val = ps.map_or(0, |p| {
        if p.line_spacing_type != 0 || p.line_spacing != 0 {
            p.line_spacing
        } else {
            p.line_spacing_old
        }
    });
    line_advance_hu(base, ls_type, ls_val)
}

/// Temporary lines use the writer's measured box (#912). The caller
/// advances the list cursor by the shared before and after values (#950).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_box_linesegs(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    width: i32,
    cell: bool,
    marks: &HashMap<u32, u32>,
    v: &mut i32,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<LineSeg> {
    let area = if cell {
        CacheArea::Cell
    } else {
        CacheArea::HeaderFooter { measured: true }
    };
    measure_paragraph(
        store,
        doc,
        para,
        list_line_box(doc, para, width),
        area,
        None,
        marks,
        v,
        warnings,
    )
    .0
}

#[derive(Clone, Copy)]
enum CacheArea {
    Body(i32),
    /// A header or footer list; `measured` is [`has_measured_body`] of its section.
    HeaderFooter {
        measured: bool,
    },
    /// A list nested in another control that is not a table cell: a table, picture or generic
    /// caption, a text box or other generic paragraph list, or a note.
    Nested,
    /// A table cell's paragraph list. It shares [`CacheArea::Nested`]'s narrower control
    /// bookkeeping in `tab_segments`, but the renderer measures a cell's tab origin from the cell
    /// content's left edge (`layout::BoxTextKind::Cell`), so its measured scope is the body's.
    Cell,
}

impl CacheArea {
    /// Whether the list follows the measured margin and spacing rule (#912, [`list_line_box`]).
    /// Captions, text boxes and notes are unmeasured and keep the full supplied width.
    fn follows_list_rule(self) -> bool {
        matches!(
            self,
            CacheArea::Cell | CacheArea::HeaderFooter { measured: true }
        )
    }

    /// Whether this list's tab stops are measured from the container's left edge (#898). The
    /// renderer does that only for body and table-cell paragraphs - captions, text boxes, other
    /// generic lists, headers, footers and notes keep the line-start origin
    /// (`layout::layout_box_para_iter` gates on `BoxTextKind::Cell`) - so cache synthesis has to
    /// agree or the stored advance and the drawn one come from different origins.
    fn measures_tab_origin(self) -> bool {
        matches!(self, CacheArea::Body(_) | CacheArea::Cell)
    }

    /// Whether the list draws the page fields whose width the cache accounts for: body, header
    /// and footer lists do, a nested list (a cell, caption, text box or note) does not - its
    /// render pass supplies no page number and its saved run keeps only its drawn width.
    fn carries_page_fields(self) -> bool {
        !matches!(self, CacheArea::Nested | CacheArea::Cell)
    }
}

/// Width omitted by cache shaping but present in the native tab segment
/// (#902). No glyphs or offsets are synthesized for these controls.
#[derive(Clone, Copy, Default)]
struct TabSegment {
    start: u32,
    extra_hu: u32,
    trailing_spaces: usize,
    dynamic_pen: bool,
    placement: TabPlacement,
}

#[derive(Clone, Copy, Default)]
enum TabPlacement {
    #[default]
    Cached,
    // Use the drawn gap for an unmeasured or wrapped segment and for
    // ordinary text starting at a pen that depends on placement.
    Drawn,
    // Only the starting pen depends on placement. Retain the native
    // segment width, e.g. one em for a plain page number.
    FromPen {
        width: f32,
        decimal: Option<f32>,
    },
}

/// Track real trailing spaces separately from a space before a control.
/// Plain cache shaping can join the surrounding text into one run.
/// An unmeasured control can move the pen past a stop, changing which
/// stops all later tabs reach. Only a hard break resets both pens together.
fn tab_segments(doc: &Document, para: &Paragraph, area: CacheArea) -> Vec<TabSegment> {
    let mut fields = Vec::new();
    let mut current: Option<&mut TabSegment> = None;
    let mut pos = 0u32;
    let mut dynamic_pen = false;
    for ch in &para.chars {
        match ch {
            HwpChar::InlineCtrl {
                code: hwp_model::ctrl_char::TAB,
                ..
            } => {
                fields.push(TabSegment {
                    start: pos,
                    dynamic_pen,
                    ..Default::default()
                });
                current = fields.last_mut();
            }
            HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK) => {
                current = None;
                dynamic_pen = false;
            }
            HwpChar::Text(' ') => {
                if area.carries_page_fields()
                    && let Some(field) = &mut current
                {
                    field.trailing_spaces += 1;
                }
            }
            HwpChar::ExtCtrl {
                ctrl_id,
                ctrl_index,
                ..
            } => {
                let width = match (current.is_some(), ctrl_id, ctrl_index) {
                    (true, b"atno", Some(i)) if area.carries_page_fields() => {
                        page_number_em(doc, para, *i as usize, pos)
                    }
                    (true, b"tbl ", Some(i)) if matches!(area, CacheArea::Body(_)) => {
                        match para.controls.get(*i as usize) {
                            Some(Control::Table(t)) => crate::layout::inline_table_advance_hu(t),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                if let (Some(segment), Some(width)) = (&mut current, width) {
                    segment.trailing_spaces = 0;
                    segment.extra_hu = segment.extra_hu.saturating_add(width);
                } else if matches!(ctrl_id, b"atno" | b"eqed" | b"tbl " | b"fn  " | b"en  ") {
                    dynamic_pen = true;
                    if let Some(segment) = &mut current {
                        segment.placement = TabPlacement::Drawn;
                    }
                }
            }
            HwpChar::Text(_) | HwpChar::CharCtrl(_) => {
                if let Some(field) = &mut current {
                    field.trailing_spaces = 0;
                }
            }
            _ => {}
        }
        pos = pos.saturating_add(ch.wchar_width());
    }
    fields
}

/// Reserve one em of the page control's own character shape regardless of
/// which digits are displayed (plain DIGIT, body/header/footer only).
fn page_number_em(doc: &Document, para: &Paragraph, index: usize, pos: u32) -> Option<u32> {
    let Control::Generic(control) = para.controls.get(index)? else {
        return None;
    };
    let n = crate::page_number::parse_atno(&control.data)?;
    if control.ctrl_id != *b"atno"
        || n.kind != 0
        || n.format != 0
        || n.superscript
        || n.prefix_char != 0
        || n.suffix_char != 0
        || n.user_char != 0
    {
        return None;
    }
    let id = para
        .char_shape_runs
        .iter()
        .rev()
        .find(|(from, _)| *from <= pos)
        .map_or(0, |(_, id)| usize::from(id.0));
    let shape = doc.header.char_shapes.get(id)?;
    // DIGIT uses the Latin slot. Other scales and spacing are unmeasured.
    (shape.ratios[1] == 100
        && shape.spacings[1] == 0
        && shape.rel_sizes[1] == 100
        && shape.base_size > 0)
        .then_some(shape.base_size as u32)
}

/// Return line geometry and tab placements without modifying the source paragraph.
#[allow(clippy::too_many_arguments)]
fn measure_paragraph(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    line_box: LineBox,
    area: CacheArea,
    region: Option<&mut ColumnPage>,
    marks: &HashMap<u32, u32>,
    v_pos: &mut i32,
    warnings: &mut RenderIssueAccumulator,
) -> (Vec<LineSeg>, Vec<HwpChar>, Vec<TabSegment>) {
    let range = (0, para.wchar_len());
    let items = crate::shape::shape_range_notes(store, doc, para, range, marks, warnings);
    let mut fields = if items.iter().any(|i| matches!(i, InlineItem::Tab)) {
        tab_segments(doc, para, area)
    } else {
        Vec::new()
    };
    let height = match area {
        CacheArea::Body(height) => Some(height),
        _ => None,
    };
    let (lines, tabs) = compute_linesegs_from_items(
        doc,
        para,
        line_box,
        height,
        region,
        area.measures_tab_origin(),
        v_pos,
        &items,
        &mut fields,
    );
    (lines, tabs, fields)
}

/// Only install new tab controls when rebuilding this paragraph's line cache.
/// Native paragraphs whose existing lines are kept or translated bypass this path.
#[allow(clippy::too_many_arguments)]
fn synthesize_paragraph(
    store: &mut FontStore,
    doc: &Document,
    para: &mut Paragraph,
    line_box: LineBox,
    area: CacheArea,
    region: Option<&mut ColumnPage>,
    v_pos: &mut i32,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<LineSeg> {
    // Reserve the numbers the renderer draws, keyed by control index.
    let marks: HashMap<u32, u32> = para
        .controls
        .iter()
        .enumerate()
        .filter_map(|(index, control)| match control {
            Control::Generic(note) => warnings
                .note_numbers
                .get(&std::ptr::from_ref(note).addr())
                .map(|number| (index as u32, *number)),
            _ => None,
        })
        .collect();
    let (lines, tabs, fields) = measure_paragraph(
        store, doc, para, line_box, area, region, &marks, v_pos, warnings,
    );
    // shape_range emits one Tab per inline tab in source order. Replacing
    // eight WCHARs with eight WCHARs leaves every text and style offset intact.
    if !tabs.is_empty() {
        if fields
            .iter()
            .any(|f| !matches!(f.placement, TabPlacement::Cached))
        {
            warnings
                .tab_placements
                .get_or_insert_with(Default::default)
                .paragraphs
                .insert(
                    std::ptr::from_ref(para).addr(),
                    fields
                        .into_iter()
                        .map(|f| CapturedTab {
                            start: f.start,
                            placement: f.placement,
                            replacement: None,
                        })
                        .collect(),
                );
        }
        for (control, tab) in tab_controls_mut(para).zip(tabs) {
            *control = tab;
        }
    }
    lines
}

/// Initial synthesis and placement write-back must visit the same tabs.
fn tab_controls_mut(para: &mut Paragraph) -> impl Iterator<Item = &mut HwpChar> {
    para.chars.iter_mut().filter(|ch| {
        matches!(
            ch,
            HwpChar::InlineCtrl {
                code: hwp_model::ctrl_char::TAB,
                ..
            }
        )
    })
}

/// The first drawing of each affected source tab supplies the gap or the
/// starting pen for native alignment. A cached line, a projected cell line
/// and a paragraph reflowed around an equation can have different boundaries,
/// but all visit the tabs in source order. Paragraph vectors stay in place.
/// Their addresses are keys only, never dereferenced or kept after write-back.
#[derive(Default)]
pub(crate) struct TabPlacements {
    paragraphs: std::collections::HashMap<usize, Vec<CapturedTab>>,
    active: Option<(usize, usize)>,
}

struct CapturedTab {
    start: u32,
    placement: TabPlacement,
    replacement: Option<HwpChar>,
}

impl TabPlacements {
    pub(crate) fn begin_range(&mut self, para: &Paragraph, start: u32) {
        let key = std::ptr::from_ref(para).addr();
        // A clipped line must not consume the placements of a later one.
        self.active = self
            .paragraphs
            .get(&key)
            .map(|tabs| (key, tabs.partition_point(|tab| tab.start < start)));
    }

    pub(crate) fn end_range(&mut self) {
        self.active = None;
    }

    pub(crate) fn placed(&mut self, pen: f32, gap: f32, stop: Option<(f32, crate::tab::TabStop)>) {
        if let Some((key, next)) = &mut self.active {
            let tabs = self.paragraphs.get_mut(key).expect("registered paragraph");
            if let Some(tab) = tabs.get_mut(*next)
                && tab.replacement.is_none()
            {
                tab.replacement = match (tab.placement, stop) {
                    (TabPlacement::Cached, _) => None,
                    // `position` is the stop as the measurement chose it, in the line-start
                    // frame `pen` is recorded in; the stop's own `pos_pt` is a column-edge
                    // coordinate and would move a right, centre or decimal tab by the inset.
                    (TabPlacement::FromPen { width, decimal }, Some((position, landed))) => {
                        let target =
                            crate::tab::tab_segment_offset(landed.kind, position, width, decimal);
                        Some(tab_control((target - pen).max(0.0), Some(landed)))
                    }
                    _ => Some(tab_control(gap, stop.map(|(_, landed)| landed))),
                };
            }
            *next += 1;
        }
    }

    fn apply(&mut self, paras: &mut [Paragraph]) {
        for para in paras {
            if self.paragraphs.is_empty() {
                break;
            }
            if let Some(captured) = self.paragraphs.remove(&std::ptr::from_ref(para).addr()) {
                for (ch, tab) in tab_controls_mut(para).zip(captured) {
                    if let Some(replacement) = tab.replacement {
                        *ch = replacement;
                    }
                }
            }
            for ctrl in &mut para.controls {
                let caption = match ctrl {
                    Control::Table(t) => {
                        for cell in &mut t.cells {
                            self.apply(&mut cell.paragraphs);
                        }
                        &mut t.caption
                    }
                    Control::Generic(g) => {
                        for list in &mut g.paragraph_lists {
                            self.apply(&mut list.paragraphs);
                        }
                        &mut g.caption
                    }
                    Control::Picture(p) => &mut p.caption,
                    Control::SectionDef(_) => continue,
                };
                if let Some(cap) = caption {
                    self.apply(&mut cap.paragraphs);
                }
            }
        }
    }
}

fn refresh_dynamic_tabs(
    doc: &mut Document,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) {
    let Some(placements) = warnings.tab_placements.take() else {
        return;
    };
    // Use actual cached placement, including parity selection, restarts,
    // cell fit and equation scaling. Measurement scratch passes do not
    // inherit the recorder. Never publish a partial walk after a budget stop.
    let mut scratch = warnings.scratch();
    scratch.tab_placements = Some(placements);
    let mut budget = crate::layout::LayoutBudget::certification();
    if let Some(limit) = scratch.remaining_display_items() {
        budget.max_display_items = budget.max_display_items.min(limit);
    }
    if let Some(limit) = scratch.remaining_pages() {
        budget.max_pages = budget.max_pages.min(limit);
    }
    if crate::layout::layout_document_bounded(doc, store, &mut scratch, &budget).is_err() {
        if !warnings.absorb_budget(&scratch) {
            warnings.push_once(
                crate::issues::RenderIssueCode::LayoutBudgetExceeded,
                "tab placement",
            );
        }
        return;
    }
    if let Some(mut placed) = scratch.tab_placements {
        for section in &mut doc.sections {
            placed.apply(&mut section.paragraphs);
        }
    }
}

fn tab_control(gap: f32, stop: Option<crate::tab::TabStop>) -> HwpChar {
    let (leader, kind) = stop.map_or((0, 1), |s| (s.fill, s.kind.saturating_add(1)));
    HwpChar::tab((gap * 100.0).round() as u32, leader, kind)
}

#[allow(clippy::too_many_arguments)]
fn compute_linesegs_from_items(
    doc: &Document,
    para: &Paragraph,
    line_box: LineBox,
    body_height: Option<i32>,
    mut region: Option<&mut ColumnPage>,
    measured_list: bool,
    v_pos: &mut i32,
    items: &[InlineItem],
    fields: &mut [TabSegment],
) -> (Vec<LineSeg>, Vec<HwpChar>) {
    // Preserve the measured height/baseline formula and the paragraph's line spacing.
    let metrics = paragraph_metrics(doc, para);
    let base = metrics.height;
    let line_advance = metrics.advance;
    let line_spacing = line_advance.saturating_sub(base).max(0);
    let baseline_gap = metrics.baseline_gap;
    let seg_width = line_box.width.max(1);
    // Reduce line width by the renderer's indent (layout::line_indents): positive indent
    // affects the first line, hanging indent subsequent lines. Without subtracting it,
    // synthesized lines exceed the paragraph's right edge. List-marker width requires shaping
    // and is not included here; a marker wider than the hanging indent can lengthen the first line.
    let ps = doc.header.para_shapes.get(para.para_shape.0 as usize);
    let first_indent_hu = ps.map_or(0, |p| p.indent.max(0) / 2);
    let rest_indent_hu = ps.map_or(0, |p| -(p.indent / 2).min(0));
    let line_limit_pt = |committed: usize| {
        let indent = if committed == 0 {
            first_indent_hu
        } else {
            rest_indent_hu
        };
        ((seg_width - indent).max(1)) as f32 / 100.0
    };
    let make = |start: u32, v: i32| LineSeg {
        text_start: start,
        v_pos: v,
        line_height: base,
        text_height: base,
        baseline_gap,
        line_spacing,
        col_start: 0,
        seg_width,
        flags: 0x0006_0000,
    };

    // Place one line and advance the vertical cursor. Body flow restarts at the
    // next page when the line's own block (`line_height`, as in genuine saved
    // caches) no longer fits the body height; cell-local layout passes an
    // unbounded height and therefore never resets here. `layout`'s fallback
    // planner still reserves a 1.2 + 0.4 x size block in its own pass, so the two
    // can break the last line of a page differently. No local genuine sample
    // breaks a paragraph at the body bottom, so neither rule is established:
    // the cache keeps the block its own saved fields define (#423).
    let mut place = |segs: &mut Vec<LineSeg>, v_pos: &mut i32, start: u32| {
        let mut force_page = false;
        if let Some(height) = body_height {
            if let Some(page) = region.as_deref_mut() {
                // Record each completed line before advancing columns or
                // pages. The caller records the last line after B11 sizing.
                if let Some(previous) = segs.last() {
                    page.record_line(previous, None);
                }
                force_page = page.fit_for_cache(v_pos, base, 0, height);
            } else if *v_pos > 0 && v_pos.saturating_add(base) > height {
                *v_pos = 0;
            }
        }
        let mut line = make(start, *v_pos);
        if force_page {
            line.flags |= 1;
        }
        segs.push(line);
        *v_pos = (*v_pos).saturating_add(line_advance);
    };

    // Wrap within the available width recorded in each segment, as in place_wrapped.
    // Match place_wrapped: prefer explicit tab stops, then use the default interval.
    // A tab stop is measured from the column's left edge, which a line starts `col_start` plus
    // its own indent past (#898), so the synthesis needs that offset as well as the wrap width.
    // Only the paragraph's first line is measured, and only in a measured list - the body walk
    // and a table cell's list - whose renderer takes the origin from the container's left edge;
    // every other list keeps the line-start origin. The paragraph shape narrows that further: a
    // left-aligned or justified paragraph without a right margin.
    let ml_hu = line_box.col_start;
    // `Some` marks the measured first line, `None` any other one. A measured line can start on
    // the column edge, so the distance is never a stand-in for the flag.
    let line_inset_pt = |committed: usize| {
        let measured = measured_list
            && committed == 0
            && ps.is_some_and(|p| crate::tab::column_edge_paragraph(p, p.alignment()));
        measured.then(|| (ml_hu + first_indent_hu) as f32 / 100.0)
    };
    let tabs = crate::tab::tab_stops(doc, para);
    let wrap_hangul_words = body_height.is_some() && crate::shape::wraps_at_hangul_words(doc, para);
    let (starts, controls) = synthesized_line_starts(
        items,
        &tabs,
        line_limit_pt,
        line_inset_pt,
        wrap_hangul_words,
        fields,
    );
    let mut segs = Vec::with_capacity(starts.len());
    for start in starts {
        place(&mut segs, v_pos, start);
    }

    // Hangul marks indented lines with bit 20 without moving or narrowing their
    // line box (rule B13 and #910). The first line is relative to the paragraph,
    // even if a page break resets v_pos. Shape margins use twice HWPUNIT.
    let indent = ps.map_or(0, |p| p.indent);
    for (i, seg) in segs.iter_mut().enumerate() {
        seg.col_start = ml_hu;
        if (i == 0 && indent > 0) || (i > 0 && indent < 0) {
            seg.flags |= 0x0010_0000;
        }
    }
    (segs, controls)
}

/// Find WCHAR line origins and tab controls from the same shaped advances. Nested-list synthesis uses
/// the existing glyph rule, while measured body BREAK_WORD can look ahead. `line_inset_pt` names a
/// line's start: `None` when it keeps its own origin, `Some(distance)` when it is the measured first
/// line `distance` pt from the column's left edge, where a tab stop is measured from (#898).
fn synthesized_line_starts(
    items: &[InlineItem],
    tabs: &[crate::tab::TabStop],
    line_limit_pt: impl Fn(usize) -> f32,
    line_inset_pt: impl Fn(usize) -> Option<f32>,
    wrap_hangul_words: bool,
    fields: &mut [TabSegment],
) -> (Vec<u32>, Vec<HwpChar>) {
    let mut controls = Vec::new();
    let mut aligned_tab: Option<usize> = None;
    let word_widths = wrap_hangul_words.then(|| crate::shape::hangul_word_widths(items));
    let mut starts = vec![0];
    let mut acc = 0.0f32;
    let mut content = false;
    let mut previous_no_break = false;
    for (item_index, item) in items.iter().enumerate() {
        match item {
            InlineItem::Run(run) => {
                let fallback;
                let sources = if let Some(widths) = &word_widths {
                    &widths[item_index].0
                } else {
                    fallback = glyph_source_sequences(run);
                    &fallback
                };
                let mut wchar_offset = 0u32;
                for (glyph_index, (g, source)) in run.glyphs.iter().zip(sources).enumerate() {
                    let current_no_break = source_has_no_break_space(source);
                    let break_allowed = !previous_no_break
                        && !current_no_break
                        && !crate::shape::source_is_space(run, source);
                    let width = word_widths.as_ref().map_or(g.x_advance, |widths| {
                        widths[item_index].1[glyph_index].max(g.x_advance)
                    });
                    // A generated number moves to the next line whole.
                    let (width, break_allowed) = match (run.indivisible, glyph_index) {
                        (true, 0) => (width.max(run.width_pt), break_allowed),
                        (true, _) => (width, false),
                        _ => (width, break_allowed),
                    };
                    if content && acc + width > line_limit_pt(starts.len() - 1) && break_allowed {
                        // The provisional gap looked ahead to the end of the
                        // segment. Placement sees only this saved line.
                        if let Some(segment) = aligned_tab.take().and_then(|i| fields.get_mut(i)) {
                            segment.placement = TabPlacement::Drawn;
                        }
                        starts.push(run.start_wchar.saturating_add(wchar_offset));
                        acc = 0.0;
                    }
                    acc += g.x_advance;
                    content = true;
                    previous_no_break = current_no_break;
                    wchar_offset = wchar_offset.saturating_add(source_wchar_len(source));
                }
            }
            InlineItem::Equation(_) | InlineItem::Table { .. } => {
                // Saved line-cache synthesis uses shape_range, which excludes render-only boxes.
            }
            InlineItem::Tab => {
                let mut empty = TabSegment::default();
                let field = fields.get_mut(controls.len()).unwrap_or(&mut empty);
                let following = &items[item_index + 1..];
                if field.dynamic_pen && matches!(field.placement, TabPlacement::Cached) {
                    field.placement = if field.extra_hu == 0 && field.trailing_spaces == 0 {
                        TabPlacement::Drawn
                    } else {
                        let (width, decimal) = crate::layout::tab_segment_metrics(
                            following,
                            field.extra_hu,
                            field.trailing_spaces,
                            true,
                        );
                        TabPlacement::FromPen { width, decimal }
                    };
                }
                let (target, chosen) = cached_tab_advance(
                    tabs,
                    acc,
                    following,
                    field.extra_hu,
                    field.trailing_spaces,
                    line_inset_pt(starts.len() - 1),
                );
                aligned_tab = chosen
                    .is_some_and(|(_, s)| matches!(s.kind, 1..=3))
                    .then_some(controls.len());
                controls.push(tab_control(target - acc, chosen.map(|(_, s)| s)));
                // The runs omit these controls. Include them once so
                // a later tab starts from the end of the whole segment.
                acc = target + field.extra_hu as f32 / 100.0;
                content = true;
                previous_no_break = false;
            }
            // LINE_BREAK (CharCtrl 10) commits the current line and resumes after the control.
            InlineItem::LineBreak(next_start) => {
                starts.push(*next_start);
                aligned_tab = None;
                acc = 0.0;
                content = false;
                previous_no_break = false;
            }
        }
    }
    (starts, controls)
}

#[cfg(test)]
mod advance_tests {
    use super::{line_advance_hu, source_wchar_len};

    #[test]
    fn line_spacing_modes_preserve_zero_and_saturate_damaged_values() {
        assert_eq!(line_advance_hu(1000, 0, 160), 1600);
        assert_eq!(line_advance_hu(1000, 1, 0), 0);
        assert_eq!(line_advance_hu(1000, 1, 600), 300);
        assert_eq!(line_advance_hu(1000, 2, 0), 1000);
        assert_eq!(line_advance_hu(1000, 2, 600), 1300);
        assert_eq!(line_advance_hu(1000, 3, 600), 1000);
        assert_eq!(line_advance_hu(i32::MAX, 2, i32::MAX), i32::MAX);
    }

    #[test]
    fn source_offsets_count_utf16_code_units() {
        assert_eq!(source_wchar_len("a"), 1);
        assert_eq!(source_wchar_len("\u{1f600}"), 2);
        assert_eq!(source_wchar_len("x\u{301}"), 2);
    }

    /// #643 review: synthesis matches `place_wrapped` when the glyph after an overflowing
    /// space is small enough to fit the freed width: it still opens a new line. The box holds
    /// "aa" plus less than one space, so the space overflows and "i" would fit only in the
    /// space's former width. Skips on a host with no font.
    #[test]
    fn synthesis_breaks_after_overflowing_space_before_small_glyph() {
        use crate::shape::{InlineItem, shape_range};
        use hwp_model::{HwpChar, Paragraph};
        let doc = hwp_convert::from_markdown("x\n");
        let mut store = crate::FontStore::new();
        let mut warns = crate::RenderIssueAccumulator::new();
        let width_of = |store: &mut crate::FontStore, chars: Vec<HwpChar>| {
            let mut warns = crate::RenderIssueAccumulator::new();
            let mut para = Paragraph {
                chars,
                ..Paragraph::default()
            };
            para.para_shape = doc.sections[0].paragraphs[0].para_shape;
            let total = para.wchar_len();
            shape_range(store, &doc, &para, (0, total), &mut warns)
                .iter()
                .map(|i| match i {
                    InlineItem::Run(r) => r.width_pt,
                    _ => 0.0,
                })
                .sum::<f32>()
        };
        let aa = width_of(&mut store, vec![HwpChar::Text('a'), HwpChar::Text('a')]);
        let space = width_of(&mut store, vec![HwpChar::Text(' ')]);
        let i = width_of(&mut store, vec![HwpChar::Text('i')]);
        if aa == 0.0 || space == 0.0 || i == 0.0 || i >= space {
            return;
        }
        // "aa" + (space - tiny): the space overflows, yet "i" fits in the remainder.
        let room = aa + (space + i) / 2.0;
        assert!(aa + space > room && aa + i <= room);
        let mut para = Paragraph {
            chars: vec![
                HwpChar::Text('a'),
                HwpChar::Text('a'),
                HwpChar::Text(' '),
                HwpChar::Text('i'),
            ],
            ..Paragraph::default()
        };
        para.para_shape = doc.sections[0].paragraphs[0].para_shape;
        let mut v = 0;
        let segs = super::measure_paragraph(
            &mut store,
            &doc,
            &para,
            super::LineBox::full(&doc, &para, (room * 100.0).floor() as i32),
            super::CacheArea::Body(i32::MAX),
            None,
            &Default::default(),
            &mut v,
            &mut warns,
        )
        .0;
        let starts: Vec<u32> = segs.iter().map(|s| s.text_start).collect();
        assert_eq!(starts, [0, 3]);
    }

    #[test]
    fn synthesis_moves_hangul_words_only_with_break_word() {
        use crate::layout::tab_width_tests::dummy_glyph_run_with_widths;
        let items = [dummy_glyph_run_with_widths(
            "가 나다",
            &[10.0, 5.0, 10.0, 10.0],
        )];
        let mut doc = hwp_convert::from_markdown("x");
        let para = doc.sections[0].paragraphs[0].clone();
        let shape = para.para_shape.0 as usize;
        for (bit, body_height, expected) in [
            (0, Some(i32::MAX), [0, 2]),
            (1 << 7, Some(i32::MAX), [0, 3]),
            (0, None, [0, 3]),
        ] {
            let attr = &mut doc.header.para_shapes[shape].attr1;
            *attr = (*attr & !(1 << 7)) | bit;
            let (lines, _) = super::compute_linesegs_from_items(
                &doc,
                &para,
                super::LineBox::full(&doc, &para, 2500),
                body_height,
                None,
                true,
                &mut 0,
                &items,
                &mut [],
            );
            let starts: Vec<_> = lines.iter().map(|line| line.text_start).collect();
            assert_eq!(starts, expected, "bit {bit}, body height {body_height:?}");
        }
        let punctuated = [dummy_glyph_run_with_widths(
            "가 나다.",
            &[10.0, 5.0, 10.0, 10.0, 3.0],
        )];
        assert_eq!(
            super::synthesized_line_starts(&punctuated, &[], |_| 25.0, |_| None, true, &mut []).0,
            [0, 3]
        );
    }

    /// #643 B12 in synthesis: an overflowing ordinary space stays on the line, but a FW_SPACE
    /// control (shaped from a literal space too) still breaks before it. The box is sized from
    /// the shaped widths so the boundary character overflows, so no font metric is hard-coded.
    /// Skips on a host with no font.
    #[test]
    fn synthesis_keeps_ordinary_space_but_breaks_before_fw_space() {
        use crate::shape::{InlineItem, shape_range};
        use hwp_model::{HwpChar, Paragraph, ctrl_char};
        let doc = hwp_convert::from_markdown("x\n");
        let mut store = crate::FontStore::new();
        let mut warns = crate::RenderIssueAccumulator::new();
        let starts = |store: &mut crate::FontStore, sep: HwpChar| {
            let mut warns = crate::RenderIssueAccumulator::new();
            let mut para = Paragraph {
                chars: vec![
                    HwpChar::Text('a'),
                    HwpChar::Text('a'),
                    sep,
                    HwpChar::Text('b'),
                ],
                ..Paragraph::default()
            };
            para.para_shape = doc.sections[0].paragraphs[0].para_shape;
            let items = shape_range(store, &doc, &para, (0, 2), &mut warns);
            let w: f32 = items
                .iter()
                .map(|i| match i {
                    InlineItem::Run(r) => r.width_pt,
                    _ => 0.0,
                })
                .sum();
            if w == 0.0 {
                return None;
            }
            // Room for "aa" plus a sliver, so the separator overflows.
            let width = ((w + 0.1) * 100.0).ceil() as i32;
            let mut v = 0;
            let segs = super::measure_paragraph(
                store,
                &doc,
                &para,
                super::LineBox::full(&doc, &para, width),
                super::CacheArea::Body(i32::MAX),
                None,
                &Default::default(),
                &mut v,
                &mut warns,
            )
            .0;
            Some(segs.iter().map(|s| s.text_start).collect::<Vec<_>>())
        };
        let Some(space) = starts(&mut store, HwpChar::Text(' ')) else {
            return;
        };
        // The space stays on line 1; "b" opens line 2.
        assert_eq!(space, [0, 3]);
        let fw = starts(&mut store, HwpChar::CharCtrl(ctrl_char::FW_SPACE)).unwrap();
        // FW_SPACE breaks before itself, as before B12 (the 1em FW_SPACE may wrap again on
        // this narrow box, so only the second line start is asserted).
        assert_eq!(fw.get(1), Some(&2));
        let _ = &mut warns;
    }

    /// A note marker takes its width where its anchor stands, so the saved lines of the body and of
    /// a cell break beside it as the drawn text does, and a marker of two digits stays whole.
    #[test]
    fn saved_lines_leave_room_for_a_note_marker() {
        fn paragraph(doc: &hwp_model::Document, cell: bool) -> &hwp_model::Paragraph {
            if !cell {
                return doc.sections[0].paragraphs.last().unwrap();
            }
            (doc.sections[0].paragraphs.iter().flat_map(|p| &p.controls))
                .find_map(|control| match control {
                    hwp_model::Control::Table(table) => table.cells.last(),
                    _ => None,
                })
                .map(|cell| &cell.paragraphs[0])
                .unwrap()
        }
        let saved = |letters: usize, earlier: usize, marker: bool, cell: bool| {
            let mut text = String::new();
            for n in 0..earlier {
                text.push_str(&format!("A[^{n}]\n\n"));
            }
            let line = format!(
                "{}{}",
                "A".repeat(letters),
                if marker { "[^z]" } else { "" }
            );
            if cell {
                text.push_str(&format!("| A | A |\n|---|---|\n| A | {line} |\n"));
            } else {
                text.push_str(&line);
            }
            text.push_str("\n\n");
            for n in 0..earlier {
                text.push_str(&format!("[^{n}]: A\n"));
            }
            text.push_str("[^z]: A\n");
            let mut doc = hwp_convert::from_markdown(&text);
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            super::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let paragraph = paragraph(&doc, cell);
            let starts: Vec<u32> = paragraph
                .line_segs
                .iter()
                .map(|line| line.text_start)
                .collect();
            starts
        };
        for cell in [false, true] {
            let full = (1..200)
                .find(|n| saved(*n, 0, false, cell).len() > 1)
                .unwrap()
                - 1;
            let starts = |back: usize, earlier| saved(full - back, earlier, true, cell);
            // The marker does not fit after a full line and starts the next one, whole.
            assert_eq!(starts(0, 11), [0, full as u32], "cell {cell}, two digits");
            // Farther from the end it fits, and a line never starts inside it.
            assert_eq!(starts(3, 11), [0], "cell {cell}, two digits");
            assert_eq!(starts(3, 0), [0], "cell {cell}, one digit");
            for back in 0..3 {
                for earlier in [0, 11] {
                    let lines = starts(back, earlier);
                    let anchor = (full - back) as u32;
                    assert!(
                        lines == [0] || lines == [0, anchor],
                        "cell {cell}, {earlier} earlier notes, {back} back: {lines:?}"
                    );
                }
            }
        }
    }

    /// A caption number (an atno with its stored number) stands at one anchor of eight WCHARs, as a
    /// note marker does: a line never starts inside it.
    #[test]
    fn saved_lines_keep_an_automatic_number_whole() {
        use hwp_model::{Control, GenericControl, HwpChar, ctrl_char};
        let starts = |letters: usize, number: u16| {
            let mut doc = hwp_convert::from_markdown(&format!("{}\n", "A".repeat(letters)));
            let mut data = 4u32.to_le_bytes().to_vec(); // A table caption number in plain digits.
            data.extend(number.to_le_bytes());
            data.extend([0; 6]);
            let paragraph = &mut doc.sections[0].paragraphs[0];
            paragraph.line_segs.clear();
            paragraph.chars.push(HwpChar::ExtCtrl {
                code: ctrl_char::AUTO_NUMBER,
                ctrl_id: *b"atno",
                payload: vec![0; 12],
                ctrl_index: Some(paragraph.controls.len() as u32),
            });
            paragraph.controls.push(Control::Generic(GenericControl {
                ctrl_id: *b"atno",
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
            }));
            let anchor: u32 = (paragraph.chars.iter())
                .take_while(
                    |c| !matches!(c, HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"atno"),
                )
                .map(|c| c.wchar_width())
                .sum();
            let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
            let mut warnings = crate::RenderIssueAccumulator::new();
            super::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let starts: Vec<u32> = (doc.sections[0].paragraphs[0].line_segs.iter())
                .map(|line| line.text_start)
                .collect();
            (starts, anchor)
        };
        let full = (1..400).find(|n| starts(*n, 1).0.len() > 1).unwrap() - 1;
        for back in 0..8 {
            let (lines, anchor) = starts(full - back, 12345);
            assert!(
                lines == [0] || lines == [0, anchor],
                "{back} back: {lines:?}, number at {anchor}"
            );
        }
        // The number is on the next line at the end of a full line, and beside the text far from it.
        assert_eq!(starts(full, 12345).0.len(), 2);
        assert_eq!(starts(full - 7, 12345).0, [0]);
    }

    /// #1009: a line starts at the character the text itself breaks at, wherever fields stand. The
    /// eight WCHARs of each field control have no glyph, so a run must not count across them.
    #[test]
    fn line_starts_count_the_controls_between_fields() {
        use hwp_model::{HwpChar, Paragraph, ctrl_char, ids::CharShapeId};
        let mut doc = hwp_convert::from_markdown("x\n");
        let mut store = crate::fonts::tests::isolated_layout_font(&mut doc);
        let small = doc.header.char_shapes[0].clone();
        let large = hwp_model::CharShape {
            base_size: small.base_size * 2,
            ..small.clone()
        };
        doc.header.char_shapes = vec![small, large];
        let shape = doc.sections[0].paragraphs[0].para_shape;
        let begin = |id: &[u8; 4]| HwpChar::ExtCtrl {
            code: ctrl_char::FIELD_START,
            ctrl_id: *id,
            payload: vec![0; 12],
            ctrl_index: None,
        };
        let end = HwpChar::InlineCtrl {
            code: ctrl_char::FIELD_END,
            payload: vec![0; 12],
        };
        // `controls[k]` stand before character k of the text, and the ones past it at the end.
        let paragraph = |text: &str, styled: usize, controls: &[Vec<HwpChar>]| {
            let mut para = Paragraph {
                para_shape: shape,
                ..Paragraph::default()
            };
            let mut at = Vec::new();
            for (k, c) in text.chars().enumerate() {
                para.chars
                    .extend(controls.get(k).into_iter().flatten().cloned());
                at.push(para.wchar_len());
                para.chars.push(HwpChar::Text(c));
            }
            let rest = controls.get(text.len()).into_iter().flatten();
            para.chars.extend(rest.cloned());
            para.char_shape_runs = vec![(0, CharShapeId(0))];
            if let Some(&start) = at.get(styled) {
                para.char_shape_runs.push((start, CharShapeId(1)));
            }
            (para, at)
        };
        let mut starts = |para: &Paragraph, width: i32| -> Vec<u32> {
            let mut warns = crate::RenderIssueAccumulator::new();
            super::measure_paragraph(
                &mut store,
                &doc,
                para,
                super::LineBox::full(&doc, para, width),
                super::CacheArea::Body(i32::MAX),
                None,
                &Default::default(),
                &mut 0,
                &mut warns,
            )
            .0
            .iter()
            .map(|line| line.text_start)
            .collect()
        };
        let mut check = |text: &str, styled: usize, controls: &[Vec<HwpChar>], width: i32| {
            let plain = starts(&paragraph(text, styled, &[]).0, width);
            let (para, at) = paragraph(text, styled, controls);
            // The first line opens with the paragraph, controls included.
            let expected: Vec<u32> = plain
                .iter()
                .map(|&k| if k == 0 { 0 } else { at[k as usize] })
                .collect();
            assert_eq!(
                starts(&para, width),
                expected,
                "{text:?}, larger from {styled}, controls {:?}, width {width}",
                controls.iter().map(Vec::len).collect::<Vec<_>>()
            );
            expected
        };

        // The two adjacent fields of the report: 4 and 150 characters.
        let text = "A".repeat(154);
        let mut controls = vec![Vec::new(); 155];
        controls[0] = vec![begin(b"%clk")];
        controls[4] = vec![end.clone(), begin(b"%clk")];
        controls[154] = vec![end.clone()];
        let wrapped = check(&text, 154, &controls, 40_000);
        assert!(wrapped.len() > 2, "the second field wraps: {wrapped:?}");

        // Two closed fields, then text that breaks after the last one.
        let text = "A".repeat(160);
        let mut controls = vec![Vec::new(); 161];
        controls[0] = vec![begin(b"%hlk")];
        controls[4] = vec![end.clone(), begin(b"%clk")];
        controls[10] = vec![end.clone()];
        let (_, at) = paragraph(&text, 160, &controls);
        let wrapped = check(&text, 160, &controls, 40_000);
        assert!(
            wrapped.len() > 2 && wrapped[1..].iter().all(|&start| start > at[10]),
            "the text after the fields wraps: {wrapped:?}"
        );

        // One closed field, then text of the same style that breaks: both of its controls count.
        // The start is eight more than the one saved before #1009, which missed the end.
        let mut controls = vec![Vec::new(); 161];
        controls[0] = vec![begin(b"%clk")];
        controls[4] = vec![end.clone()];
        let plain = check(&text, 160, &[], 40_000);
        let wrapped = check(&text, 160, &controls, 40_000);
        assert!(plain.len() > 2 && plain[1] > 4, "the text wraps: {plain:?}");
        assert_eq!(wrapped[1], plain[1] + 16);

        // Every way to put none, one or two controls in the six gaps of a short text (a field with
        // a hyperlink, three fields in a row, a wrap inside, at the edge of and after a field), with
        // every style boundary and with spaces that move a break.
        let choices = [vec![], vec![begin(b"%hlk")], vec![end, begin(b"%clk")]];
        let mut wraps = std::collections::BTreeSet::new();
        for text in ["AAAAA", "A AA ", " AA A"] {
            for case in 0..3usize.pow(6) {
                let controls: Vec<_> = (0..6)
                    .map(|gap| choices[case / 3usize.pow(gap) % 3].clone())
                    .collect();
                for styled in 0..=5 {
                    for width in [900, 1500, 2700] {
                        wraps.insert(check(text, styled, &controls, width).len());
                    }
                }
            }
        }
        assert!(wraps.contains(&2) && wraps.contains(&3), "{wraps:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::{Cell, HwpUnit, ids::BorderFillId};

    #[test]
    fn synthesized_body_width_floors_the_page_then_subtracts_both_margins() {
        let mut doc = hwp_convert::from_markdown("Intro\n\nParagraph body\n");
        let section = &mut doc.sections[0];
        let page = section.paragraphs[0]
            .controls
            .iter_mut()
            .find_map(|control| match control {
                Control::SectionDef(def) => def.page.as_mut(),
                _ => None,
            })
            .unwrap();
        page.width.0 = 59528;
        page.margin_left.0 = 5669;
        page.margin_right.0 = 5668;
        let shape = &mut doc.header.para_shapes[section.paragraphs[1].para_shape.0 as usize];
        shape.margin_left = 2002;
        shape.margin_right = 4000;
        shape.indent = 1200;

        synthesize_linesegs(
            &mut doc,
            &mut FontStore::new_isolated(),
            &mut RenderIssueAccumulator::new(),
        );
        let lines = &doc.sections[0].paragraphs[1].line_segs;
        assert!(!lines.is_empty());
        for line in lines {
            assert_eq!(
                (line.col_start, line.seg_width),
                (1001, 48188 - 1001 - 2000),
                "floor PAGE_DEF width before the margins, keeping indent out of the cache",
            );
        }
    }

    /// Emulate a saved inline table with the affect-line-spacing flag set.
    fn set_strip_affect_line_spacing(doc: &mut Document) -> usize {
        doc.sections[0]
            .paragraphs
            .iter_mut()
            .enumerate()
            .find_map(|(index, para)| {
                para.controls.iter_mut().find_map(|control| {
                    let Control::Table(table) = control else {
                        return None;
                    };
                    table
                        .placement
                        .as_mut()
                        .expect("strip placement")
                        .affect_line_spacing = true;
                    Some(index)
                })
            })
            .expect("the strip paragraph")
    }

    /// Rule B11 (#644): a table-only inline anchor's saved line is as tall as the table object
    /// block and keeps its line spacing, and the next paragraph starts after both. Built from the
    /// `--section-strips` transform (a 1x3 inline strip at 160% spacing, the #620 T4 shape) with
    /// an isolated font store; every expectation comes from the IR's own fields, never from
    /// glyph metrics.
    #[test]
    fn an_inline_table_anchor_line_spans_the_table_and_keeps_its_spacing() {
        let mut doc = hwp_convert::from_markdown("첫 문단\n\n### 1. 절 제목\n\n뒷 문단\n");
        assert_eq!(
            hwp_convert::report_blocks::apply_section_strips(&mut doc),
            1
        );
        let strip = set_strip_affect_line_spacing(&mut doc);
        let mut store = FontStore::new_isolated();
        let mut warnings = RenderIssueAccumulator::new();
        synthesize_linesegs(&mut doc, &mut store, &mut warnings);
        let paras = &doc.sections[0].paragraphs;
        let block = inline_table_line_height(&paras[strip]).expect("a table-only inline anchor");
        let Some(Control::Table(table)) = paras[strip].controls.first() else {
            panic!("strip table first");
        };
        let object_h = table.placement.as_ref().expect("strip placement").height;
        assert_eq!(block, object_h, "no outer margins on the strip");
        let line = paras[strip].line_segs[0];
        assert_eq!(line.line_height, block, "the anchor line spans the table");
        assert_eq!(line.text_height, block);
        // The saved flag makes the percentage scale the table line itself.
        let spacing = paragraph_advance(&doc, &paras[strip], block) - block;
        assert!(spacing > 0, "the strip paragraph has percentage spacing");
        assert_eq!(
            line.line_spacing, spacing,
            "the table line keeps its spacing"
        );
        let shape = |p: &Paragraph| &doc.header.para_shapes[p.para_shape.0 as usize];
        let gap =
            shape(&paras[strip]).spacing_bottom / 2 + shape(&paras[strip + 1]).spacing_top / 2;
        assert_eq!(
            paras[strip + 1].line_segs[0].v_pos,
            line.v_pos + block + spacing + gap,
            "the next paragraph starts after the table line and its spacing"
        );
    }

    /// Rule A at the body bottom with rule B11's line (#644): when the object block is taller
    /// than the measured grid (here by the outer margins, #954), the anchor line must still fit the
    /// body or move whole to the next page; fitting only the grid leaves the saved line ending
    /// below the body.
    #[test]
    fn an_inline_table_anchor_line_taller_than_its_grid_fits_the_body() {
        let mut checked = false;
        for filler in 20..60 {
            let mut md = String::new();
            for i in 0..filler {
                md.push_str(&format!("본문 {i}\n\n"));
            }
            md.push_str("### 1. 절 제목\n\n뒷 문단\n");
            let mut doc = hwp_convert::from_markdown(&md);
            hwp_convert::report_blocks::apply_section_strips(&mut doc);
            let strip = doc.sections[0]
                .paragraphs
                .iter()
                .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
                .expect("strip");
            for c in &mut doc.sections[0].paragraphs[strip].controls {
                if let Control::Table(t) = c {
                    t.cells.iter_mut().for_each(|cell| cell.height.0 = 8000);
                    t.placement.as_mut().expect("placement").out_margins[2..].fill(500);
                }
            }
            let content_h = {
                let pg = doc.sections[0]
                    .section_def()
                    .and_then(|d| d.page.as_ref())
                    .expect("page def");
                body_box(pg, pg.height.0).height_hu
            };
            let mut store = FontStore::new_isolated();
            let mut warnings = RenderIssueAccumulator::new();
            synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let line = doc.sections[0].paragraphs[strip].line_segs[0];
            assert_eq!(line.line_height, 9000);
            assert!(
                line.v_pos + line.line_height <= content_h,
                "filler={filler}: the anchor line ends at {} below the body ({content_h})",
                line.v_pos + line.line_height
            );
            let grid_fits = {
                let prev = &doc.sections[0].paragraphs[strip - 1];
                let last = prev.line_segs.last().expect("prev line");
                let space = |para: &Paragraph| {
                    let shape = &doc.header.para_shapes[usize::from(para.para_shape.0)];
                    (shape.spacing_top / 2, shape.spacing_bottom / 2)
                };
                let cursor = last.v_pos
                    + last.line_height
                    + last.line_spacing
                    + space(prev).1
                    + space(&doc.sections[0].paragraphs[strip]).0;
                cursor > 0 && cursor + 9000 > content_h && cursor + 8000 <= content_h
            };
            checked |= grid_fits && line.v_pos == 0;
        }
        assert!(
            checked,
            "no filler count put the grid inside and the line outside the body"
        );
    }

    /// With the object's affect-line-spacing bit set, the percentage applies to the table line's
    /// own height (Hangul's re-save of the T4 strip: 2268 at 160% -> 1360).
    #[test]
    fn affect_line_spacing_scales_the_table_line_spacing() {
        let mut doc = hwp_convert::from_markdown("### 1. 절 제목\n\n뒷 문단\n");
        hwp_convert::report_blocks::apply_section_strips(&mut doc);
        let strip = set_strip_affect_line_spacing(&mut doc);
        let para = &doc.sections[0].paragraphs[strip];
        let block = inline_table_line_height(para).expect("inline anchor");
        let expected = paragraph_advance(&doc, para, block) - block;
        assert!(
            inline_table_affected_spacing(&doc, para, block) == Some(expected),
            "the set affect-line-spacing flag scales the table line"
        );
        assert_eq!(
            inline_table_line_advance(&doc, para),
            Some(block + expected)
        );
        let mut cleared = doc.clone();
        for c in &mut cleared.sections[0].paragraphs[strip].controls {
            if let Control::Table(t) = c {
                t.placement.as_mut().expect("placement").affect_line_spacing = false;
            }
        }
        let para = &cleared.sections[0].paragraphs[strip];
        let metrics = paragraph_metrics(&cleared, para);
        assert_eq!(
            inline_table_line_advance(&cleared, para),
            Some(block + metrics.advance - metrics.height)
        );
    }

    #[test]
    fn saved_generic_list_width_uses_container_geometry() {
        let mut header = [0; 20];
        header[8..10].copy_from_slice(&283_u16.to_le_bytes());
        header[10..12].copy_from_slice(&283_u16.to_le_bytes());
        header[16..20].copy_from_slice(&22_936_i32.to_le_bytes());
        assert_eq!(
            saved_generic_list_width(*b"gso ", &header, 50_000),
            Some(22_368)
        );
        header[8..12].copy_from_slice(&42_520_i32.to_le_bytes());
        for id in [*b"head", *b"foot"] {
            assert_eq!(saved_generic_list_width(id, &header, 50_000), Some(42_520));
        }
    }

    /// Because fill_nested accumulates v_pos within each cell, a cell's line block with N paragraphs
    /// is the last paragraph's line block alone.
    fn seg(v_pos: i32, line_height: i32) -> LineSeg {
        LineSeg {
            text_start: 0,
            v_pos,
            line_height,
            text_height: line_height,
            baseline_gap: 0,
            line_spacing: 0,
            col_start: 0,
            seg_width: 1000,
            flags: 0,
        }
    }

    fn cell_with(blocks: &[i32]) -> Cell {
        // blocks[i] is paragraph i's final line v_pos; line_height is fixed at 1000.
        Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(5000),
            height: HwpUnit(1000),
            margins: [141, 141, 141, 141],
            border_fill: BorderFillId::default(),
            header_tail: Vec::new(),
            paragraphs: blocks
                .iter()
                .map(|&v| Paragraph {
                    line_segs: vec![seg(v, 1000)],
                    ..Default::default()
                })
                .collect(),
        }
    }

    fn table_with(cell: Cell) -> Table {
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr: 0,
            rows: 1,
            cols: 1,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: vec![1],
            border_fill: BorderFillId::default(),
            table_tail: Vec::new(),
            cells: vec![cell],
            caption: None,
            extras: Vec::new(),
        }
    }

    // Exercise the existing native-cache entry point so the pre-fix test compiles and
    // fails on geometry, not on a missing resolver API. No fonts or fixture files are used.
    fn native_test_width(margins: [u16; 4]) -> i32 {
        native_test_width_in(5000, margins)
    }

    fn native_test_width_in(width: i32, margins: [u16; 4]) -> i32 {
        let snap = hwp_convert::from_markdown("Cell\n");
        let mut cell = cell_with(&[0]);
        cell.width = HwpUnit(width);
        cell.margins = margins;
        cell.paragraphs[0].line_segs.clear();
        let mut table = table_with(cell);
        table.inner_margins = [510, 510, 141, 141];
        let mut parent = Paragraph {
            controls: vec![Control::Table(table)],
            ..Default::default()
        };
        let mut fonts = FontStore::new_isolated();
        let mut issues = RenderIssueAccumulator::new();
        fill_nested(
            &mut parent,
            ListBody {
                width: 20000,
                measured: true,
            },
            &snap,
            &mut fonts,
            &mut issues,
            ListCaches::Recompute,
        );
        let Control::Table(table) = &parent.controls[0] else {
            unreachable!()
        };
        table.cells[0].paragraphs[0].line_segs[0].seg_width
    }

    fn native_test_height(margins: [u16; 4]) -> i32 {
        let mut cell = cell_with(&[0]);
        cell.margins = margins;
        let mut table = table_with(cell);
        table.inner_margins = [510, 510, 141, 141];
        table_height(&table)
    }

    #[test]
    fn native_margin_all_sentinel_width_uses_table_inner_sides() {
        assert_eq!(native_test_width([u16::MAX; 4]), 5000 - 510 - 510);
    }

    #[test]
    fn native_margin_all_sentinel_height_has_no_65535_term() {
        // Vertical fallback to the table is inferred; absence of a sentinel term is observed.
        assert_eq!(
            native_test_height([u16::MAX; 4]),
            141 + 1000 + 141 + TABLE_BLOCK_PADDING
        );
    }

    #[test]
    fn a_corrupt_negative_cell_width_does_not_overflow() {
        let margins = [510, 510, 141, 141];
        // The narrowest box: the same as for any other width that the margins use up.
        assert_eq!(
            native_test_width_in(i32::MIN, margins),
            native_test_width_in(0, margins)
        );
    }

    #[test]
    fn native_margin_single_horizontal_sentinel_keeps_the_other_side_zero() {
        assert_eq!(native_test_width([u16::MAX, 0, 20, 30]), 4488);
    }

    #[test]
    fn native_margin_single_vertical_sentinel_keeps_the_other_side_zero() {
        assert_eq!(
            native_test_height([0, 0, u16::MAX, 0]),
            141 + 1000 + TABLE_BLOCK_PADDING
        );
    }

    #[test]
    fn native_margin_zero_and_ordinary_values_are_unchanged_controls() {
        // The line width is the container's rounded down to a multiple of 4 (#912).
        for margins in [[0, 0, 0, 0], [0, 250, 10, 20], [200, 300, 40, 50]] {
            assert_eq!(
                native_test_width(margins),
                (5000 - i32::from(margins[0]) - i32::from(margins[1])) / 4 * 4
            );
            assert_eq!(
                native_test_height(margins),
                i32::from(margins[2]) + 1000 + i32::from(margins[3]) + TABLE_BLOCK_PADDING
            );
        }
    }

    #[test]
    fn native_body_neutrality_uses_extent_count_and_every_boundary_flag() {
        let mut original = Paragraph {
            line_segs: vec![seg(0, 1000)],
            ..Default::default()
        };
        original.line_segs[0].line_spacing = 600;
        let mut shifted = original.clone();
        shifted.line_segs[0].v_pos = 700;
        shifted.line_segs[0].baseline_gap += 5;
        assert!(
            native_body_height_neutral(&original, &shifted),
            "position/baseline changes do not change extent"
        );
        for bit in [1, 2] {
            let mut boundary = shifted.clone();
            boundary.line_segs[0].flags ^= bit;
            assert!(
                !native_body_height_neutral(&original, &boundary),
                "page/column boundary changes disqualify"
            );
        }
        for bit in [0x04, 0x08] {
            let mut boundary = shifted.clone();
            boundary.header.break_type ^= bit;
            assert!(
                !native_body_height_neutral(&original, &boundary),
                "header page/column boundary changes disqualify"
            );
        }
        let mut taller = shifted.clone();
        taller.line_segs[0].line_height += 1;
        assert!(!native_body_height_neutral(&original, &taller));
        let mut count = shifted.clone();
        count.line_segs.push(count.line_segs[0]);
        assert!(
            !native_body_height_neutral(&original, &count),
            "same overall extent cannot hide changed line count"
        );
        let mut host = original.clone();
        host.controls
            .push(Control::Table(table_with(cell_with(&[0]))));
        let mut changed = host.clone();
        let Control::Table(table) = &mut changed.controls[0] else {
            unreachable!()
        };
        table.cells[0].paragraphs[0].line_segs[0].baseline_gap += 1;
        assert!(
            !native_body_height_neutral(&host, &changed),
            "changed nested cache disqualifies even equal table height"
        );
        let mut opaque = host.clone();
        let Control::Table(table) = &mut opaque.controls[0] else {
            unreachable!()
        };
        table.table_tail.push(1);
        assert!(
            !native_body_height_neutral(&host, &opaque),
            "opaque object changes cannot establish equal layout context"
        );
    }

    #[test]
    fn native_body_forward_guard_uses_source_boundaries_and_rejects_overlap() {
        let original = Paragraph {
            line_segs: vec![seg(1000, 1000)],
            ..Default::default()
        };
        let mut following = Paragraph {
            line_segs: vec![seg(3000, 1000)],
            ..Default::default()
        };
        fn entry(p: &Paragraph) -> Option<NativeBodyCache<'_>> {
            Some(NativeBodyCache {
                original: Some(p),
                floating_original: None,
                unchanged: true,
                successor_v_pos: None,
            })
        }
        assert!(native_body_suffix_fits(&original, entry(&following), 3000));
        assert!(!native_body_suffix_fits(&original, entry(&following), 3001));
        following.header.break_type = 4;
        assert!(native_body_suffix_fits(&original, entry(&following), 9000));
        following.header.break_type = 0;
        following.line_segs[0].flags = 2;
        assert!(native_body_suffix_fits(&original, entry(&following), 9000));
        following.line_segs[0].flags = 0;
        following.line_segs[0].v_pos = 500;
        assert!(
            native_body_suffix_fits(&original, entry(&following), 9000),
            "existing source backstep is a boundary"
        );
        following.line_segs.clear();
        assert!(
            !native_body_suffix_fits(&original, entry(&following), 1600),
            "no stored boundary cannot prove a safe keep"
        );
    }

    #[test]
    fn native_body_preservation_resets_at_the_next_section() {
        let mut original = hwp_convert::from_markdown("One\n\nTwo\n");
        original.meta.source_format = "hwp5".to_owned();
        for shape in &mut original.header.char_shapes {
            shape.base_size = 1000;
        }
        for shape in &mut original.header.para_shapes {
            shape.spacing_top = 0;
            shape.spacing_bottom = 0;
            shape.line_spacing_type = 0;
            shape.line_spacing = 160;
        }
        for (i, p) in original.sections[0].paragraphs.iter_mut().enumerate() {
            p.line_segs = vec![seg(i as i32 * 1600, 1000)];
            p.line_segs[0].line_spacing = 600;
        }
        original.sections.push(original.sections[0].clone());
        original.sections[1].paragraphs[0].line_segs[0].v_pos = 777;
        original.sections[1].paragraphs[1].line_segs[0].v_pos = 2377;
        let mut current = original.clone();
        let mut large = current.header.char_shapes[0].clone();
        large.base_size = 2000;
        current.header.char_shapes.push(large);
        current.sections[0].paragraphs[0].char_shape_runs = vec![(
            0,
            hwp_model::CharShapeId((current.header.char_shapes.len() - 1) as u16),
        )];
        current.sections[0].paragraphs[0].line_segs.clear();
        let source = original
            .sections
            .iter()
            .enumerate()
            .map(|(si, section)| {
                section
                    .paragraphs
                    .iter()
                    .enumerate()
                    .map(|(pi, p)| NativeBodyCache {
                        original: Some(p),
                        floating_original: None,
                        unchanged: !(si == 0 && pi == 0),
                        successor_v_pos: section
                            .paragraphs
                            .get(pi + 1)
                            .and_then(|p| p.line_segs.first())
                            .map(|line| line.v_pos),
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let mut fonts = FontStore::new_isolated();
        let mut warnings = RenderIssueAccumulator::new();
        let kept = synthesize_native_linesegs_seeded(
            &mut current,
            &mut fonts,
            &mut warnings,
            &BodyFlow::default(),
            &source,
        );
        assert!(
            !kept.contains(&(0, 1)),
            "first section stays in reflow after height change"
        );
        for pi in 0..2 {
            assert!(kept.contains(&(1, pi)), "next section starts fresh");
            assert_eq!(
                current.sections[1].paragraphs[pi].line_segs,
                original.sections[1].paragraphs[pi].line_segs
            );
        }
    }

    #[test]
    fn table_height_multi_paragraph_cell_is_not_double_counted() {
        // Four paragraphs at v_pos 0/1600/3200/4800 give cell line block 4800 + 1000.
        let h = table_height(&table_with(cell_with(&[0, 1600, 3200, 4800])));
        assert_eq!(h, 141 + (4800 + 1000) + 141 + TABLE_BLOCK_PADDING);
    }

    #[test]
    fn table_height_single_paragraph_cell_unchanged() {
        let h = table_height(&table_with(cell_with(&[0])));
        assert_eq!(h, 141 + 1000 + 141 + TABLE_BLOCK_PADDING);
    }

    /// `cells` as (first row, row span, last line `v_pos`), each cell in its own column.
    fn spanned_table(rows: u16, cells: &[(u16, u16, i32)]) -> Table {
        let mut table = table_with(cell_with(&[0]));
        table.rows = rows;
        table.cols = cells.len() as u16;
        table.cells = cells
            .iter()
            .enumerate()
            .map(|(col, &(row, row_span, last))| Cell {
                row,
                row_span,
                col: col as u16,
                ..cell_with(&[last])
            })
            .collect();
        table
    }

    /// #912: when a merged cell needs more than the rows it covers, the table grows by the
    /// difference (71 tables saved by Hangul, issue #912).
    #[test]
    fn table_height_includes_a_merged_cell_taller_than_its_rows() {
        let row = 141 + 1000 + 141;
        let need = 141 + (8000 + 1000) + 141;
        let height = |rows, cells: &[_]| table_height(&spanned_table(rows, cells));
        assert_eq!(
            height(2, &[(0, 2, 8000), (0, 1, 0), (1, 1, 0)]),
            need + TABLE_BLOCK_PADDING
        );
        // A row outside the merged cell keeps its own height.
        assert_eq!(
            height(3, &[(0, 2, 8000), (0, 1, 0), (1, 1, 0), (2, 1, 0)]),
            need + row + TABLE_BLOCK_PADDING
        );
        // A merged cell that fits adds nothing.
        assert_eq!(
            height(2, &[(0, 2, 1000), (0, 1, 0), (1, 1, 0)]),
            2 * row + TABLE_BLOCK_PADDING
        );
    }

    /// Merged cells are taken by their end row, whatever their order: the row the first one grew
    /// counts for the next one that covers it.
    #[test]
    fn table_height_takes_merged_cells_by_their_end_row() {
        let row = 141 + 1000 + 141;
        let need = 141 + (8000 + 1000) + 141;
        for cells in [
            [(0, 2, 8000), (1, 2, 8000), (0, 1, 0), (1, 1, 0), (2, 1, 0)],
            [(1, 2, 8000), (0, 2, 8000), (0, 1, 0), (1, 1, 0), (2, 1, 0)],
        ] {
            // Row 1 grows to `need - row`, so rows 1 and 2 lack `row - row` = 0 of `need`.
            assert_eq!(
                table_height(&spanned_table(3, &cells)),
                need + row + TABLE_BLOCK_PADDING
            );
        }
        // Spans and rows past the grid come from untrusted files.
        let wild = spanned_table(2, &[(0, u16::MAX, i32::MAX), (9, 2, 8000), (0, 1, 0)]);
        assert_eq!(table_height(&wild), i32::MAX);
    }

    #[test]
    fn table_height_empty_cell_falls_back() {
        // With no paragraphs, the cell line block is zero; only margins remain and fallback does not panic.
        let h = table_height(&table_with(cell_with(&[])));
        assert_eq!(h, 141 + 141 + TABLE_BLOCK_PADDING);
    }

    #[test]
    fn saved_body_cursor_follows_the_walks_two_readings() {
        // No table: the saved line block (0 + 1000) is the bottom, plus space-after 300.
        let mut plain = Paragraph {
            line_segs: vec![seg(0, 1000)],
            ..Default::default()
        };
        assert_eq!(saved_body_cursor(&plain, 300), Some(1300));

        // A table paragraph advances past the table, not past its text line (#462): the saved
        // entry position 0 plus the table's height, plus the same space-after.
        let table = table_with(cell_with(&[0]));
        let height = table_height(&table);
        plain.controls.push(Control::Table(table));
        assert_eq!(saved_body_cursor(&plain, 300), Some(height + 300));
        assert!(height > 1300, "the table reaches below the text line");
    }

    /// Rule B11 (#644) is a body rule: a kept table-only inline anchor inside a nested list
    /// (a cell) keeps the pre-#644 reading, the larger of the measured table and the saved line
    /// block, with no B11 line spacing, while the body reading takes the B11 line advance.
    #[test]
    fn b11_reads_body_anchors_only_never_nested_list_paragraphs() {
        let mut inner = table_with(cell_with(&[0]));
        inner.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            height: 3000,
            ..Default::default()
        });
        let height = table_height(&inner);
        let mut anchor = Paragraph {
            line_segs: vec![LineSeg {
                line_spacing: 1800,
                ..seg(0, 3000)
            }],
            ..Default::default()
        };
        anchor.controls.push(Control::Table(inner));
        assert!(
            inline_table_line_height(&anchor).is_some(),
            "a B11 anchor shape"
        );
        assert_eq!(
            saved_list_cursor(&anchor, 0),
            Some(height.max(3000)),
            "nested lists keep the pre-#644 reading"
        );
        assert_eq!(
            saved_body_cursor(&anchor, 0),
            Some(4800),
            "the body reading takes the B11 line advance"
        );
    }

    /// A kept body anchor that ahwp saved before #644 still carries the font line height (1000)
    /// under a taller inline table block (3000); an edit that continues the flow after it must
    /// start below the table, never inside it.
    #[test]
    fn a_kept_pre_b11_anchor_line_still_clears_its_table() {
        let mut inner = table_with(cell_with(&[0]));
        inner.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            height: 3000,
            ..Default::default()
        });
        let mut anchor = Paragraph {
            line_segs: vec![LineSeg {
                line_spacing: 600,
                ..seg(500, 1000)
            }],
            ..Default::default()
        };
        anchor.controls.push(Control::Table(inner));
        assert!(
            inline_table_line_height(&anchor).is_some(),
            "a B11 anchor shape"
        );
        let cursor = saved_body_cursor(&anchor, 300).expect("cursor");
        assert!(
            cursor >= 500 + 3000 + 300,
            "the next paragraph starts at {cursor}, inside the table that ends at 3500"
        );
    }

    /// A line break or tab makes a table-only paragraph more than one line, so B11 (one saved
    /// table line) does not apply on either the synthesis or the layout side.
    #[test]
    fn a_line_break_or_tab_takes_a_table_paragraph_off_b11() {
        let mut inner = table_with(cell_with(&[0]));
        inner.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: true,
            height: 3000,
            ..Default::default()
        });
        let mut anchor = Paragraph::default();
        anchor.controls.push(Control::Table(inner));
        assert!(inline_table_line_height(&anchor).is_some());
        let mut broken = anchor.clone();
        broken.chars.push(hwp_model::HwpChar::CharCtrl(
            hwp_model::ctrl_char::LINE_BREAK,
        ));
        assert_eq!(inline_table_line_height(&broken), None, "line break");
        let mut tabbed = anchor;
        tabbed.chars.push(hwp_model::HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::TAB,
            payload: vec![0; 12],
        });
        assert_eq!(inline_table_line_height(&tabbed), None, "tab");
    }
}

/// Regression coverage for #426: an anchor prepass that stops before it collected every
/// paragraph must not publish its unvisited slots as measured positions.
///
/// Every fixture paginates from geometry that exists without any font: a body paragraph
/// advances 1600 HWPUNIT plus 300 of space-after, an empty cell paragraph is one 1000-HWPUNIT
/// line, and a line's baseline sits 1200 below its top with a 400 descent. The store is
/// isolated, so no host face is consulted and no assertion counts pages or reads glyph metrics.
#[cfg(test)]
mod anchor_prepass_tests {
    use super::*;
    use crate::issues::{RenderIssueAccumulator, RenderIssueCode};
    use hwp_model::{Cell, HwpUnit, ids::BorderFillId};

    /// Body height that holds two paragraph lines (0 and 1900) and moves the third to page 2.
    const TWO_LINE_BODY: i32 = 4000;
    /// Body height that holds one paragraph line, so a three-row table cannot share the page.
    const ONE_LINE_BODY: i32 = 2400;

    /// Zero-margin page of `height_hu` HWPUNIT: the body box is the whole page, so pagination
    /// follows flow geometry alone.
    fn set_body_height(doc: &mut Document, height_hu: i32) {
        for control in &mut doc.sections[0].paragraphs[0].controls {
            let Control::SectionDef(definition) = control else {
                continue;
            };
            let page = definition
                .page
                .as_mut()
                .expect("from_markdown defines a page");
            page.height = HwpUnit(height_hu);
            page.margin_top = HwpUnit(0);
            page.margin_bottom = HwpUnit(0);
            page.margin_header = HwpUnit(0);
            page.margin_footer = HwpUnit(0);
            page.margin_left = HwpUnit(0);
            page.margin_right = HwpUnit(0);
        }
    }

    /// A body-flow table (`treat_as_char == false`), the shape that makes a section read
    /// prepass anchors. Its cells hold one empty paragraph each.
    fn floating_table(rows: u16, row_height: i32) -> Table {
        let cells = (0..rows)
            .map(|row| Cell {
                list_attr: 0,
                col: 0,
                row,
                col_span: 1,
                row_span: 1,
                width: HwpUnit(20000),
                height: HwpUnit(row_height),
                margins: [0; 4],
                border_fill: BorderFillId(1),
                header_tail: Vec::new(),
                paragraphs: vec![Paragraph::default()],
            })
            .collect();
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: Some(hwp_model::GsoPlacement {
                treat_as_char: false,
                vert_rel_to: 2,
                horz_rel_to: 3,
                ..Default::default()
            }),
            attr: 1,
            rows,
            cols: 1,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: vec![1; usize::from(rows)],
            border_fill: BorderFillId(1),
            table_tail: Vec::new(),
            cells,
            caption: None,
            extras: Vec::new(),
        }
    }

    fn issue_count(report: &crate::issues::RenderIssueReport, code: RenderIssueCode) -> u64 {
        report
            .issues
            .iter()
            .filter(|issue| issue.code == code)
            .map(|issue| issue.count)
            .sum()
    }

    fn synthesize_complete(
        doc: &mut Document,
    ) -> (crate::layout::BodyAnchors, crate::issues::RenderIssueReport) {
        let mut store = FontStore::new_isolated();
        let mut warnings = RenderIssueAccumulator::new();
        let anchors = synthesize_linesegs_inner(
            doc,
            &mut store,
            &mut warnings,
            None,
            &BodyFlow::default(),
            None,
        )
        .expect("a floating-table section runs the prepass");
        (anchors, warnings.finish())
    }

    fn synthesize_with_prepass_limit(
        doc: &mut Document,
        page_limit: usize,
    ) -> (crate::layout::BodyAnchors, crate::issues::RenderIssueReport) {
        let mut store = FontStore::new_isolated();
        let mut warnings = RenderIssueAccumulator::new();
        let anchors =
            synthesize_linesegs_with_prepass_page_limit(doc, &mut store, &mut warnings, page_limit)
                .expect("a floating-table section runs the prepass");
        (anchors, warnings.finish())
    }

    /// Rule B11 (#644) in a floating-table section, which takes its anchors from the cacheless
    /// prepass: a table-only inline anchor whose object block (here a one-row strip 8000
    /// tall with 1000 of outer margins) does not fit below its entry moves whole to the next page, and its line
    /// moves with it. The synthesized line must start that page, never end below the body.
    #[test]
    fn a_floating_section_moves_an_unfitting_b11_line_with_its_table() {
        let mut moved = false;
        for filler in 20..40 {
            let mut md = String::new();
            for i in 0..filler {
                md.push_str(&format!("본문 {i}\n\n"));
            }
            md.push_str("### 1. 절 제목\n\n뒷 문단\n");
            let mut doc = hwp_convert::from_markdown(&md);
            hwp_convert::report_blocks::apply_section_strips(&mut doc);
            doc.sections[0].paragraphs[0]
                .controls
                .push(Control::Table(floating_table(1, 1000)));
            let strip = doc.sections[0]
                .paragraphs
                .iter()
                .position(|p| inline_table_line_height(p).is_some())
                .expect("strip");
            for c in &mut doc.sections[0].paragraphs[strip].controls {
                if let Control::Table(t) = c {
                    t.cells.iter_mut().for_each(|cell| cell.height.0 = 8000);
                    t.placement.as_mut().expect("placement").out_margins[2..].fill(500);
                }
            }
            let content_h = {
                let pg = doc.sections[0]
                    .section_def()
                    .and_then(|d| d.page.as_ref())
                    .expect("page def");
                body_box(pg, pg.height.0).height_hu
            };
            let (anchors, _) = synthesize_complete(&mut doc);
            assert!(anchors.section_complete(0));
            let line = doc.sections[0].paragraphs[strip].line_segs[0];
            assert_eq!(line.line_height, 9000);
            assert!(
                line.v_pos + line.line_height <= content_h,
                "filler={filler}: the B11 line ends at {} below the body ({content_h})",
                line.v_pos + line.line_height
            );
            if line.v_pos == 0 && line.flags & 0x1 != 0 {
                moved = true;
            }
        }
        assert!(moved, "no filler count moved the B11 line to a new page");
    }

    /// Ordinary complete pass: measured anchors drive the section, including the page-top anchor
    /// whose `starts_page` still has to reach the synthesized first line.
    #[test]
    fn complete_prepass_publishes_every_measured_anchor_and_its_page_start() {
        let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n");
        set_body_height(&mut doc, TWO_LINE_BODY);
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Table(floating_table(1, 1000)));

        let (anchors, warnings) = synthesize_complete(&mut doc);
        assert!(anchors.completed(), "an unconstrained prepass completes");
        assert!(anchors.section_complete(0));
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::AnchorPrepassIncomplete),
            0,
            "a complete pass reports no fallback"
        );

        let page_top = anchors.slot(0, 2).expect("third paragraph visited");
        assert!(
            page_top.starts_page,
            "fixture: the third paragraph's first line opens page 2"
        );
        for (pi, para) in doc.sections[0].paragraphs.iter().enumerate().take(3) {
            let anchor = anchors
                .slot(0, pi)
                .unwrap_or_else(|| panic!("paragraph {pi} visited"));
            let first = &para.line_segs[0];
            assert_eq!(
                first.v_pos, anchor.v_pos,
                "paragraph {pi} publishes its measured anchor, not a base-cursor position"
            );
            assert_eq!(
                first.flags & 0x1 != 0,
                anchor.starts_page,
                "paragraph {pi} keeps the measured page-start bit"
            );
        }
    }

    /// Stop inside a paragraph's own line pagination: the third paragraph's first line opens
    /// page 2, which is the document's first page transition, so the fourth paragraph is never
    /// visited and its slot stays empty.
    #[test]
    fn prepass_stop_during_paragraph_pagination_never_publishes_a_default_zero_anchor() {
        let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n\nD\n");
        set_body_height(&mut doc, TWO_LINE_BODY);
        doc.sections[0].paragraphs[3]
            .controls
            .push(Control::Table(floating_table(1, 500)));

        let (anchors, warnings) = synthesize_with_prepass_limit(&mut doc, 0);
        let opening = anchors.slot(0, 2).expect("third paragraph visited");
        assert!(
            opening.starts_page,
            "fixture: the stop happens where the third paragraph's first line opens page 2"
        );
        assert!(
            anchors.slot(0, 3).is_none(),
            "the fourth paragraph was never visited"
        );
        assert!(
            !anchors.completed(),
            "a page-budget stop is not a complete pass"
        );
        assert!(!anchors.section_complete(0));
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::AnchorPrepassIncomplete),
            1,
            "the section reports its fallback once, not once per paragraph"
        );
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::LayoutBudgetExceeded),
            1,
            "the prepass's own budget diagnostic reaches the caller"
        );

        let first = &doc.sections[0].paragraphs[3].line_segs[0];
        assert_ne!(
            first.v_pos, 0,
            "an unvisited anchor must not be published as a default-zero position"
        );
    }

    /// Stop inside the floating table's own page transition, after every paragraph's anchor was
    /// already recorded: the slots cannot reveal this stop, so the completion result has to.
    #[test]
    fn prepass_stop_during_floating_table_continuation_still_reports_incomplete() {
        let mut doc = hwp_convert::from_markdown("A\n\nB\n");
        set_body_height(&mut doc, ONE_LINE_BODY);
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Table(floating_table(3, 1000)));

        let (anchors, warnings) = synthesize_with_prepass_limit(&mut doc, 0);
        assert!(
            anchors.slot(0, 0).is_some() && anchors.slot(0, 1).is_some(),
            "every paragraph's anchor was recorded before the table needed its next page"
        );
        assert!(
            !anchors.completed(),
            "a stop after the last anchor still leaves the prepass incomplete"
        );
        assert!(!anchors.section_complete(0));
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::AnchorPrepassIncomplete),
            1
        );
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::LayoutBudgetExceeded),
            1
        );

        let measured = anchors.slot(0, 1).expect("second paragraph visited");
        assert!(
            measured.starts_page,
            "fixture: the second paragraph opens a page once the table continues"
        );
        let first = &doc.sections[0].paragraphs[1].line_segs[0];
        assert_eq!(
            first.flags & 0x1,
            0,
            "the base cursor fallback must not apply a page-start flag it did not measure"
        );
    }

    /// Stop inside the first section leaves a later floating-table section unvisited; it must be
    /// reported and laid out by the base cursor, not from empty slots.
    #[test]
    fn prepass_stop_leaves_a_later_section_unvisited_and_reported() {
        let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n\nD\n");
        set_body_height(&mut doc, TWO_LINE_BODY);
        let mut later = hwp_convert::from_markdown("E\n\nF\n");
        set_body_height(&mut later, TWO_LINE_BODY);
        later.sections[0].paragraphs[1]
            .controls
            .push(Control::Table(floating_table(1, 500)));
        doc.sections.push(later.sections.remove(0));

        let (anchors, warnings) = synthesize_with_prepass_limit(&mut doc, 0);
        assert!(
            anchors.slot(0, 2).is_some(),
            "fixture: the stop happens inside section 0's paragraph pagination"
        );
        assert!(
            anchors.slot(1, 0).is_none() && anchors.slot(1, 1).is_none(),
            "the later section is never visited"
        );
        assert!(!anchors.completed());
        assert!(!anchors.section_complete(1));
        assert_eq!(
            issue_count(&warnings, RenderIssueCode::AnchorPrepassIncomplete),
            1,
            "only the floating-table section consumes anchors and reports"
        );

        assert!(
            !doc.sections[1].paragraphs[0].line_segs.is_empty(),
            "the fallback still synthesizes the unvisited section"
        );
        let first = &doc.sections[1].paragraphs[1].line_segs[0];
        assert_ne!(
            first.v_pos, 0,
            "an unvisited later section is not published as default-zero anchors"
        );
    }
}

/// B24 exclusions (#888): every shape no Hangul sample covers keeps the text-only line (#410), so
/// `inline_picture_line_height` returns `None` for it. Each case changes one predicate on a
/// paragraph that otherwise qualifies, and the baseline test pins that the base qualifies.
#[cfg(test)]
mod inline_picture_line_tests {
    use super::*;
    use hwp_model::{
        BinRef, Caption, CaptionDirection, CaptionSide, GsoPlacement, HwpChar, HwpUnit, Picture,
    };

    const HEIGHT: i32 = 3402;

    fn picture() -> Picture {
        Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(5000),
            height: HwpUnit(HEIGHT),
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
            bin_ref: BinRef::ItemRef("image".to_string()),
            extras: Vec::new(),
        }
    }

    fn para_with(picture: Picture) -> Paragraph {
        Paragraph {
            controls: vec![Control::Picture(picture)],
            ..Paragraph::default()
        }
    }

    /// HWP 5.0 object-common payload with `attr` at 0 and the four outer margins at 24..32.
    fn common_data(attr: u32, margins: [u16; 4]) -> Vec<u8> {
        let mut data = vec![0u8; 46];
        data[0..4].copy_from_slice(&attr.to_le_bytes());
        for (i, m) in margins.iter().enumerate() {
            data[24 + i * 2..26 + i * 2].copy_from_slice(&m.to_le_bytes());
        }
        data
    }

    fn placed(affect: bool, margins: [u16; 4]) -> Picture {
        Picture {
            placement: Some(GsoPlacement {
                treat_as_char: true,
                affect_line_spacing: affect,
                out_margins: margins,
                ..GsoPlacement::default()
            }),
            ..picture()
        }
    }

    fn equation() -> Control {
        Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"eqed",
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

    #[test]
    fn qualifying_pictures_raise_the_line() {
        assert_eq!(
            inline_picture_line_height(&para_with(picture())),
            Some(HEIGHT)
        );
        let hwp5 = Picture {
            common_data: common_data(0, [0; 4]),
            ..picture()
        };
        assert_eq!(inline_picture_line_height(&para_with(hwp5)), Some(HEIGHT));
        assert_eq!(
            inline_picture_line_height(&para_with(placed(false, [0; 4]))),
            Some(HEIGHT)
        );
    }

    #[test]
    fn placement_outer_margins_keep_the_text_line() {
        for side in 0..4 {
            let mut margins = [0u16; 4];
            margins[side] = 283;
            let para = para_with(placed(false, margins));
            assert_eq!(inline_picture_line_height(&para), None, "margin {side}");
        }
    }

    #[test]
    fn placement_affect_line_spacing_keeps_the_text_line() {
        assert_eq!(
            inline_picture_line_height(&para_with(placed(true, [0; 4]))),
            None
        );
    }

    #[test]
    fn common_data_outer_margins_keep_the_text_line() {
        for side in 0..4 {
            let mut margins = [0u16; 4];
            margins[side] = 283;
            let para = para_with(Picture {
                common_data: common_data(0, margins),
                ..picture()
            });
            assert_eq!(inline_picture_line_height(&para), None, "margin {side}");
        }
    }

    #[test]
    fn common_data_affect_bit_keeps_the_text_line() {
        let para = para_with(Picture {
            common_data: common_data(0b100, [0; 4]),
            ..picture()
        });
        assert_eq!(inline_picture_line_height(&para), None);
    }

    #[test]
    fn floating_picture_keeps_the_text_line() {
        let para = para_with(Picture {
            treat_as_char: false,
            ..picture()
        });
        assert_eq!(inline_picture_line_height(&para), None);
    }

    #[test]
    fn caption_keeps_the_text_line() {
        let para = para_with(Picture {
            caption: Some(Caption {
                side: CaptionSide::Bottom,
                direction: CaptionDirection::Horizontal,
                gap: 850,
                width: None,
                last_width: 0,
                paragraphs: vec![Paragraph::default()],
            }),
            ..picture()
        });
        assert_eq!(inline_picture_line_height(&para), None);
    }

    #[test]
    fn text_line_break_and_tab_keep_the_text_line() {
        for ch in [
            HwpChar::Text('a'),
            HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK),
            HwpChar::tab(4000, 0, 1),
        ] {
            let mut para = para_with(picture());
            para.chars.push(ch.clone());
            assert_eq!(inline_picture_line_height(&para), None, "{ch:?}");
        }
    }

    #[test]
    fn a_second_object_keeps_the_text_line() {
        let mut two_pictures = para_with(picture());
        two_pictures.controls.push(Control::Picture(picture()));
        assert_eq!(inline_picture_line_height(&two_pictures), None);
        let mut with_equation = para_with(picture());
        with_equation.controls.push(equation());
        assert_eq!(inline_picture_line_height(&with_equation), None);
    }
}

#[test]
fn column_fit_reports_only_actual_page_changes() {
    let mut page = ColumnPage {
        count: 2,
        top: 1000,
        ..Default::default()
    };
    let mut v = 8000;
    assert!(!page.fit(&mut v, 2000, 10000));
    assert_eq!((page.column, v), (1, 0));
    v = 8000;
    assert!(
        page.fit(&mut v, 2000, 10000),
        "last column wraps to a new page"
    );
    assert_eq!((page.column, page.top, v), (0, 0, 0));
    page.start_region(1);
    v = 8000;
    assert!(page.fit(&mut v, 3000, 10000), "single column also wraps");
}
