//! Per-(page, segment) geometry rows: where each source segment landed on the page.
//!
//! # What a row is
//!
//! One row per (segment, page) pair. A segment that flows across a page break yields one row
//! per page it touches, each with its own box and its own character range (D-09); that falls
//! out of recording item spans per page rather than per segment, so there is no cross-reference
//! to compute. A segment whose layout produced no display item at all — a bookmark is invisible
//! by design — yields a row with **no box** and a character range (D-08a). A zero-extent
//! rectangle is never fabricated for it: "invisible" and "a dot at the origin" are different
//! claims.
//!
//! A segment id is **not unique** in this set, and not only because of page splits: the header
//! rows of a table that splits are replayed on the following page, so the same `cell` id is
//! reported again with a different box, and two fragments of one cell that land in different
//! columns of a multi-column section stay separate rows rather than being unioned across the
//! gutter. A body paragraph that continues in the next column has one row per column, also when
//! the columns meet without a gap. Do not key a map by id alone, and do not assume one row per
//! (id, page) either.
//!
//! # Units and coordinate spaces
//!
//! Boxes are points with the page origin at top-left and y downward — the [`crate::display`]
//! contract, read straight off the `DisplayList` before any backend applies its own transform.
//! PNG, SVG and PDF therefore share one set of numbers and the PDF backend's internal y-flip
//! never reaches a published coordinate (D-07).
//!
//! Character ranges are **UTF-16 code units into the source paragraph**. That is a different
//! space from the segment envelope's Unicode scalar offsets into the markdown output, and the
//! two must never be mixed: the **segment id is the only join key** between a geometry row and
//! an envelope segment. See [`CharRange`].
//!
//! # The join is total, in both directions
//!
//! Every row's id names an envelope segment and every envelope `para`, `table`, `cell` and
//! `bookmark` segment has a row, wherever it lies. The two crates derive ids
//! independently, so this holds because both sides follow the same rules, not because they
//! share code, and the cross-artifact join test in `crates/hwp-cli/tests/render_layout.rs`
//! checks it on every document the host has.
//!
//! A paragraph that shapes no text but is still drawn used to break it (#285): one holding
//! only a drawing object (`gso `) got a row with a real box and no envelope segment at all
//! (`outline.hwp`, one page holding only a drawing, had a row against an envelope of zero
//! segments). The envelope now publishes a point `para` segment for it, and for a paragraph of
//! whitespace, which this module records as shaped text.
//!
//! # What has a row
//!
//! **Kinds.** Only `para`, `table`, `cell` and `bookmark` produce rows. The envelope's other
//! three kinds do not: a `run` has no separate geometry here, an `image`'s display item folds
//! into the row of the paragraph that carries it, and a `field` does likewise. A consumer
//! hit-testing an image or a field resolves it through its enclosing paragraph's row.
//!
//! **Places: everywhere the envelope has a paragraph, at any depth.** A body paragraph opens
//! its span in the body loop ([`SegmentRecorder::begin_paragraph`]); a table and its cells open
//! theirs wherever the table is laid out, and a cell's paragraphs open theirs in
//! `layout_box_para_iter` ([`SegmentRecorder::begin_cell_paragraph`]), whose objects - a
//! nested table, a bookmark, a drawing object - then nest under that span (#283).
//!
//! The text of a drawing object - a text box, an HWPX shape or container - opens its spans in
//! `layout_box_para_iter` too ([`SegmentRecorder::begin_drawing_paragraph`]). The envelope
//! numbers it `[para, control, n]` across ALL of the object's lists, so a caller that lays it
//! out in pieces - a linked text box split into columns, a container's lists each in its own
//! box - passes the offset of each piece's first paragraph (#350). Text the renderer never lays
//! out - an object it cannot place, a kind no layout arm draws - still gets its rows, empty,
//! through [`SegmentRecorder::unlaid`]. Each path is built the way the envelope builds it, one
//! `child(base_path(), index)` at a time.
//!
//! Everything else `layout_box_para_iter` lays out passes it no recorder, and each call site
//! says why: captions and notes, which have no envelope segment; headers and footers, which
//! the default envelope excludes; and the measurement pass, which draws on a scratch page.
//! Such content resolves through the enclosing paragraph's row, whose span contains it.
//!
//! **Segments that produce nothing at all.** A paragraph row with *nothing measured* - no box
//! and no range - would join to nothing: `hwp-convert` emits no envelope segment for the
//! completely empty paragraph, nor for the unanchored `bokm` control (no anchor character, no
//! segment). ONE RULE, NOT TWO COINCIDENCES: it is applied once in
//! `SegmentRecorder::keep_rows` rather than case by case.
//!
//! "Nothing measured" is judged **only on the evidence the kind can carry**, which is why
//! `table` and `cell` are exempt. Their [`SegmentRow::chars`] is `None` BY DESIGN - they span
//! several source paragraphs, so no single paragraph's offsets describe them - so for them the
//! rule would silently collapse to "has a box", which is a different rule. A borderless table
//! whose cells are empty produces no display item, and dropping it would delete an ordinary
//! HWP construct from the published geometry; both kinds also always have an envelope segment,
//! so their ids never join to nothing. Adding a kind whose `chars` is structurally `None`
//! means adding it to that exemption, not writing a new special case.
//!
//! A paragraph the envelope ALWAYS has a segment for ([`always_has_para_segment`]) - one with
//! any text, or one holding an object (a table, a picture, an equation, a chart, a drawing) - is exempt
//! for the same reason, once.
//! Two ordinary things make such a paragraph draw nothing: its object drew nothing (the
//! paragraph anchoring that borderless empty table), or every line of a cell paragraph was
//! clipped at the cell's edge, which `layout_box_para_iter` does to a line that a shift would
//! push out of the cell and reports as `table_cell_content_overflow`. Either way the paragraph
//! keeps exactly ONE row, and only when it has no measured row anywhere: `box` null (nothing
//! was drawn, so no rectangle is invented - D-08a) and `chars` null (it drew none of its
//! characters, so it claims none, and the ranges of a paragraph's rows still partition what was
//! drawn). A partially clipped paragraph publishes the rows of the lines it drew, as before.
//!
//! Pinned by `a_bookmark_with_no_anchor_character_produces_no_row`,
//! `an_empty_paragraph_produces_no_row`,
//! `a_borderless_table_with_empty_cells_keeps_every_row`,
//! `a_fully_clipped_cell_paragraph_keeps_one_empty_row` and
//! `a_partially_clipped_cell_paragraph_publishes_the_lines_it_drew`, and backstopped end to end
//! by the cross-artifact join-key test, which is what found the empty-paragraph half.
//!
//! **Page furniture.** Page borders, column dividers, headers, footers, page numbers and note
//! blocks carry no segment and produce no row. Borders and dividers are prepended after spans
//! are resolved, so they cannot fall inside one. The rest are emitted at page finalization,
//! which can happen while a paragraph span is still open, so the recorder is told where content
//! ended ([`SegmentRecorder::content_end`]) and a span never reaches past that boundary. The
//! furniture-exclusion tests in this module pin both halves.
//!
//! # Row count bound
//!
//! Recording is opt-in ([`layout_document_with_segments`](crate::layout::layout_document_with_segments)),
//! so an ordinary render pays nothing. When it is on, the rows are capped at [`MAX_SEGMENT_ROWS`]
//! and [`SegmentMap::truncated`] says so, because an untrusted document drives the segment count
//! (T-05-04-01). Whether a span drew something is known only when its section is laid out, so
//! [`SegmentRecorder::resolve`] applies the cap: a part that is in no row takes no place under it,
//! and the rows are those of the spans that opened first (#1070). Until then the recorder holds at
//! most [`MAX_PENDING_SPANS`]. The upstream `LayoutBudget` still caps the item count a single span
//! can union.

use crate::display::{Item, PageList};
use crate::item_bounds;
use crate::segment_id::{self, SegmentPath};
use hwp_model::Control;
use hwp_model::control::{Cell, GenericControl, Table};
use hwp_model::paragraph::{HwpChar, Paragraph};

/// Upper bound on the rows of one document, counted before [`SegmentRecorder::finish`] joins the
/// fragments of a segment.
pub const MAX_SEGMENT_ROWS: usize = 100_000;

/// Upper bound on the spans held for the section being laid out.
// ponytail: a blank body paragraph holds no span, one that only holds a picture up to three for its
// one row, and one of text at most two that draw nothing, so four times the rows reach the row cap
// first. Empty paragraphs in cells, as in a header row that repeats on every page, all count here:
// #1080.
const MAX_PENDING_SPANS: usize = 4 * MAX_SEGMENT_ROWS;

/// `kind` values, matching the segment envelope's own kind strings.
pub mod kind {
    pub const PARA: &str = "para";
    pub const TABLE: &str = "table";
    pub const CELL: &str = "cell";
    pub const BOOKMARK: &str = "bookmark";
}

/// A box in points, page origin at top-left, y downward.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxPt {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// A half-open character range in **UTF-16 code units into the source paragraph**.
///
/// This is `ShapedRun::start_wchar`'s space, which line wrapping maintains through
/// `shape::slice_with_sources`. It is **not** the segment envelope's space: `hwp cat
/// --segments` publishes Unicode scalar offsets into the *markdown output*. The two disagree on
/// any document with a non-BMP character, a table, or an image reference, and nothing converts
/// between them — the **segment id is the only join key** between the two artifacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharRange {
    pub start: u32,
    pub end: u32,
}

/// One segment's contribution to one page.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentRow {
    /// Zero-based index into `DisplayList::pages`.
    pub page: usize,
    /// One of [`kind`]'s constants.
    pub kind: &'static str,
    /// The segment id, derived by [`crate::segment_id`] — the join key to the envelope.
    pub id: String,
    /// The union of this segment's own display items on this page, in points. `None` for a
    /// segment that produced no display item (D-08a).
    pub bbox: Option<BoxPt>,
    /// The source characters this row covers, or `None`.
    ///
    /// Four different things produce a `None`. Always on `table` and `cell` rows: they span
    /// several source paragraphs, so no single paragraph's offsets describe them. Also on a
    /// `para` row whose paragraph shapes no text of its own because its content is entirely an
    /// anchored object - the paragraph carrying a table, or one holding only a drawing, text
    /// box included: a text box's glyphs belong to the rows of its own paragraphs. That second
    /// case is not rare: on `fixtures/samples/report-tables.hwpx`, 11 of the 219 published
    /// `para` ids carry `None` here - the ten table-anchoring paragraphs, six of them inside
    /// cells and one inside a text box, and the paragraph holding that text box. Also on a
    /// row that draws only the generated list marker or the objects of its paragraph, whose text
    /// is in another column or on another page, and on the one row kept for a paragraph that
    /// drew nothing. A consumer must check this on every kind, `para` included.
    pub chars: Option<CharRange>,
    /// How many display items this row's span covers on this page, nested child segments
    /// included. Diagnostic: it is a count, never an index — the indices themselves are
    /// resolved away before page furniture is prepended (see [`SegmentRecorder`]).
    pub item_count: usize,
}

/// The row set for one document.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SegmentMap {
    pub rows: Vec<SegmentRow>,
    /// The document exceeded [`MAX_SEGMENT_ROWS`] and recording stopped early.
    pub truncated: bool,
}

impl SegmentMap {
    /// The rows of one page, in recording order.
    pub fn page(&self, page: usize) -> impl Iterator<Item = &SegmentRow> {
        self.rows.iter().filter(move |row| row.page == page)
    }
}

/// One span still being filled.
struct OpenSpan {
    part: Part,
    uid: usize,
    kind: &'static str,
    id: String,
    path: SegmentPath,
    start_page: usize,
    start_item: usize,
    /// Page and item boundary after each drawn list marker. Markers are geometry only.
    marker_ends: Vec<(usize, usize)>,
    parent: Option<usize>,
    /// The cap was already reached when this span opened, so closing it records nothing.
    /// It still occupies the stack, because `end_segment` pops by position.
    dropped: bool,
    /// Items set aside now are placed for this span later ([`SegmentRecorder::claim`]).
    claimed: bool,
}

/// Which part of a body paragraph a span was recorded in. A paragraph that continues in the next
/// column has one part per column, and rows of two parts are never joined: at a zero gap their
/// boxes touch, so the boxes alone cannot tell them apart (#1010).
#[derive(Clone, Copy, Default)]
struct Part {
    column: isize,
    /// The part holds the objects of the paragraph, which are drawn after its text. It joins the
    /// text of its column whether or not the boxes touch, and names no characters.
    resumed: bool,
}

/// One closed span: an item-index range, possibly crossing pages.
pub(crate) struct Span {
    part: Part,
    kind: &'static str,
    id: String,
    start_page: usize,
    start_item: usize,
    /// See [`OpenSpan::marker_ends`].
    marker_ends: Vec<(usize, usize)>,
    end_page: usize,
    end_item: usize,
    chars: Option<CharRange>,
    /// The `uid` of the enclosing span, if any. A parent closes *after* its children, so this
    /// cannot be a span index at recording time; it is resolved through a uid map instead.
    uid: usize,
    parent: Option<usize>,
}

impl Span {
    /// A paragraph, or a part of one, that holds no item.
    fn is_blank(&self) -> bool {
        self.kind == kind::PARA
            && (self.start_page, self.start_item) == (self.end_page, self.end_item)
    }

    fn source_start(&self, page: usize, start: usize) -> usize {
        match self
            .marker_ends
            .binary_search_by_key(&page, |&(page, _)| page)
        {
            Ok(index) => start.max(self.marker_ends[index].1),
            Err(_) => start,
        }
    }
}

/// The owner of items that belong to no segment; no span has this uid.
const NO_SEGMENT: usize = usize::MAX;

#[derive(Clone)]
struct AttachedItems {
    owner: usize,
    page: usize,
    start: usize,
    end: usize,
    /// Source-bearing items only. Ordinary attachments, such as a picture
    /// and its caption on a body paragraph's paint layer, are geometry only.
    chars_from: Option<usize>,
}

/// Scratch spans and ranges owned by the piece waiting for a later page.
#[derive(Default)]
pub(crate) struct CarriedSegments {
    spans: Vec<Span>,
    attached: Vec<AttachedItems>,
}

/// The equal columns of a page, in points: `count` of them, each `width` wide and `gap` apart, the
/// first one at `left`. The text of the open paragraph has ended in the one with index `band`.
/// Unequal columns are placed only when the section holds no object.
#[derive(Clone, Copy)]
pub(crate) struct BodyColumns {
    pub left: f32,
    pub width: f32,
    pub gap: f32,
    pub count: usize,
    pub band: usize,
}

impl BodyColumns {
    /// The index of the column an object drawn at `x` belongs to: the last one that begins at or
    /// before it, the gap before a column included. Compared in quarter HWPUNIT, the finest step of an
    /// object centered in a column of an odd width: in points the two sums for one place can differ
    /// in the last bit.
    fn index_at(&self, x: f32) -> usize {
        let units = |points: f32| (points * 400.0).round();
        (1..self.count)
            .rev()
            .find(|&index| {
                let left = self.left + index as f32 * (self.width + self.gap) - self.gap;
                units(left) <= units(x)
            })
            .unwrap_or(0)
    }
}

/// Records which source segment produced which display items, as index spans around the
/// layout loops.
///
/// # The prepend hazard
///
/// `prepend_page_borders` and `prepend_col_dividers` splice items onto the **front** of
/// `page.items` after a section's pages are pushed, which shifts every item index recorded
/// against that page. So no index recorded here ever leaves this module: [`Self::resolve`] is
/// called at the end of each section, immediately **before** the prepends run, and turns the
/// spans into boxes and character ranges. A row carries a count, never an index. Do not
/// reintroduce an index-carrying row — the failure is silent and produces plausible-looking
/// boxes that are all wrong.
///
/// Provenance is recorded this way, and not as a field on `display::Item`, because `Item` has
/// 79 construction sites in `layout.rs`, plus an exhaustive match in every backend and in
/// `translate_item`. None of them change.
pub(crate) struct SegmentRecorder {
    enabled: bool,
    /// Ordinal of the page currently being filled: the index it will occupy in
    /// `DisplayList::pages`. Bumped by `push_page_checked`, the one place pages are pushed.
    page: usize,
    /// The path of the paragraph currently being laid out.
    para_path: SegmentPath,
    /// The column the open body paragraph is being laid out in, counted from the one it started
    /// in. See [`Part`].
    column: isize,
    /// The column of the open body paragraph its objects are anchored in: the one it started in,
    /// until [`Self::anchor_here`] moves it.
    anchor: isize,
    /// The columns of the page the open body paragraph's text ended on, for [`Self::object_column`].
    columns: Option<(BodyColumns, isize)>,
    open: Vec<OpenSpan>,
    spans: Vec<Span>,
    /// The spans of [`CarriedSegments`] that wait for their page. They opened before whatever is
    /// recorded until then, so [`Self::room`] counts them already.
    carried: usize,
    /// Monotonic span identity, so a child can name a parent that has not closed yet.
    next_uid: usize,
    /// Per page, the item count at which *content* ended and page furniture began. A span that
    /// is still open when a page is finalized would otherwise run to `page.items.len()` and
    /// swallow the note block, the note separator and the page number - inflating its box to
    /// the page bottom and polluting its character range with `start_wchar` values from a
    /// different source paragraph.
    content_end: std::collections::HashMap<usize, usize>,
    /// Ids of paragraphs the envelope always has a segment for (see [`always_has_para_segment`]),
    /// which `keep_rows` keeps one row for even when nothing was measured.
    segmented: std::collections::HashSet<String>,
    /// Item ranges placed away from their span's contiguous range, in page order. Rule B20 (#633) queues a floating
    /// picture in a paint layer and places it when the page's body content ends, after later
    /// paragraphs or before the first one, so its items cannot sit inside its paragraph's index
    /// span. [`Self::resolve`] adds them to that paragraph's row on that page.
    attached: Vec<AttachedItems>,
    /// Spans and attached ranges a per-page update visited, so a test can pin that the update
    /// touches only the current page's tail (#716).
    #[cfg(test)]
    visited: std::cell::Cell<usize>,
    /// `spans.len()` and `attached.len()` when the page being filled began: everything before
    /// them was pushed on an earlier page, so these are where the per-page updates start, kept
    /// in O(1) by [`Self::page_pushed`] and [`Self::resolve`] (#716).
    page_starts: (usize, usize),
    /// The part of each row in `map.rows`, until [`Self::finish`] joins the rows.
    row_parts: Vec<Part>,
    map: SegmentMap,
}

impl SegmentRecorder {
    /// A recorder that records. Used by
    /// [`layout_document_with_segments`](crate::layout::layout_document_with_segments).
    pub(crate) fn new() -> Self {
        Self {
            enabled: true,
            ..Self::disabled()
        }
    }

    /// A no-op recorder. Every ordinary render uses one, and so does every layout pass whose
    /// paragraphs this module does not record - a scratch or measurement page, page furniture,
    /// a caption (see `layout_box_para_iter`'s callers) - because recording there would
    /// attribute geometry to a segment that has no row by contract.
    pub(crate) fn disabled() -> Self {
        Self {
            enabled: false,
            page: 0,
            para_path: SegmentPath::default(),
            column: 0,
            anchor: 0,
            columns: None,
            open: Vec::new(),
            spans: Vec::new(),
            carried: 0,
            next_uid: 0,
            content_end: std::collections::HashMap::new(),
            segmented: std::collections::HashSet::new(),
            attached: Vec::new(),
            #[cfg(test)]
            visited: std::cell::Cell::new(0),
            page_starts: (0, 0),
            row_parts: Vec::new(),
            map: SegmentMap::default(),
        }
    }

    /// Content on the page being filled has ended and page furniture is about to be emitted:
    /// note blocks, the note separator, the page number. Call this immediately **before** that
    /// furniture, at every page-finalization site. The first call for a page wins, so a
    /// finalization sequence that emits furniture in several steps still records the boundary
    /// before the first of them.
    pub(crate) fn content_end(&mut self, page: &PageList) {
        if self.enabled {
            self.content_end
                .entry(self.page)
                .or_insert(page.items.len());
        }
    }

    /// A recorder for a scratch layout whose items the caller moves itself (#738: a
    /// switched-body crossing table cut into pieces on scratch pages). It shares this
    /// recorder's open spans and uid counter, so the spans it closes name their real parents;
    /// [`Self::absorb`] takes them back. Disabled when this recorder is, or has stopped recording.
    pub(crate) fn fork(&self) -> Self {
        let mut fork = Self::disabled();
        if !self.enabled || self.map.truncated {
            return fork;
        }
        fork.enabled = true;
        fork.para_path = self.para_path.clone();
        fork.column = self.column;
        fork.anchor = self.anchor;
        fork.open = self
            .open
            .iter()
            .map(|open| OpenSpan {
                part: open.part,
                uid: open.uid,
                kind: open.kind,
                id: open.id.clone(),
                path: open.path.clone(),
                start_page: 0,
                start_item: 0,
                marker_ends: Vec::new(),
                parent: open.parent,
                dropped: open.dropped,
                claimed: false,
            })
            .collect();
        fork.next_uid = self.next_uid;
        fork
    }

    /// Takes back the first piece of a scratch layout, deferring the other
    /// piece's spans and attached items until the page that actually receives it.
    pub(crate) fn absorb(
        &mut self,
        fork: Self,
        first: Option<(usize, usize)>,
        (rest_page, rest_len): (usize, usize),
    ) -> CarriedSegments {
        let mut later = CarriedSegments::default();
        if !self.enabled {
            return later;
        }
        self.next_uid = self.next_uid.max(fork.next_uid);
        // What the scratch layout recorded before it was full stays.
        let room = self.room();
        self.map.truncated |= fork.map.truncated;
        self.segmented.extend(fork.segmented);
        // The scratch layout holds its spans in the order they closed. Where not all of them have
        // room, those that opened first stay.
        let mut spans = fork.spans;
        if spans.len() > room {
            self.map.truncated = true;
            let mut order: Vec<_> = spans.iter().map(|s| (s.uid, s.start_page)).collect();
            let cut = *order.select_nth_unstable(room).1;
            spans.retain(|span| (span.uid, span.start_page) < cut);
        }
        for mut span in spans {
            let Some((offset, len)) = first.filter(|_| span.start_page != rest_page) else {
                // It opened before anything recorded from here on, so its place is taken now.
                self.carried += 1;
                later.spans.push(span);
                continue;
            };
            if span.end_page >= rest_page {
                let end = if span.end_page == rest_page {
                    span.end_item.min(rest_len)
                } else {
                    rest_len
                };
                if end > 0 {
                    later.attached.push(AttachedItems {
                        owner: span.uid,
                        page: rest_page,
                        start: 0,
                        end,
                        chars_from: (span.kind == kind::PARA)
                            .then(|| span.source_start(rest_page, 0).min(end)),
                    });
                }
            }
            let start = span.start_item.min(len);
            let end = if span.end_page == 0 {
                span.end_item.clamp(start, len)
            } else {
                len
            };
            span.marker_ends.retain_mut(|(page, index)| {
                if *page != span.start_page {
                    return false;
                }
                *page = self.page;
                *index = offset + (*index).clamp(start, end);
                true
            });
            span.start_page = self.page;
            span.end_page = self.page;
            span.start_item = offset + start;
            span.end_item = offset + end;
            self.spans.push(span);
        }
        later
    }

    /// Adds `part` ([`Self::part_to_come`]), which holds all `count` items of the piece, to `carried`.
    pub(crate) fn add_part(
        &mut self,
        carried: &mut CarriedSegments,
        part: Option<Span>,
        count: usize,
    ) {
        let Some(part) = part else {
            return;
        };
        if count == 0 {
            self.carried -= 1;
            return;
        }
        carried.spans.push(Span {
            end_item: count,
            ..part
        });
    }

    /// Registers a carried piece after it has reached its actual page. Empty
    /// spans (including bookmarks) must take that page even without geometry.
    pub(crate) fn attach_carried(&mut self, carried: CarriedSegments, at: usize, count: usize) {
        for mut span in carried.spans {
            self.carried = self.carried.saturating_sub(1);
            let start = span.start_item.min(count);
            let end = span.end_item.clamp(start, count);
            if end > start {
                self.attached.push(AttachedItems {
                    owner: span.uid,
                    page: self.page,
                    start: at + start,
                    end: at + end,
                    chars_from: (span.kind == kind::PARA)
                        .then(|| at + span.source_start(span.start_page, start).min(end)),
                });
            }
            span.start_page = self.page;
            span.end_page = self.page;
            span.start_item = at + start;
            span.end_item = at + start;
            span.marker_ends.clear();
            self.spans.push(span);
        }
        for mut items in carried.attached {
            let end = items.end.min(count);
            if end > items.start {
                items.page = self.page;
                items.chars_from = items
                    .chars_from
                    .map(|index| at + index.clamp(items.start, end));
                items.start += at;
                items.end = at + end;
                self.attached.push(items);
            }
        }
    }

    /// The innermost open span, which owns items a layout step sets aside now and places
    /// later ([`Self::items_attached`]).
    pub(crate) fn current_owner(&self) -> Option<usize> {
        self.open
            .last()
            .filter(|open| self.enabled && !open.dropped)
            .map(|open| open.uid)
    }

    /// [`Self::current_owner`] for items that are placed after the span closes, which holds the
    /// span also when nothing else is drawn in it.
    pub(crate) fn claim(&mut self) -> Option<usize> {
        if let Some(open) = self.open.last_mut() {
            open.claimed = true;
        }
        self.current_owner()
    }

    /// `count` items owned by span `owner` were placed at `at` on the page being filled,
    /// outside that span's own index range. Call it after any [`Self::items_inserted`] for the
    /// same insert; later inserts on the page must not precede them (rule B20 places them
    /// when the page's body content ends, so none does).
    pub(crate) fn items_attached(&mut self, owner: Option<usize>, at: usize, count: usize) {
        if let Some(owner) = owner.filter(|_| self.enabled && count > 0) {
            self.attached.push(AttachedItems {
                owner,
                page: self.page,
                start: at,
                end: at + count,
                chars_from: None,
            });
        }
    }

    /// The items of `page` from `start` on draw a chart of the innermost open span. In a body
    /// paragraph they count for its box and not for its characters, which the letters of a chart
    /// are not.
    // ponytail: body paragraphs only, an attached range is taken out of the boxes of the cell and
    // the table around it. Skip ranges of a child in `resolve` to cover a chart in a cell.
    pub(crate) fn chart_drawn(&mut self, start: usize, page: &PageList) {
        if self.open.len() == 1 {
            self.items_attached(self.current_owner(), start, page.items.len() - start);
        }
    }

    /// The page of span `owner`'s paragraph has just been pushed and its first line goes to the page
    /// that is now being filled, where its items start at `at`. The paragraph, the open spans in it
    /// (the table that moved) and the closed ones start there too, also when they paint nothing:
    /// bookmarks, the paragraphs of controls that are not drawn, and in columns the text part that
    /// [`Self::objects_in_columns`] closed.
    pub(crate) fn line_moved(&mut self, owner: Option<usize>, at: usize, page: &PageList) {
        let Some(owner) = owner.filter(|_| self.enabled) else {
            return;
        };
        for open in self.open.iter_mut().filter(|open| open.uid >= owner) {
            open.start_page = self.page;
            open.start_item = if open.uid == owner {
                at
            } else {
                page.items.len()
            };
        }
        // Spans are stored in the order they close, so these are the last ones, and the page that
        // is now being filled starts with them.
        let moves = |span: &&mut Span| span.uid >= owner;
        for span in self.spans.iter_mut().rev().take_while(moves) {
            // What they paint is attached to them, so their own range is empty.
            (span.start_page, span.end_page) = (self.page, self.page);
            (span.start_item, span.end_item) = (at, at);
            self.page_starts.0 -= 1;
        }
    }

    /// The owner of each of several items on the current page, in one sweep of ascending
    /// `indices`. An explicit attachment takes precedence over span intervals. Otherwise the
    /// covering interval with the highest uid owns the item, since a child opens after its
    /// parent.
    pub(crate) fn owners_at(&self, indices: &[usize], page_len: usize) -> Vec<Option<usize>> {
        if !self.enabled {
            return vec![None; indices.len()];
        }
        let page = self.page;
        let tail = self.page_spans_from();
        let from = self.page_attached_from();
        self.count_visited(self.spans.len() - tail + self.attached.len() - from);
        let mut intervals: Vec<_> = self.spans[tail..]
            .iter()
            .filter(|s| s.start_page <= page)
            .map(|s| {
                let lo = if s.start_page == page {
                    s.start_item
                } else {
                    0
                };
                let hi = if s.end_page == page {
                    s.end_item
                } else {
                    page_len
                };
                (lo, hi, false, s.uid)
            })
            .chain(
                self.open
                    .iter()
                    .filter(|o| !o.dropped && o.start_page <= page)
                    .map(|o| {
                        let lo = if o.start_page == page {
                            o.start_item
                        } else {
                            0
                        };
                        (lo, page_len, false, o.uid)
                    }),
            )
            .chain(
                self.attached[from..]
                    .iter()
                    .map(|items| (items.start, items.end, true, items.owner)),
            )
            .filter(|&(lo, hi, _, _)| lo < hi)
            .collect();
        intervals.sort_unstable();
        let mut heap = std::collections::BinaryHeap::new();
        let mut next = 0;
        indices
            .iter()
            .map(|&index| {
                while next < intervals.len() && intervals[next].0 <= index {
                    let (_, hi, attached, uid) = intervals[next];
                    heap.push((attached, uid, hi));
                    next += 1;
                }
                while heap.peek().is_some_and(|&(_, _, hi)| hi <= index) {
                    heap.pop();
                }
                heap.peek().map(|&(_, uid, _)| uid)
            })
            .collect()
    }

    /// The head of the page being filled was rebuilt in one step (rule B20's behind layer):
    /// the items at `moved` (old indices, ascending) and `inserted` new items now open the page,
    /// in whatever order, and every other item keeps its order after both.
    /// Every index the recorder holds for this page maps as those remaining items do, so a
    /// boundary `v` becomes `moved.len() + inserted + v - (moved items before v)`. One pass
    /// over the spans and attached ranges that reach this page, whatever the number of moved or
    /// inserted items.
    pub(crate) fn page_head_reordered(&mut self, moved: &[usize], inserted: usize) {
        if moved.is_empty() && inserted == 0 {
            return;
        }
        let head = moved.len() + inserted;
        self.remap_page(0, |v| head + v - moved.partition_point(|&m| m < v));
    }

    /// The `count` pictures of the page's header and footer were put at index `at` of the page
    /// being filled, right after its behind layer or after the background fills above that (#880).
    /// Every boundary at `at` belongs to the
    /// items that followed it. The pictures belong to no segment, so they are a hole in a span
    /// that continues from the page before, whose range on this page starts at zero.
    pub(crate) fn furniture_inserted(&mut self, at: usize, count: usize) {
        if count > 0 {
            self.remap_page(at, |v| v + count);
            self.items_attached(Some(NO_SEGMENT), at, count);
        }
    }

    /// Maps every index the recorder holds for this page and for an item at or after `from`.
    fn remap_page(&mut self, from: usize, map: impl Fn(usize) -> usize) {
        if !self.enabled {
            return;
        }
        let page = self.page;
        let map = |v: &mut usize| {
            if *v >= from {
                *v = map(*v);
            }
        };
        for open in &mut self.open {
            if open.start_page == page {
                map(&mut open.start_item);
            }
            if let Some((_, index)) = open.marker_ends.last_mut().filter(|(p, _)| *p == page) {
                map(index);
            }
        }
        let tail = self.page_spans_from();
        let first = self.page_attached_from();
        self.count_visited(self.spans.len() - tail + self.attached.len() - first);
        for span in &mut self.spans[tail..] {
            if span.start_page == page {
                map(&mut span.start_item);
            }
            if let Some((_, index)) = span.marker_ends.last_mut().filter(|(p, _)| *p == page) {
                map(index);
            }
            if span.end_page == page {
                map(&mut span.end_item);
            }
        }
        for items in &mut self.attached[first..] {
            debug_assert_eq!(items.page, page);
            if items.start < from {
                continue;
            }
            map(&mut items.start);
            map(&mut items.end);
            if let Some(chars_from) = &mut items.chars_from {
                map(chars_from);
            }
        }
        // The pictures of a header or footer are inserted after the content ended.
        if let Some(end) = self.content_end.get_mut(&page) {
            map(end);
        }
    }

    /// The first closed span that can touch the page being filled. Spans close in page order
    /// (`end_page` is the page counter at close, which only grows), so the ones ending before
    /// this page are a prefix and every per-page update starts after it (#716). The prefix end is
    /// recorded when the page begins, not searched for.
    fn page_spans_from(&self) -> usize {
        let from = self.page_starts.0;
        debug_assert_eq!(from, self.spans.partition_point(|s| s.end_page < self.page));
        from
    }

    /// The first attached range on the page being filled; they are recorded in page order.
    fn page_attached_from(&self) -> usize {
        let from = self.page_starts.1;
        debug_assert_eq!(
            from,
            self.attached
                .partition_point(|items| items.page < self.page)
        );
        from
    }

    #[cfg(test)]
    fn count_visited(&self, n: usize) {
        self.visited.set(self.visited.get() + n);
    }

    #[cfg(not(test))]
    fn count_visited(&self, _: usize) {}

    /// A page was pushed; the page being filled is the next one.
    pub(crate) fn page_pushed(&mut self) {
        if self.enabled {
            self.page += 1;
            self.page_starts = (self.spans.len(), self.attached.len());
        }
    }

    /// Whether nothing more is recorded: the section holds too many spans, or a part was dropped
    /// before. The rows stay a prefix of the document, also when empty parts leave places free.
    fn full(&self) -> bool {
        self.room() == 0
    }

    fn room(&self) -> usize {
        if self.map.truncated {
            return 0;
        }
        MAX_PENDING_SPANS.saturating_sub(self.spans.len() + self.open.len() + self.carried)
    }

    fn begin(&mut self, kind: &'static str, id: String, path: SegmentPath, page: &PageList) {
        if !self.enabled {
            return;
        }
        let dropped = self.full();
        self.map.truncated |= dropped;
        let parent = self.open.last().map(|open| open.uid);
        let uid = self.next_uid;
        self.next_uid += 1;
        self.open.push(OpenSpan {
            part: Part {
                column: self.column,
                resumed: false,
            },
            uid,
            kind,
            id,
            path,
            start_page: self.page,
            start_item: page.items.len(),
            marker_ends: Vec::new(),
            parent,
            dropped,
            claimed: false,
        });
    }

    /// Opens a body paragraph's span and makes its path the base for nested segments.
    pub(crate) fn begin_paragraph(
        &mut self,
        section: usize,
        para_index: usize,
        para: &Paragraph,
        page: &PageList,
    ) {
        if !self.enabled {
            return;
        }
        self.para_path = SegmentPath {
            section,
            indices: vec![para_index],
        };
        self.column = 0;
        self.anchor = 0;
        self.columns = None;
        self.begin_para(self.para_path.clone(), para, page);
    }

    /// The open body paragraph goes on in the next column of the page. A part that drew nothing is
    /// kept only in the columns where its objects can be placed; elsewhere it adds no row and moves
    /// on with the paragraph.
    pub(crate) fn next_column(&mut self, page: &PageList) {
        let next = self.column + 1;
        let end = (self.page, page.items.len());
        if let Some(open) = self.open.last_mut()
            && ![0, self.anchor].contains(&self.column)
            && (open.start_page, open.start_item) == end
        {
            self.column = next;
            open.part.column = next;
            return;
        }
        self.reopen_paragraph(next, page);
    }

    /// The first line of the open body paragraph went to a new page, so the paragraph has no part
    /// on the page before, not even an unmeasured one.
    pub(crate) fn begins_here(&mut self, page: &PageList) {
        if let Some(open) = self.open.last_mut() {
            open.start_page = self.page;
            open.start_item = page.items.len();
        }
    }

    /// The objects of the open body paragraph that follow its text are anchored in the column the
    /// text has reached: its first line moved there, or the paragraph went on to a new page.
    pub(crate) fn anchor_here(&mut self) {
        self.anchor = self.column;
    }

    /// The objects of the open body paragraph stay at the left edge of the body, `band` columns
    /// before the one the paragraph starts in, whatever column its text reaches on this page.
    pub(crate) fn anchor_at_left_edge(&mut self, band: usize) {
        self.anchor = self.column - band as isize;
    }

    /// The text of the open body paragraph of a section in columns has ended and its objects are
    /// placed next, in the column of their anchor unless [`Self::object_column`] finds them in
    /// another one of `columns`. When `para` has one, opens the paragraph's
    /// part there for them, so that no letter of a caption, a chart or an equation counts as text
    /// of the paragraph, and returns the span of the text, which still owns the background and
    /// the borders drawn after them. Text laid out over the whole body (`whole_body`) belongs to
    /// the column it is drawn in, as an object does.
    pub(crate) fn objects_in_columns(
        &mut self,
        para: &Paragraph,
        page: &PageList,
        columns: BodyColumns,
        whole_body: bool,
    ) -> Option<usize> {
        if !para.controls.iter().any(crate::gso::is_laid_object) {
            return None;
        }
        let text = self.current_owner();
        let first = self.column - columns.band as isize;
        self.columns = Some((columns, first));
        if whole_body {
            self.place_text(page, columns, first);
        }
        self.reopen_paragraph(self.anchor, page);
        if let Some(open) = self.open.last_mut() {
            open.part.resumed = true;
        }
        text
    }

    /// Gives the open text of a body paragraph the column it is drawn in on this page. A list marker
    /// stays at the left margin where the alignment moves the text, and becomes a part of its own,
    /// without characters, when that is another column.
    fn place_text(&mut self, page: &PageList, columns: BodyColumns, first: isize) {
        let full = self.full();
        let Some(open) = self.open.last_mut() else {
            return;
        };
        let here = open.start_page == self.page;
        let start = if here { open.start_item } else { 0 };
        let marker = open.marker_ends.last().filter(|end| end.0 == self.page);
        let text_start = marker.map_or(start, |end| end.1.max(start));
        let column = |from: usize, to: usize| {
            let drawn = union_bounds(page.items.get(from..to).unwrap_or(&[]))?;
            Some(first + columns.index_at(drawn.x0) as isize)
        };
        let marker = column(start, text_start);
        let text = column(text_start, page.items.len());
        if let Some(column) = text.or(marker) {
            open.part.column = column;
        }
        let (Some(marker), Some(_)) = (marker.filter(|_| here && marker != text), text) else {
            return;
        };
        if full {
            self.map.truncated = true;
            return;
        }
        open.start_item = text_start;
        open.marker_ends.clear();
        self.spans.push(Span {
            part: Part {
                column: marker,
                resumed: true,
            },
            kind: open.kind,
            id: open.id.clone(),
            start_page: self.page,
            start_item: start,
            marker_ends: Vec::new(),
            end_page: self.page,
            end_item: text_start,
            chars: None,
            uid: self.next_uid,
            parent: open.parent,
        });
        self.next_uid += 1;
    }

    /// The next object of the paragraph [`Self::objects_in_columns`] opened is drawn at `left`.
    /// Opens the part there when it is another one; does nothing, and asks nothing, inside a cell
    /// or an object or for a paragraph without such a part.
    pub(crate) fn object_column(&mut self, left: impl FnOnce() -> f32, page: &PageList) {
        if !self.open.last().is_some_and(|open| open.part.resumed) {
            return;
        }
        let Some((columns, first)) = &self.columns else {
            return;
        };
        let column = first + columns.index_at(left()) as isize;
        if self.column == column {
            return;
        }
        self.reopen_paragraph(column, page);
        if let Some(open) = self.open.last_mut() {
            open.part.resumed = true;
        }
    }

    /// The span that owns what is drawn for the open body paragraph at `left` on this page after
    /// its objects went on to it.
    pub(crate) fn owner_at(&mut self, left: f32, page: &PageList) -> Option<usize> {
        self.object_column(|| left, page);
        self.claim()
    }

    /// The part of the open body paragraph for the piece of its next object that goes to a later
    /// page, at `left` there. It takes its room now, until [`Self::add_part`] and
    /// [`Self::attach_carried`]. Ask before the object opens its own spans, which own its items.
    pub(crate) fn part_to_come(&mut self, left: f32) -> Option<Span> {
        let (columns, first) = self.columns?;
        let full = self.full();
        let open = self.open.last().filter(|open| open.part.resumed)?;
        if full {
            self.map.truncated = true;
            return None;
        }
        self.carried += 1;
        let uid = self.next_uid;
        self.next_uid += 1;
        Some(Span {
            part: Part {
                column: first + columns.index_at(left) as isize,
                resumed: true,
            },
            kind: open.kind,
            id: open.id.clone(),
            start_page: 0,
            start_item: 0,
            marker_ends: Vec::new(),
            end_page: 0,
            end_item: 0,
            chars: None,
            uid,
            parent: None,
        })
    }

    /// Closes the open body paragraph's span and opens one for its part in `column`.
    fn reopen_paragraph(&mut self, column: isize, page: &PageList) {
        let Some(open) = self.open.last() else {
            return;
        };
        let (id, path) = (open.id.clone(), open.path.clone());
        self.end_segment(page);
        self.column = column;
        self.begin(kind::PARA, id, path, page);
    }

    /// Opens the span of a paragraph inside the open cell: `para_index` indexes
    /// `Cell::paragraphs`, so the path is the envelope's own `child(cell_path, para_index)`.
    ///
    /// Unlike [`Self::begin_paragraph`] it leaves `para_path` alone: that is the body
    /// paragraph's path, and [`Self::bookmark`] resolves against the innermost open paragraph
    /// span instead, so a bookmark in a cell keeps its cell-relative path.
    pub(crate) fn begin_cell_paragraph(
        &mut self,
        para_index: usize,
        para: &Paragraph,
        page: &PageList,
    ) {
        if !self.enabled {
            return;
        }
        self.begin_para(child(self.base_path(), para_index), para, page);
    }

    /// Opens the span of a paragraph of a drawing object's text: the `seq`-th paragraph of the
    /// object at `control_index` of the innermost open paragraph, counted across ALL of the
    /// object's lists, so the path is the envelope's own `[..., para, control, seq]`. A caller
    /// that lays the text out in pieces - per column, per list - passes each piece's offset.
    pub(crate) fn begin_drawing_paragraph(
        &mut self,
        control_index: usize,
        seq: usize,
        para: &Paragraph,
        page: &PageList,
    ) {
        if !self.enabled {
            return;
        }
        let path = child(&child(self.base_path(), control_index), seq);
        self.begin_para(path, para, page);
    }

    /// Records the text of a drawing object that layout skips entirely - a `gso ` whose
    /// geometry header is too short to place, or an object kind no arm draws - so every
    /// envelope id under it still has a row. Nothing is drawn, so every row is unmeasured and
    /// `keep_rows` keeps it exactly when the envelope has a segment for it. Headers, footers,
    /// notes, hidden comments and memo annotations follow the default envelope exclusion.
    pub(crate) fn unlaid(
        &mut self,
        control_index: usize,
        control: &GenericControl,
        page: &PageList,
    ) {
        if !self.enabled
            || hwp_model::memo::is_memo_anchor(control)
            || matches!(
                &control.ctrl_id,
                b"head" | b"foot" | b"fn  " | b"en  " | b"tcmt"
            )
        {
            return;
        }
        let paragraphs = control
            .paragraph_lists
            .iter()
            .flat_map(|list| &list.paragraphs);
        for (seq, para) in paragraphs.enumerate() {
            self.begin_drawing_paragraph(control_index, seq, para, page);
            self.unlaid_objects(para, page);
            self.end_segment(page);
        }
    }

    /// The objects of a paragraph [`Self::unlaid`] records: its bookmarks, its tables with
    /// their cells and cell paragraphs, and the text of drawing objects nested in it.
    fn unlaid_objects(&mut self, para: &Paragraph, page: &PageList) {
        for (control_index, control) in para.controls.iter().enumerate() {
            match control {
                Control::Generic(g) if g.ctrl_id == *b"bokm" => {
                    self.bookmark(control_index, g, para)
                }
                Control::Generic(g) => self.unlaid(control_index, g, page),
                Control::Table(table) => {
                    self.begin_table(control_index, table, page);
                    for (cell_index, cell) in table.cells.iter().enumerate() {
                        self.begin_cell(cell_index, cell, page);
                        for (para_index, cell_para) in cell.paragraphs.iter().enumerate() {
                            self.begin_cell_paragraph(para_index, cell_para, page);
                            self.unlaid_objects(cell_para, page);
                            self.end_segment(page);
                        }
                        self.end_segment(page);
                    }
                    self.end_segment(page);
                }
                _ => {}
            }
        }
    }

    fn begin_para(&mut self, path: SegmentPath, para: &Paragraph, page: &PageList) {
        let id = segment_id::paragraph_id(&path, para);
        if !self.full() && always_has_para_segment(para) {
            self.segmented.insert(id.clone());
        }
        self.begin(kind::PARA, id, path, page);
    }

    /// Opens a table's span. `control_index` indexes the paragraph's `controls`, which is what
    /// the envelope's path component for a control segment is.
    pub(crate) fn begin_table(&mut self, control_index: usize, table: &Table, page: &PageList) {
        if !self.enabled {
            return;
        }
        let path = child(self.base_path(), control_index);
        let id = segment_id::table_id(&path, table);
        self.begin(kind::TABLE, id, path, page);
    }

    /// Opens a cell's span. `cell_index` indexes `Table::cells`.
    pub(crate) fn begin_cell(&mut self, cell_index: usize, cell: &Cell, page: &PageList) {
        if !self.enabled {
            return;
        }
        let path = child(self.base_path(), cell_index);
        let id = segment_id::cell_id(&path, cell);
        self.begin(kind::CELL, id, path, page);
    }

    /// Records a bookmark: a segment that is invisible by design and so has no box.
    pub(crate) fn bookmark(
        &mut self,
        control_index: usize,
        control: &GenericControl,
        para: &Paragraph,
    ) {
        if !self.enabled {
            return;
        }
        if self.full() {
            self.map.truncated = true;
            return;
        }
        // The envelope opens a bookmark segment only from a `BOOKMARK` control character that
        // references this control (`crates/hwp-convert/src/markdown.rs`). An unanchored `bokm`
        // produces no envelope segment, so a row for it would carry an id that joins to
        // nothing.
        let Some(at) = bookmark_anchor_offset(para, control_index) else {
            return;
        };
        // `para` is the innermost open paragraph: a cell's paragraph when the bookmark is in a
        // cell, the body paragraph otherwise.
        let para_path = self
            .open
            .iter()
            .rev()
            .find(|open| open.kind == kind::PARA)
            .map_or(&self.para_path, |open| &open.path);
        let path = child(para_path, control_index);
        let uid = self.next_uid;
        self.next_uid += 1;
        debug_assert!(self.spans.last().is_none_or(|s| s.end_page <= self.page));
        self.spans.push(Span {
            part: Part::default(),
            kind: kind::BOOKMARK,
            id: segment_id::control_id(&path, control),
            start_page: self.page,
            start_item: 0,
            marker_ends: Vec::new(),
            end_page: self.page,
            end_item: 0,
            chars: Some(CharRange { start: at, end: at }),
            uid,
            parent: None,
        });
    }

    /// `count` items were *inserted* at index `at` on the page being filled, rather than
    /// appended: a paragraph background rectangle goes behind its own text.
    ///
    /// **The inserted item belongs to the span that is open**, which is why the boundary
    /// comparisons are not uniform. `draw_para_bg_slice` inserts at the index captured when the
    /// paragraph opened, and that one index is simultaneously the open paragraph's `start_item`
    /// and the *previous* paragraph's exclusive `end_item`. Shifting both on equality would
    /// push the fill out of the paragraph that owns it **and** pull it into the paragraph
    /// before, so a published box would run down into the next paragraph while the fill itself
    /// belonged to no row at all. So:
    ///
    /// - an open span's `start_item` shifts only when it is strictly after `at` (equality means
    ///   the insert is this span's own first item);
    /// - a closed span's `end_item` shifts only when it is strictly after `at` (equality means
    ///   the insert lands after that span ended);
    /// - a closed span's `start_item` shifts on equality, because an insert at its first index
    ///   pushes the whole span right.
    pub(crate) fn items_inserted(&mut self, at: usize, count: usize) {
        self.items_inserted_for(None, at, count);
    }

    /// [`Self::items_inserted`] for an insert that belongs to the open span `owner` rather than
    /// to the innermost one (#723: a paragraph's background fragment drawn while one of its
    /// tables is open). A span opened inside `owner` at exactly `at` starts after the insert,
    /// so it shifts on equality too. The attachment also excludes the insert from continuation
    /// spans, whose implicit start on this page is zero (#729).
    pub(crate) fn items_inserted_for(&mut self, owner: Option<usize>, at: usize, count: usize) {
        if !self.enabled || count == 0 {
            return;
        }
        let page = self.page;
        let inside = |uid: usize| owner.is_some_and(|owner| uid > owner);
        // Marker ends are source-start boundaries and shift like span starts.
        for open in &mut self.open {
            let nested = inside(open.uid);
            if open.start_page == page
                && (open.start_item > at || (nested && open.start_item == at))
            {
                open.start_item += count;
            }
            if let Some((_, index)) = open
                .marker_ends
                .last_mut()
                .filter(|(p, index)| *p == page && (*index > at || (nested && *index == at)))
            {
                *index += count;
            }
        }
        let tail = self.page_spans_from();
        let from = self.page_attached_from();
        for span in &mut self.spans[tail..] {
            if span.start_page == page && span.start_item >= at {
                span.start_item += count;
            }
            if let Some((_, index)) = span
                .marker_ends
                .last_mut()
                .filter(|(p, index)| *p == page && *index >= at)
            {
                *index += count;
            }
            if span.end_page == page && span.end_item > at {
                span.end_item += count;
            }
        }
        for items in &mut self.attached[from..] {
            if items.page == page && items.start >= at {
                items.start += count;
                items.end += count;
                if let Some(chars_from) = &mut items.chars_from {
                    *chars_from += count;
                }
            }
        }
        self.items_attached(owner, at, count);
    }

    /// A list marker was just drawn at the head of the innermost open span: its glyphs are
    /// synthesized, `start_wchar` 0, and name no character of the paragraph, so the span's
    /// source range starts after them. Its box still includes the marker.
    pub(crate) fn marker_drawn(&mut self, page: &PageList) {
        if let Some(open) = self.open.last_mut().filter(|_| self.enabled) {
            let end = page.items.len();
            if let Some((_, index)) = open.marker_ends.last_mut().filter(|(p, _)| *p == self.page) {
                *index = end;
            } else {
                open.marker_ends.push((self.page, end));
            }
        }
    }

    /// Closes the innermost open span.
    pub(crate) fn end_segment(&mut self, page: &PageList) {
        if !self.enabled {
            return;
        }
        let Some(open) = self.open.pop() else {
            return;
        };
        if open.dropped {
            return;
        }
        let claimed = open.claimed;
        let span = Span {
            part: open.part,
            kind: open.kind,
            id: open.id,
            start_page: open.start_page,
            start_item: open.start_item,
            marker_ends: open.marker_ends,
            end_page: self.page,
            end_item: page.items.len(),
            chars: None,
            uid: open.uid,
            parent: open.parent,
        };
        // A blank body paragraph without a segment of its own is in no row (`keep_rows`), and takes
        // no room here. What is placed after a paragraph closes belongs to one with an object.
        if span.parent.is_none() && span.is_blank() && !self.segmented.contains(&span.id) {
            return;
        }
        // Nor does a part for objects that drew nothing: the part of the text stands for it.
        if span.part.resumed && span.is_blank() && !claimed {
            return;
        }
        debug_assert!(self.spans.last().is_none_or(|s| s.end_page <= self.page));
        self.spans.push(span);
    }

    fn base_path(&self) -> &SegmentPath {
        self.open.last().map_or(&self.para_path, |open| &open.path)
    }

    /// Turns every span recorded so far into rows. Must run **before** page furniture is
    /// prepended to any page a span touches; see the type's own doc comment.
    pub(crate) fn resolve(&mut self, pages: &[PageList]) {
        if !self.enabled {
            return;
        }
        if !self.open.is_empty() {
            // Only reachable on an abort: the layout pass returned early on an exhausted
            // budget with spans still open. Their extent is unknown, so they are dropped and
            // the map says the row set is incomplete rather than silently missing rows.
            self.open.clear();
            self.map.truncated = true;
        }
        self.carried = 0;
        let spans = std::mem::take(&mut self.spans);
        // Attached ranges of spans that never closed (an abort) are dropped with them.
        let mut attached_by_uid: std::collections::HashMap<usize, Vec<AttachedItems>> =
            std::collections::HashMap::new();
        self.page_starts = (0, 0);
        for items in std::mem::take(&mut self.attached) {
            attached_by_uid.entry(items.owner).or_default().push(items);
        }
        // Every attached range is a hole in whatever span's index range it landed in: it
        // belongs to its owner only, which gets it back below.
        let mut holes: std::collections::HashMap<usize, Vec<(usize, usize)>> =
            std::collections::HashMap::new();
        for ranges in attached_by_uid.values() {
            for items in ranges {
                if items.start < items.end {
                    holes
                        .entry(items.page)
                        .or_default()
                        .push((items.start, items.end));
                }
            }
        }
        // Sorted and merged per page, so each membership query is one binary search.
        for ranges in holes.values_mut() {
            ranges.sort_unstable();
            let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
            for &(a, b) in ranges.iter() {
                match merged.last_mut() {
                    Some(last) if a <= last.1 => last.1 = last.1.max(b),
                    _ => merged.push((a, b)),
                }
            }
            *ranges = merged;
        }
        let in_hole = |page: usize, index: usize| {
            holes.get(&page).is_some_and(|h| {
                let next = h.partition_point(|&(a, _)| a <= index);
                next > 0 && index < h[next - 1].1
            })
        };
        // Direct children, so a paragraph's own character range excludes the glyphs of a table
        // laid out inside it: those belong to cell paragraphs and index a different string.
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); spans.len()];
        let by_uid: std::collections::HashMap<usize, usize> = spans
            .iter()
            .enumerate()
            .map(|(index, span)| (span.uid, index))
            .collect();
        for (index, span) in spans.iter().enumerate() {
            if let Some(parent) = span.parent.and_then(|uid| by_uid.get(&uid)) {
                children[*parent].push(index);
            }
        }
        // Attached ranges by owner, kept whole for the character ranges below (#738): a
        // paragraph's own attached glyphs exclude those its child spans attached.
        let attached_all = attached_by_uid.clone();
        let section = self.map.rows.len();
        // The span of each row of this section.
        let mut opened = Vec::new();
        for (index, span) in spans.iter().enumerate() {
            let mut emitted = false;
            let attached = attached_by_uid.remove(&span.uid).unwrap_or_default();
            let last_page = attached
                .iter()
                .map(|items| items.page)
                .fold(span.end_page, usize::max);
            for page_index in span.start_page..=last_page {
                let Some(page) = pages.get(page_index) else {
                    continue;
                };
                let lo = if page_index == span.start_page {
                    span.start_item
                } else {
                    0
                };
                // Page furniture is emitted after content, so a span never reaches past the
                // recorded content boundary even when it is still open at finalization.
                let content_end = self
                    .content_end
                    .get(&page_index)
                    .copied()
                    .unwrap_or(page.items.len());
                let hi = if page_index == span.end_page {
                    span.end_item
                } else {
                    content_end
                }
                .min(content_end)
                .min(page.items.len());
                let hi = if page_index > span.end_page { lo } else { hi };
                // Rule B20: the span's items placed elsewhere on this page (paint layers).
                let extra: Vec<_> = attached
                    .iter()
                    .filter(|items| items.page == page_index)
                    .filter_map(|items| {
                        let start = items.start.min(page.items.len());
                        let end = items.end.min(page.items.len());
                        (end > start).then_some((start, end, items.chars_from))
                    })
                    .collect();
                let hi = hi.max(lo);
                let mut indices: Vec<usize> =
                    (lo..hi).filter(|&i| !in_hole(page_index, i)).collect();
                indices.extend(extra.iter().flat_map(|&(a, b, _)| a..b));
                if indices.is_empty() {
                    continue;
                }
                let source_lo = span.source_start(page_index, lo);
                let mut own = own_indices(&spans, &children[index], page_index, source_lo, hi);
                own.retain(|&i| !in_hole(page_index, i));
                // Glyphs placed away from the span (a #738 crossing table's carried piece)
                // still carry this paragraph's characters, less those of its children.
                if span.kind == kind::PARA && !extra.is_empty() {
                    let child_ranges: Vec<(usize, usize)> = children[index]
                        .iter()
                        .filter_map(|&child| attached_all.get(&spans[child].uid))
                        .flatten()
                        .filter(|items| items.page == page_index)
                        .map(|items| (items.start, items.end))
                        .collect();
                    own.extend(
                        extra
                            .iter()
                            .filter_map(|&(a, b, chars_from)| {
                                chars_from.map(|start| start.clamp(a, b)..b)
                            })
                            .flatten()
                            .filter(|i| !child_ranges.iter().any(|&(a, b)| (a..b).contains(i))),
                    );
                    own.sort_unstable();
                    own.dedup();
                }
                opened.push(span.uid);
                self.row_parts.push(span.part);
                self.map.rows.push(SegmentRow {
                    page: page_index,
                    kind: span.kind,
                    id: span.id.clone(),
                    bbox: indices.iter().fold(None, |acc, &i| {
                        union_boxes(acc, union_bounds(std::slice::from_ref(&page.items[i])))
                    }),
                    // A part opened for the objects holds none of the paragraph's text: glyphs
                    // in it are a caption's or an equation's, counted in another string.
                    chars: (span.kind == kind::PARA && !span.part.resumed)
                        .then(|| char_range(page, &own))
                        .flatten(),
                    item_count: indices.len(),
                });
                emitted = true;
            }
            // On an abort the last page is not in the list, and no row names it.
            if !emitted && span.start_page < pages.len() {
                // No display item anywhere: a point segment (D-08a). No box is invented.
                opened.push(span.uid);
                self.row_parts.push(span.part);
                self.map.rows.push(SegmentRow {
                    page: span.start_page,
                    kind: span.kind,
                    id: span.id.clone(),
                    bbox: None,
                    chars: span.chars,
                    item_count: 0,
                });
            }
        }
        self.keep_rows(section, opened);
    }

    /// Keeps the rows of a resolved section, from `section` on, that the report lists, as far as
    /// the row cap goes. `opened` names the span of each.
    fn keep_rows(&mut self, section: usize, opened: Vec<usize>) {
        let rows = self.map.rows.split_off(section);
        let parts = self.row_parts.split_off(section);
        // "Segments that produce nothing at all" in the module doc: one rule covering both the
        // unanchored bookmark and the empty paragraph, applied here rather than case by case.
        //
        // Judged only on the evidence the kind can carry. `table` and `cell` are exempt because
        // their `chars` is `None` BY DESIGN - they span several source paragraphs, so no single
        // paragraph's offsets describe them - which means the absence of characters is not
        // evidence of an empty row for them, and the test would collapse to `bbox.is_some()`.
        // A borderless table whose cells are empty produces no display item, and dropping it
        // would delete an ordinary HWP construct from the published geometry. Both kinds also
        // always have an envelope segment, so their ids never join to nothing.
        //
        // A paragraph the envelope always has a segment for (any text, or an object) is exempt
        // the same way, once: dropping its only row when it drew nothing - its object drew
        // nothing, or every line of it was clipped at a cell's edge - would leave an envelope id
        // with no geometry. It keeps ONE unmeasured row, and only when it has no measured one,
        // so a cell fragment that drew none of it on a continuation page, or a partially
        // clipped paragraph, publishes no extra empty row.
        let measured = |row: &SegmentRow| {
            matches!(row.kind, kind::TABLE | kind::CELL)
                || row.bbox.is_some()
                || row.chars.is_some()
        };
        let segmented_measured: std::collections::HashSet<String> = rows
            .iter()
            .filter(|row| self.segmented.contains(&row.id) && measured(row))
            .map(|row| row.id.clone())
            .collect();
        let mut kept = std::collections::HashSet::new();
        let mut listed = Vec::new();
        // The place of an empty row, and its turn under the cap, go to the next row of its segment
        // on the page and column. One after such a row has no place to give.
        let mut places = std::collections::HashMap::new();
        for ((uid, row), part) in opened.into_iter().zip(rows).zip(parts) {
            let key = (row.page, part.column, row.id.clone());
            if measured(&row) {
                match places.insert(key, None).flatten() {
                    Some((at, first)) => listed[at] = Some((first, row, part)),
                    None => listed.push(Some((uid, row, part))),
                }
            } else if self.segmented.contains(&row.id)
                && !segmented_measured.contains(&row.id)
                && kept.insert(row.id.clone())
            {
                listed.push(Some((uid, row, part)));
            } else {
                places.entry(key).or_insert(Some((listed.len(), uid)));
                listed.push(None);
            }
        }
        let mut rows: Vec<_> = listed.into_iter().flatten().collect();
        // A parent closes after its children, so the first rows are found by the order in which
        // the spans opened.
        let room = MAX_SEGMENT_ROWS.saturating_sub(section);
        if rows.len() > room {
            self.map.truncated = true;
            let mut order: Vec<_> = rows.iter().map(|(uid, row, _)| (*uid, row.page)).collect();
            let cut = *order.select_nth_unstable(room).1;
            rows.retain(|(uid, row, _)| (*uid, row.page) < cut);
        }
        for (_, row, part) in rows {
            self.map.rows.push(row);
            self.row_parts.push(part);
        }
        self.segmented.clear();
    }

    /// The rows recorded so far, coalesced.
    ///
    /// Coalescing happens here rather than at recording time because one segment can be
    /// *drawn* more than once on one page: a cell whose content is split into two fragments
    /// that both fit on the same page emits two spans (observed on
    /// `fixtures/samples/report-tables.hwpx`). Those describe one place on one page, so their
    /// boxes, ranges and counts are merged.
    ///
    /// Only fragments that **touch** are merged. Two fragments of one cell in two different
    /// columns of a multi-column section are separated by the gutter, and unioning them would
    /// publish a box spanning both columns and the space between - a rectangle covering ground
    /// the cell does not occupy. Those stay separate rows, so a (page, id) pair is *usually*
    /// one row but is not guaranteed to be.
    ///
    /// The parts of a body paragraph in two columns stay separate even when they do touch, at a
    /// zero gap ([`Part`]).
    ///
    /// Rows on **different** pages always stay separate - that is D-09 - so a segment id
    /// appears more than once in the set either way. Do not key a map by id alone.
    pub(crate) fn finish(mut self) -> SegmentMap {
        let rows = std::mem::take(&mut self.map.rows);
        let parts = std::mem::take(&mut self.row_parts);
        debug_assert_eq!(rows.len(), parts.len());
        let mut at: std::collections::HashMap<(usize, isize, String), usize> =
            std::collections::HashMap::new();
        for (row, part) in rows.into_iter().zip(parts) {
            let mergeable = at
                .get(&(row.page, part.column, row.id.clone()))
                .copied()
                .filter(|&index| {
                    match (self.map.rows[index].bbox, row.bbox) {
                        (Some(a), Some(b)) => part.resumed || touches(a, b),
                        // A box-less row carries no geometry to contradict, so it merges.
                        _ => true,
                    }
                });
            match mergeable {
                Some(index) => {
                    let existing: &mut SegmentRow = &mut self.map.rows[index];
                    existing.bbox = match (existing.bbox, row.bbox) {
                        (Some(a), Some(b)) => Some(BoxPt {
                            x0: a.x0.min(b.x0),
                            y0: a.y0.min(b.y0),
                            x1: a.x1.max(b.x1),
                            y1: a.y1.max(b.y1),
                        }),
                        (a, b) => a.or(b),
                    };
                    existing.chars = match (existing.chars, row.chars) {
                        (Some(a), Some(b)) => Some(CharRange {
                            start: a.start.min(b.start),
                            end: a.end.max(b.end),
                        }),
                        (a, b) => a.or(b),
                    };
                    existing.item_count += row.item_count;
                }
                None => {
                    // A non-touching fragment replaces the merge target, so a run of adjacent
                    // fragments still collapses pairwise down the page.
                    at.insert((row.page, part.column, row.id.clone()), self.map.rows.len());
                    self.map.rows.push(row);
                }
            }
        }
        self.map
    }
}

/// The item indices in `lo..hi` on `page_index` that belong to the span itself rather than to
/// one of its direct children.
fn own_indices(
    spans: &[Span],
    children: &[usize],
    page_index: usize,
    lo: usize,
    hi: usize,
) -> Vec<usize> {
    let mut own: Vec<usize> = (lo..hi).collect();
    for &child_index in children {
        let child = &spans[child_index];
        if page_index < child.start_page || page_index > child.end_page {
            continue;
        }
        let child_lo = if page_index == child.start_page {
            child.start_item
        } else {
            0
        };
        let child_hi = if page_index == child.end_page {
            child.end_item
        } else {
            usize::MAX
        };
        own.retain(|index| *index < child_lo || *index >= child_hi);
    }
    own
}

/// How far apart two fragment boxes may sit and still be one place. `item_bounds` inflates a
/// stroked path by half its width, so consecutive fragments of one cell overlap slightly rather
/// than meeting exactly; a gutter between two columns is an order of magnitude wider.
const FRAGMENT_TOUCH_PT: f32 = 0.5;

/// Whether two fragment boxes overlap or meet on both axes.
fn touches(a: BoxPt, b: BoxPt) -> bool {
    a.x0 <= b.x1 + FRAGMENT_TOUCH_PT
        && b.x0 <= a.x1 + FRAGMENT_TOUCH_PT
        && a.y0 <= b.y1 + FRAGMENT_TOUCH_PT
        && b.y0 <= a.y1 + FRAGMENT_TOUCH_PT
}

/// The union of every item's box, or `None` when no item has one.
fn union_boxes(a: Option<BoxPt>, b: Option<BoxPt>) -> Option<BoxPt> {
    match (a, b) {
        (Some(a), Some(b)) => Some(BoxPt {
            x0: a.x0.min(b.x0),
            y0: a.y0.min(b.y0),
            x1: a.x1.max(b.x1),
            y1: a.y1.max(b.y1),
        }),
        (a, b) => a.or(b),
    }
}

fn union_bounds(items: &[Item]) -> Option<BoxPt> {
    items.iter().filter_map(item_bounds).fold(None, |acc, b| {
        Some(match acc {
            None => BoxPt {
                x0: b.0,
                y0: b.1,
                x1: b.2,
                y1: b.3,
            },
            Some(a) => BoxPt {
                x0: a.x0.min(b.0),
                y0: a.y0.min(b.1),
                x1: a.x1.max(b.2),
                y1: a.y1.max(b.3),
            },
        })
    })
}

/// The UTF-16 span of a row's own text and measured inline equation controls.
fn char_range(page: &PageList, own: &[usize]) -> Option<CharRange> {
    let mut range: Option<CharRange> = None;
    let mut skip_until = 0;
    for &index in own {
        if index < skip_until {
            continue;
        }
        let (start, end) = match page.items.get(index) {
            Some(Item::EquationSource {
                start,
                end,
                draw_items,
            }) => {
                skip_until = index.saturating_add(1).saturating_add(*draw_items);
                (*start, *end)
            }
            Some(Item::Glyphs { run, .. }) => {
                let start = run.start_wchar;
                let end = start.saturating_add(run.text.encode_utf16().count() as u32);
                (start, end)
            }
            _ => continue,
        };
        range = Some(match range {
            None => CharRange { start, end },
            Some(current) => CharRange {
                start: current.start.min(start),
                end: current.end.max(end),
            },
        });
    }
    range
}

/// The child path one index below `path` — the same construction the envelope uses.
fn child(path: &SegmentPath, index: usize) -> SegmentPath {
    let mut indices = path.indices.clone();
    indices.push(index);
    SegmentPath {
        section: path.section,
        indices,
    }
}

/// Whether the envelope always has a `para` segment for `para`, wherever this module records
/// it: any text (a range, or a point when it is only whitespace), or an object the envelope
/// addresses without text - a table, a picture, an equation (each always emits markup), a chart
/// or a drawing object, HWP5 `gso ` or an HWPX shape or container (a point, #285).
///
/// `hwp-convert`'s `segment::always_has_para_segment` is a deliberate second copy of this rule
/// (the two crates may not depend on each other); `crates/hwp-cli/tests/segment_id_parity.rs`
/// pins them together.
pub fn always_has_para_segment(para: &Paragraph) -> bool {
    para.chars.iter().any(|ch| matches!(ch, HwpChar::Text(_)))
        || para.controls.iter().any(is_object)
}

/// A control that has a segment of its own: a table, a picture, a drawing object, an equation
/// or a chart.
fn is_object(control: &Control) -> bool {
    match control {
        Control::Table(_) | Control::Picture(_) => true,
        Control::Generic(g) => {
            g.ctrl_id == *b"gso "
                || g.container_box.is_some()
                || !g.gso_shapes.is_empty()
                || g.equation.is_some()
                || g.chart.is_some()
        }
        _ => false,
    }
}

/// The WCHAR offset of the `BOOKMARK` control character that references `control_index`, or
/// `None` when the paragraph carries no such anchor.
fn bookmark_anchor_offset(para: &Paragraph, control_index: usize) -> Option<u32> {
    let mut offset = 0u32;
    for ch in &para.chars {
        if matches!(
            ch,
            HwpChar::ExtCtrl { code, ctrl_index: Some(index), .. }
                if *code == hwp_model::paragraph::ctrl_char::BOOKMARK
                    && *index as usize == control_index
        ) {
            return Some(offset);
        }
        offset = offset.saturating_add(ch.wchar_width());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::DisplayList;
    use crate::fonts::FontStore;
    use crate::issues::RenderIssueAccumulator;
    use hwp_model::{BorderFill, BorderLine, Control, Document, GenericControl};

    /// Every assertion in this module is derived from the display list the run produced, never
    /// from a coordinate, a glyph or a page count, because CI bundles no fonts.
    fn lay_out(doc: &Document) -> (DisplayList, SegmentMap) {
        let mut store = FontStore::new();
        let mut warnings = RenderIssueAccumulator::new();
        crate::layout::layout_document_with_segments(doc, &mut store, &mut warnings)
    }

    /// A document with a **page border**, which is the only way the prepend hazard surfaces:
    /// `prepend_page_borders` splices items onto the front of every page of the section after
    /// layout. Built in-test rather than loaded from `fixtures/samples/`, whose border and
    /// divider content no plan has established — a fixture-based version would go red on a
    /// missing premise and read as a code defect.
    fn bordered(markdown: &str) -> Document {
        let mut doc = hwp_convert::from_markdown(markdown);
        doc.header.border_fills.push(BorderFill {
            attr: 0,
            sides: [BorderLine {
                line_type: 1,
                width: 2,
                color: 0,
            }; 4],
            diagonal: BorderLine::default(),
            fill_type: 0,
            bg_color: None,
            hatch: None,
            gradient: None,
            tail: Vec::new(),
            image_fill_dropped: false,
        });
        let id = doc.header.border_fills.len() as u16;
        // PAGE_BORDER_FILL: attr(u32, bit0 = paper-relative), four u16 gaps, then the id.
        let mut raw = 1u32.to_le_bytes().to_vec();
        for _ in 0..4 {
            raw.extend_from_slice(&1_000u16.to_le_bytes());
        }
        raw.extend_from_slice(&id.to_le_bytes());
        for para in &mut doc.sections[0].paragraphs {
            for control in &mut para.controls {
                if let Control::SectionDef(sd) = control {
                    sd.page_border_fills_raw = vec![raw.clone()];
                }
            }
        }
        doc
    }

    /// The paragraph-background colour the fixture below uses, distinctive enough to pick its
    /// own rectangles back out of the display list.
    const FILL_COLOR: u32 = 0x00EE_EEEE;

    fn bookmark_control() -> GenericControl {
        GenericControl {
            ctrl_id: *b"bokm",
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
        }
    }

    fn contains(outer: BoxPt, inner: BoxPt) -> bool {
        outer.x0 <= inner.x0 + 0.01
            && outer.y0 <= inner.y0 + 0.01
            && outer.x1 + 0.01 >= inner.x1
            && outer.y1 + 0.01 >= inner.y1
    }

    /// Two boxes overlap by more than a shared border. Adjacent cells share an edge and
    /// `item_bounds` inflates a stroked path by half its width, so their boxes touch by a
    /// fraction of a point by construction; only a real overlap is a misattribution.
    fn overlaps(a: BoxPt, b: BoxPt) -> bool {
        const SHARED_EDGE_PT: f32 = 1.0;
        a.x0 < b.x1 - SHARED_EDGE_PT
            && b.x0 < a.x1 - SHARED_EDGE_PT
            && a.y0 < b.y1 - SHARED_EDGE_PT
            && b.y0 < a.y1 - SHARED_EDGE_PT
    }

    fn rows_of(map: &SegmentMap, kind: &str) -> Vec<SegmentRow> {
        map.rows
            .iter()
            .filter(|row| row.kind == kind)
            .cloned()
            .collect()
    }

    /// A document whose paragraphs carry a **filled** `ParaShape.border_fill_id`, so
    /// `draw_para_bg_slice` actually inserts a rectangle into the middle of `page.items`. No
    /// other test in the suite sets `border_fill_id`, which is why the insert-ownership defect
    /// this fixture exists for went unnoticed.
    fn with_paragraph_backgrounds(markdown: &str) -> Document {
        let mut doc = hwp_convert::from_markdown(markdown);
        doc.header.border_fills.push(BorderFill {
            attr: 0,
            sides: [BorderLine::default(); 4],
            diagonal: BorderLine::default(),
            fill_type: 1,
            bg_color: Some(FILL_COLOR),
            hatch: None,
            gradient: None,
            tail: Vec::new(),
            image_fill_dropped: false,
        });
        let id = doc.header.border_fills.len() as u16;
        for shape in &mut doc.header.para_shapes {
            shape.border_fill_id = id;
        }
        doc
    }

    /// A paragraph forced across a page break **mid-paragraph** by its own cached line
    /// geometry. `LineSeg::flags` bit 0 marks a page-first line, so the second line opens a new
    /// page; that comes from the model, not from shaping, so the split happens whatever fonts
    /// the host has. This is the only way to reach `layout.rs`'s mid-paragraph break band,
    /// where the third `draw_para_bg_slice` call site and one page-finalization site live.
    fn split_mid_paragraph(background: bool) -> Document {
        let mut doc = if background {
            with_paragraph_backgrounds("문단 하나.\n")
        } else {
            hwp_convert::from_markdown("문단 하나.\n")
        };
        let para = &mut doc.sections[0].paragraphs[0];
        para.chars
            .extend("가나다라마바사아자차카타파하".chars().map(HwpChar::Text));
        let text_len = para.wchar_len();
        let seg = |text_start: u32, flags: u32| hwp_model::paragraph::LineSeg {
            text_start,
            v_pos: 0,
            line_height: 1_600,
            text_height: 1_600,
            baseline_gap: 1_300,
            line_spacing: 0,
            col_start: 0,
            seg_width: 40_000,
            flags,
        };
        // Both lines are flagged page-first; the second one is therefore a hard page break
        // reached in the middle of the paragraph.
        para.line_segs = vec![seg(0, 0x1), seg(text_len / 2, 0x1)];
        doc
    }

    /// The insert-ownership test. `draw_para_bg_slice` inserts a paragraph's background at the
    /// index captured when the paragraph opened, and that one index is both the open
    /// paragraph's first item and the previous paragraph's exclusive end. Treating the insert
    /// as belonging to both pushed each fill out of its own paragraph and into the one above,
    /// so a published box ran down into the next paragraph and the fill belonged to no row.
    #[test]
    fn a_paragraph_background_belongs_to_the_paragraph_it_fills() {
        let (list, map) = lay_out(&with_paragraph_backgrounds(
            "첫 문단입니다.\n\n둘째 문단입니다.\n\n셋째 문단입니다.\n",
        ));
        // The fixture really does insert: a filled background is one extra item per paragraph.
        let plain = lay_out(&hwp_convert::from_markdown(
            "첫 문단입니다.\n\n둘째 문단입니다.\n\n셋째 문단입니다.\n",
        ));
        assert!(
            list.pages[0].items.len() > plain.0.pages[0].items.len(),
            "the fixture must add background items, or this test proves nothing"
        );

        let paras: Vec<SegmentRow> = map
            .page(0)
            .filter(|row| row.kind == kind::PARA)
            .cloned()
            .collect();
        assert!(paras.len() > 1, "more than one paragraph on the page");
        // Consecutive paragraphs occupy disjoint bands. With the insert credited to both
        // neighbours, each box grew down by the height of the next paragraph's fill.
        for (i, a) in paras.iter().enumerate() {
            for b in &paras[i + 1..] {
                let (Some(x), Some(y)) = (a.bbox, b.bbox) else {
                    continue;
                };
                assert!(
                    !overlaps(x, y),
                    "paragraph boxes must not overlap: {x:?} {y:?}"
                );
            }
        }
        // And the fill is inside some row rather than orphaned: every paragraph row covers
        // strictly more items than the same paragraph covers without a background.
        let plain_covered: usize = plain
            .1
            .page(0)
            .filter(|row| row.kind == kind::PARA)
            .map(|row| row.item_count)
            .sum();
        let covered: usize = paras.iter().map(|row| row.item_count).sum();
        assert_eq!(
            covered - plain_covered,
            paras.len(),
            "each paragraph must own exactly its own background item"
        );

        // The sharp assertion: the n-th paragraph's box contains the n-th fill and nothing of
        // the next paragraph's. `bg_fill_item` emits the paragraph background as an
        // `Item::Rect` in the fixture's fill colour, one per paragraph, in document order.
        let mut fills: Vec<BoxPt> = list.pages[0]
            .items
            .iter()
            .filter(|item| matches!(item, Item::Rect { fill, .. } if *fill == FILL_COLOR))
            .filter_map(item_bounds)
            .map(|b| BoxPt {
                x0: b.0,
                y0: b.1,
                x1: b.2,
                y1: b.3,
            })
            .collect();
        fills.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        assert_eq!(fills.len(), paras.len(), "one background per paragraph");
        let mut boxes: Vec<BoxPt> = paras.iter().filter_map(|row| row.bbox).collect();
        boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
        assert_eq!(boxes.len(), fills.len());
        for (i, (bbox, fill)) in boxes.iter().zip(&fills).enumerate() {
            assert!(
                contains(*bbox, *fill),
                "paragraph {i}'s box must contain its own fill: {bbox:?} vs {fill:?}"
            );
            if let Some(next) = fills.get(i + 1) {
                assert!(
                    bbox.y1 <= next.y0 + 0.01,
                    "paragraph {i}'s box must not reach the next paragraph's fill: \
                     {bbox:?} vs {next:?}"
                );
            }
        }
    }

    /// The prepend test. A recorded index that was not corrected for the page border spliced
    /// onto the front of `page.items` produces boxes that all look plausible and are all wrong;
    /// the only way it shows is a paragraph box that has swallowed the border.
    #[test]
    fn paragraph_boxes_exclude_the_page_border_prepended_after_layout() {
        let (list, map) = lay_out(&bordered("첫 문단입니다.\n\n둘째 문단입니다.\n"));
        let page = &list.pages[0];
        // The border was prepended, so item 0 is one of its edges; its union is the border box.
        let border = union_bounds(&page.items[..1]).expect("a prepended page-border item");
        let paras: Vec<SegmentRow> = map
            .page(0)
            .filter(|r| r.kind == kind::PARA)
            .cloned()
            .collect();
        assert!(!paras.is_empty(), "a body paragraph must produce a row");
        for row in &paras {
            let Some(bbox) = row.bbox else { continue };
            assert!(
                contains(border, bbox) && !contains(bbox, border),
                "a paragraph box must sit strictly inside the page border, \
                 not have swallowed it: {bbox:?} vs border {border:?}"
            );
        }
        // Every glyph on the page belongs to some paragraph row.
        let glyphs = page
            .items
            .iter()
            .filter(|item| matches!(item, Item::Glyphs { .. }))
            .filter_map(item_bounds)
            .fold(None, |acc: Option<BoxPt>, b| {
                Some(match acc {
                    None => BoxPt {
                        x0: b.0,
                        y0: b.1,
                        x1: b.2,
                        y1: b.3,
                    },
                    Some(a) => BoxPt {
                        x0: a.x0.min(b.0),
                        y0: a.y0.min(b.1),
                        x1: a.x1.max(b.2),
                        y1: a.y1.max(b.3),
                    },
                })
            });
        if let Some(glyphs) = glyphs {
            let union = paras
                .iter()
                .filter_map(|row| row.bbox)
                .reduce(|a, b| BoxPt {
                    x0: a.x0.min(b.x0),
                    y0: a.y0.min(b.y0),
                    x1: a.x1.max(b.x1),
                    y1: a.y1.max(b.y1),
                })
                .expect("a paragraph row with a box");
            assert!(contains(union, glyphs), "{union:?} must cover {glyphs:?}");
        }
    }

    /// Page furniture carries no segment, so it produces no row. Asserted as a cardinality:
    /// the paragraph rows of a page cover strictly fewer items than the page holds, and the
    /// difference is the border. Paragraph spans are disjoint and every other row nests inside
    /// one, so summing the paragraph rows double-counts nothing.
    #[test]
    fn page_furniture_produces_no_row() {
        let (list, map) = lay_out(&bordered("본문 한 줄.\n"));
        let covered: usize = map
            .page(0)
            .filter(|row| row.kind == kind::PARA)
            .map(|row| row.item_count)
            .sum();
        assert!(
            covered < list.pages[0].items.len(),
            "the page border must lie outside every row: {covered} covered of {}",
            list.pages[0].items.len()
        );
    }

    /// A table gets its own row alongside its cells, so an editor can hit-test either.
    #[test]
    fn a_table_row_contains_every_cell_row_on_the_same_page() {
        let (_, map) = lay_out(&hwp_convert::from_markdown(
            "| 머리 | 글 |\n|---|---|\n| 가 | 나 |\n| 다 | 라 |\n",
        ));
        let tables = rows_of(&map, kind::TABLE);
        let cells = rows_of(&map, kind::CELL);
        assert!(!tables.is_empty(), "a table must produce a table row");
        assert!(!cells.is_empty(), "a table must produce cell rows");
        for table in &tables {
            let Some(outer) = table.bbox else { continue };
            for cell in cells.iter().filter(|c| c.page == table.page) {
                let Some(inner) = cell.bbox else { continue };
                assert!(contains(outer, inner), "{outer:?} must contain {inner:?}");
            }
        }
    }

    /// Two cells of one page describe two places on it.
    #[test]
    fn cell_rows_on_one_page_do_not_overlap() {
        let (_, map) = lay_out(&hwp_convert::from_markdown(
            "| 머리 | 글 |\n|---|---|\n| 가 | 나 |\n| 다 | 라 |\n",
        ));
        let cells = rows_of(&map, kind::CELL);
        for (i, a) in cells.iter().enumerate() {
            for b in &cells[i + 1..] {
                if a.page != b.page || a.id == b.id {
                    continue;
                }
                let (Some(x), Some(y)) = (a.bbox, b.bbox) else {
                    continue;
                };
                assert!(!overlaps(x, y), "cells must not overlap: {x:?} {y:?}");
            }
        }
    }

    /// A table taller than any page splits, and each fragment's rows describe their own page.
    /// The split is forced by declared row heights, which come from the model and not from
    /// shaping, so it happens whatever fonts the host has.
    #[test]
    fn a_split_table_reports_rows_on_every_page_it_touches() {
        let mut md = String::from("| 가 | 나 |\n|---|---|\n");
        for i in 0..200 {
            md.push_str(&format!("| {i} | 값 |\n"));
        }
        let (list, map) = lay_out(&hwp_convert::from_markdown(&md));
        let cells = rows_of(&map, kind::CELL);
        let mut pages: Vec<usize> = cells.iter().map(|row| row.page).collect();
        pages.sort_unstable();
        pages.dedup();
        assert!(
            pages.len() > 1,
            "a table 200 rows tall must reach more than one page"
        );
        for row in &cells {
            let Some(bbox) = row.bbox else { continue };
            let page = &list.pages[row.page];
            assert!(
                !crate::outside_page_bounds(
                    (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
                    page.width_pt,
                    page.height_pt
                ),
                "a cell row's box must lie on its own page: {bbox:?}"
            );
        }
    }

    /// Every row's box lies on its own page, checked with `diagnose_pages`'s own predicate.
    #[test]
    fn every_box_lies_inside_its_page() {
        let (list, map) = lay_out(&bordered(
            "첫 문단.\n\n| 가 | 나 |\n|---|---|\n| 다 | 라 |\n\n마지막 문단.\n",
        ));
        assert!(!map.rows.is_empty());
        for row in &map.rows {
            let Some(bbox) = row.bbox else { continue };
            let page = &list.pages[row.page];
            assert!(
                !crate::outside_page_bounds(
                    (bbox.x0, bbox.y0, bbox.x1, bbox.y1),
                    page.width_pt,
                    page.height_pt
                ),
                "{:?} escaped page {} ({} x {})",
                bbox,
                row.page,
                page.width_pt,
                page.height_pt
            );
        }
    }

    /// One segment's rows partition its characters: no two overlap, and together they are one
    /// contiguous run. Holds however the page break falls, so no font decides it.
    #[test]
    fn a_segments_character_ranges_are_disjoint_and_contiguous() {
        let (_, map) = lay_out(&bordered(
            "첫 문단입니다.\n\n둘째 문단입니다.\n\n셋째 문단입니다.\n",
        ));
        let mut by_id: std::collections::HashMap<&str, Vec<CharRange>> =
            std::collections::HashMap::new();
        for row in map.rows.iter().filter(|row| row.kind == kind::PARA) {
            if let Some(chars) = row.chars {
                by_id.entry(&row.id).or_default().push(chars);
            }
        }
        assert!(!by_id.is_empty(), "paragraph rows must carry a range");
        for (id, mut ranges) in by_id {
            ranges.sort_by_key(|range| (range.start, range.end));
            for pair in ranges.windows(2) {
                assert!(
                    pair[0].end <= pair[1].start,
                    "ranges of {id} overlap: {pair:?}"
                );
                assert_eq!(pair[0].end, pair[1].start, "ranges of {id} have a hole");
            }
        }
    }

    /// A bookmark is invisible by design, so it has no box — and no zero-extent rectangle is
    /// invented for it either (D-08a).
    #[test]
    fn an_invisible_segment_has_a_range_and_no_box() {
        let mut doc = hwp_convert::from_markdown("책갈피 문단.\n");
        let para = &mut doc.sections[0].paragraphs[0];
        let control_index = para.controls.len();
        para.controls.push(Control::Generic(bookmark_control()));
        para.chars.insert(
            1,
            hwp_model::HwpChar::ExtCtrl {
                code: hwp_model::paragraph::ctrl_char::BOOKMARK,
                ctrl_id: *b"bokm",
                payload: Vec::new(),
                ctrl_index: Some(control_index as u32),
            },
        );
        // The marker's WCHAR offset is whatever precedes it — an extended-control character
        // is 8 WCHARs wide, and `from_markdown` already emits `secd` before the text.
        let at: u32 = doc.sections[0].paragraphs[0].chars[..1]
            .iter()
            .map(hwp_model::HwpChar::wchar_width)
            .sum();
        let (_, map) = lay_out(&doc);
        let bookmarks = rows_of(&map, kind::BOOKMARK);
        assert_eq!(bookmarks.len(), 1, "one bookmark, one row");
        assert!(bookmarks[0].bbox.is_none(), "no box is invented");
        assert_eq!(bookmarks[0].item_count, 0);
        assert_eq!(
            bookmarks[0].chars,
            Some(CharRange { start: at, end: at }),
            "the range is the marker's own position"
        );
    }

    /// Fragments of one segment that land on one page and touch are one row, even where the
    /// layout pass drew them separately. Rows of one id on *different* pages stay separate, so
    /// an id still repeats in the set. (Non-touching fragments on one page also stay separate;
    /// this single-column fixture has none, which is why the uniqueness assertion holds here
    /// and is not a general guarantee - see `non_touching_fragments_are_not_merged_into_one_box`.)
    #[test]
    fn one_row_per_segment_and_page() {
        let mut md = String::from("| 가 | 나 |\n|---|---|\n");
        for i in 0..200 {
            md.push_str(&format!("| {i} | 값 |\n"));
        }
        let (_, map) = lay_out(&hwp_convert::from_markdown(&md));
        let mut keys: Vec<(usize, &str)> = map
            .rows
            .iter()
            .map(|row| (row.page, row.id.as_str()))
            .collect();
        let total = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(total, keys.len(), "a (page, id) pair must appear once");
        let mut ids: Vec<&str> = map.rows.iter().map(|row| row.id.as_str()).collect();
        ids.sort_unstable();
        let distinct = {
            let mut d = ids.clone();
            d.dedup();
            d.len()
        };
        assert!(
            distinct < ids.len(),
            "a split table must report one id on more than one page"
        );
    }

    /// A paragraph split across pages owns its background slice on **every** page, including
    /// the one drawn in the mid-paragraph break band (the third `draw_para_bg_slice` call site,
    /// which used to drop its insert count). With the insert credited to the open span, that
    /// site's report is a no-op on every input reachable today - no closed span sits after the
    /// insertion point during the line loop - so this test pins the property rather than the
    /// line; `#[must_use]` on `draw_para_bg_slice` is what stops a fourth site dropping it.
    #[test]
    fn the_mid_paragraph_background_slice_is_attributed_too() {
        let (list, map) = lay_out(&split_mid_paragraph(true));
        let plain = lay_out(&split_mid_paragraph(false));
        assert!(
            list.pages[0].items.len() > plain.0.pages[0].items.len(),
            "the fixture must add a background slice on the first page"
        );
        let rows: Vec<SegmentRow> = map
            .rows
            .iter()
            .filter(|row| row.kind == kind::PARA)
            .cloned()
            .collect();
        assert!(
            rows.len() > 1,
            "the paragraph must reach more than one page, or this test proves nothing"
        );
        let covered: usize = rows.iter().map(|row| row.item_count).sum();
        let plain_covered: usize = plain
            .1
            .rows
            .iter()
            .filter(|row| row.kind == kind::PARA)
            .map(|row| row.item_count)
            .sum();
        assert_eq!(
            covered - plain_covered,
            list.pages.iter().map(|p| p.items.len()).sum::<usize>()
                - plain.0.pages.iter().map(|p| p.items.len()).sum::<usize>(),
            "every background slice must belong to the paragraph it fills"
        );
    }

    /// A paragraph split across pages reports one range per page, and the ranges partition its
    /// characters. Before the split fixture existed this test's `windows(2)` loop was empty and
    /// both of its assertions were dead.
    #[test]
    fn a_split_paragraphs_ranges_are_disjoint_and_contiguous() {
        let (_, map) = lay_out(&split_mid_paragraph(false));
        let ranges: Vec<CharRange> = map
            .rows
            .iter()
            .filter(|row| row.kind == kind::PARA)
            .filter_map(|row| row.chars)
            .collect();
        assert!(
            ranges.len() > 1,
            "the split paragraph must report a range per page"
        );
        let mut ranges = ranges;
        ranges.sort_by_key(|range| (range.start, range.end));
        for pair in ranges.windows(2) {
            assert!(pair[0].end <= pair[1].start, "ranges overlap: {pair:?}");
            assert_eq!(pair[0].end, pair[1].start, "ranges have a hole: {pair:?}");
        }
    }

    /// A paragraph split across pages by the **fallback** band - the one a document this tool
    /// generates takes, because it carries no cached `LineSeg`s (#282). The line count comes
    /// from markdown hard breaks (`LINE_BREAK` control characters), which advance the baseline
    /// without asking a font anything, so the split happens whatever fonts the host has.
    fn fallback_split_paragraph() -> Document {
        let md: String = (0..400).map(|i| format!("{i}번째 줄  \n")).collect();
        let doc = hwp_convert::from_markdown(&md);
        assert!(
            doc.sections[0].paragraphs[0].line_segs.is_empty(),
            "the fixture must reach the fallback band"
        );
        doc
    }

    /// The fallback band's split records geometry the same way the cached band's does: one row
    /// per (segment, page), which is the shape `schemas/render-layout-v1.schema.json`
    /// publishes. Before #282 the band never broke a page, so the paragraph produced a single
    /// row whose box ran tens of pages below the page it sat on.
    #[test]
    fn a_fallback_split_paragraph_records_one_row_per_page() {
        let (list, map) = lay_out(&fallback_split_paragraph());
        assert!(
            list.pages.len() > 1,
            "the fixture must paginate, or this test proves nothing — got {} page(s)",
            list.pages.len()
        );
        let rows = rows_of(&map, kind::PARA);
        assert_eq!(
            rows.len(),
            list.pages.len(),
            "one row per page the paragraph touches"
        );
        let ids: std::collections::BTreeSet<&str> =
            rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids.len(), 1, "every row names the same paragraph: {ids:?}");
        let pages: Vec<usize> = rows.iter().map(|row| row.page).collect();
        assert_eq!(
            pages,
            (0..list.pages.len()).collect::<Vec<_>>(),
            "the rows name consecutive pages"
        );
        // Each row's box stays inside the page it names. The published geometry is what an
        // editor hit-tests against, and the defect published boxes 37 pages tall.
        for row in &rows {
            let Some(bbox) = row.bbox else { continue };
            assert!(
                bbox.y1 <= list.pages[row.page].height_pt,
                "row on page {} runs past the page: {bbox:?}",
                row.page
            );
        }
        // The rows partition the paragraph's characters, exactly as the cached path's do.
        let mut ranges: Vec<CharRange> = rows.iter().filter_map(|row| row.chars).collect();
        assert_eq!(ranges.len(), rows.len(), "every row carries a range");
        ranges.sort_by_key(|range| (range.start, range.end));
        for pair in ranges.windows(2) {
            assert!(pair[0].end <= pair[1].start, "ranges overlap: {pair:?}");
        }
    }

    // --- recorder-level tests -------------------------------------------------------------
    //
    // The next few drive `SegmentRecorder` directly. The properties they pin depend on the
    // order of the recorder's own calls, not on what a document happens to lay out, and a
    // document that reaches them (a footnote block emitted mid-paragraph, a hundred thousand
    // segments) is either font-dependent or too large to keep in the suite.

    fn page_with(items: usize) -> PageList {
        PageList {
            width_pt: 595.0,
            height_pt: 842.0,
            items: (0..items)
                .map(|i| Item::Rect {
                    x: i as f32,
                    y: i as f32,
                    w: 1.0,
                    h: 1.0,
                    fill: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn an_explicit_fill_owner_survives_lookup_over_a_continued_table() {
        let mut rec = SegmentRecorder::new();
        let page = page_with(0);
        rec.begin(kind::PARA, String::new(), SegmentPath::default(), &page);
        let paragraph = rec.current_owner();
        rec.begin(kind::TABLE, String::new(), SegmentPath::default(), &page);
        let table = rec.current_owner();
        rec.page_pushed();
        rec.end_segment(&page_with(1));

        // The table's continuation implicitly starts at zero. A behind-layer flush must
        // keep the inserted fill with the paragraph when it looks up the fill's owner.
        rec.items_inserted_for(paragraph, 0, 1);
        assert_eq!(rec.owners_at(&[0, 1], 2), [paragraph, table]);
    }

    /// #716: with a behind object on every page, each flush (`owners_at` then
    /// `page_head_reordered`) visits only the spans and attached ranges that reach the page being
    /// filled, so recorder work stays linear in the section rather than rescanning every closed
    /// span of the earlier pages.
    #[test]
    fn a_behind_flush_visits_only_the_current_page() {
        const PAGES: usize = 200;
        let mut rec = SegmentRecorder::new();
        let mut most = 0;
        for _ in 0..PAGES {
            let mut page = page_with(0);
            for _ in 0..3 {
                rec.begin(kind::PARA, String::new(), SegmentPath::default(), &page);
                page.items.extend(page_with(2).items);
                rec.items_attached(rec.current_owner(), page.items.len(), 1);
                page.items.extend(page_with(1).items);
                rec.end_segment(&page);
            }
            rec.visited.set(0);
            let owners = rec.owners_at(&[0, 3], page.items.len());
            assert!(
                owners.iter().all(Option::is_some),
                "setup: the page's spans own its items"
            );
            rec.page_head_reordered(&[2], 1);
            most = most.max(rec.visited.get());
            rec.page_pushed();
        }
        assert!(
            most <= 2 * (3 + 3),
            "a flush visited {most} spans and ranges, more than the current page's own"
        );
    }

    /// The floating pictures of a header or footer go above the page's behind layer after its
    /// content ended (#880), so the recorded boundaries after that layer move with the items, and
    /// the pictures join no row: not the one of a paragraph that continues from the page before.
    #[test]
    fn furniture_above_the_behind_layer_belongs_to_no_row() {
        let para = Paragraph::default();
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &para, &page_with(0));
        rec.content_end(&page_with(3)); // three items of content ...
        rec.furniture_inserted(0, 2); // ... then two at the head and one at the end
        rec.page_pushed();
        // The next page opens with one behind item, attached to the paragraph, and two of text.
        rec.end_segment(&page_with(2));
        rec.page_head_reordered(&[], 1);
        rec.items_attached(Some(0), 0, 1);
        rec.furniture_inserted(1, 2);
        rec.resolve(&[page_with(6), page_with(5)]);
        let map = rec.finish();
        assert_eq!(map.rows.len(), 2, "one row per page touched");
        assert_eq!(
            (map.rows[0].item_count, map.rows[1].item_count),
            (3, 3),
            "each row counts the paragraph's own items"
        );
    }

    /// Page furniture is emitted while a paragraph span is still open at a mid-paragraph page
    /// break: the note block, the note separator and the page number all land after the
    /// paragraph's content but before the page is pushed. Without the recorded content
    /// boundary the span ran to `page.items.len()` and swallowed them, inflating its box to the
    /// page bottom and polluting its character range with `start_wchar` values belonging to a
    /// different source paragraph.
    #[test]
    fn furniture_emitted_at_a_page_break_stays_out_of_an_open_span() {
        let para = Paragraph::default();
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &para, &page_with(0));
        rec.content_end(&page_with(3)); // three items of content ...
        rec.page_pushed(); // ... then two of furniture, then the push
        rec.end_segment(&page_with(2));
        rec.resolve(&[page_with(5), page_with(2)]);
        let map = rec.finish();
        assert_eq!(map.rows.len(), 2, "one row per page touched");
        assert_eq!(
            map.rows[0].item_count, 3,
            "the first page's row stops where content stopped"
        );
        assert_eq!(map.rows[1].item_count, 2);
    }

    /// A glyph run with no font behind it: `char_range` reads only `text` and `start_wchar`.
    fn glyphs(start_wchar: u32, text: &str) -> Item {
        Item::Glyphs {
            x: 10.0,
            y: 20.0,
            run: crate::shape::ShapedRun {
                font: std::sync::Arc::new(crate::fonts::LoadedFont {
                    data: std::sync::Arc::new(Vec::new()),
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
                width_pt: 10.0,
                text: text.into(),
                start_wchar,
                fw_space: false,
            },
        }
    }

    #[test]
    fn a_picture_caption_attachment_does_not_expand_paragraph_chars() {
        let para = Paragraph {
            chars: vec![HwpChar::Text('x')],
            ..Paragraph::default()
        };
        let mut rec = SegmentRecorder::new();
        let mut page = page_with(0);
        rec.begin_paragraph(0, 0, &para, &page);
        let owner = rec.current_owner();
        page.items.push(glyphs(0, "x"));
        rec.end_segment(&page);
        rec.content_end(&page);
        rec.items_attached(owner, page.items.len(), 1);
        page.items.push(glyphs(0, "picture caption"));

        rec.resolve(&[page]);
        let map = rec.finish();
        assert_eq!(map.rows[0].chars, Some(CharRange { start: 0, end: 1 }));
        assert_eq!(map.rows[0].item_count, 2);
    }

    #[test]
    fn carried_point_and_unmeasured_paragraph_keep_the_destination_page() {
        let bookmark = bookmark_control();
        let para = Paragraph {
            chars: vec![
                HwpChar::Text(' '),
                HwpChar::ExtCtrl {
                    code: hwp_model::ctrl_char::BOOKMARK,
                    ctrl_id: *b"bokm",
                    payload: vec![0; 12],
                    ctrl_index: Some(0),
                },
            ],
            controls: vec![Control::Generic(bookmark.clone())],
            ..Paragraph::default()
        };
        let mut rec = SegmentRecorder::new();
        let page = page_with(0);
        let mut fork = rec.fork();
        fork.begin_paragraph(0, 0, &para, &page);
        fork.bookmark(0, &bookmark, &para);
        fork.end_segment(&page);
        let carried = rec.absorb(fork, None, (0, 0));

        rec.page_pushed();
        rec.attach_carried(carried, 0, 0);
        rec.resolve(&[page, page_with(0)]);
        let map = rec.finish();
        let points = rows_of(&map, kind::BOOKMARK);
        let paras = rows_of(&map, kind::PARA);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].page, 1);
        assert_eq!(points[0].chars, Some(CharRange { start: 1, end: 1 }));
        assert_eq!(paras.len(), 1);
        assert_eq!(paras[0].page, 1);
        assert_eq!(paras[0].bbox, None);
    }

    #[test]
    fn a_carried_paragraph_range_starts_after_its_list_marker() {
        let mut rec = SegmentRecorder::new();
        let mut piece = page_with(0);
        let mut fork = rec.fork();
        let para = Paragraph::default();
        fork.begin_paragraph(0, 0, &para, &piece);
        piece.items.push(glyphs(0, "1."));
        fork.marker_drawn(&piece);
        piece.items.push(glyphs(18, "abc"));
        fork.end_segment(&piece);
        let carried = rec.absorb(fork, None, (0, piece.items.len()));

        rec.page_pushed();
        rec.attach_carried(carried, 0, piece.items.len());
        rec.resolve(&[page_with(0), piece]);
        let map = rec.finish();
        assert_eq!(map.rows.len(), 1);
        assert_eq!(map.rows[0].page, 1);
        assert_eq!(map.rows[0].item_count, 2);
        assert_eq!(map.rows[0].chars, Some(CharRange { start: 18, end: 21 }));
    }

    #[test]
    fn split_carried_list_markers_do_not_overlap_source_ranges() {
        let mut rec = SegmentRecorder::new();
        let mut first = page_with(0);
        let mut rest = page_with(0);
        let mut fork = rec.fork();
        fork.begin_paragraph(0, 0, &Paragraph::default(), &first);
        first.items.push(glyphs(0, "1."));
        fork.marker_drawn(&first);
        first.items.push(glyphs(0, "abc"));

        fork.page_pushed();
        rest.items.push(glyphs(0, "1"));
        rest.items.push(glyphs(0, "."));
        fork.marker_drawn(&rest);
        rest.items.push(glyphs(3, "def"));
        fork.end_segment(&rest);
        let carried = rec.absorb(fork, Some((0, first.items.len())), (1, rest.items.len()));

        rec.page_pushed();
        rec.attach_carried(carried, 0, rest.items.len());
        rec.resolve(&[first, rest]);
        let map = rec.finish();
        let rows = rows_of(&map, kind::PARA);
        assert_eq!(
            rows.iter()
                .map(|row| (row.page, row.chars))
                .collect::<Vec<_>>(),
            vec![
                (0, Some(CharRange { start: 0, end: 3 })),
                (1, Some(CharRange { start: 3, end: 6 })),
            ]
        );
        assert_eq!((rows[0].item_count, rows[1].item_count), (2, 3));
    }

    /// A list marker is the paragraph's - inside its box and its item count - but it is
    /// synthesized text at `start_wchar` 0, no character of the paragraph. A split cell
    /// paragraph redraws it at the head of every fragment, so counting it put each fragment's
    /// range back at 0 and the rows of one paragraph overlapped (D-09), on the committed
    /// sample's `.0.47.0.30.1`: `(0,18) (0,36) (0,61)` instead of `(0,18) (18,36) (36,61)`.
    #[test]
    fn a_list_marker_is_in_the_box_but_not_in_the_source_range() {
        let para = Paragraph::default();
        let mut rec = SegmentRecorder::new();
        let mut page = page_with(0);
        rec.begin_paragraph(0, 0, &para, &page);
        page.items.push(glyphs(0, "•"));
        rec.marker_drawn(&page);
        page.items.push(glyphs(18, "가나다"));
        rec.end_segment(&page);
        rec.resolve(&[page]);
        let map = rec.finish();
        assert_eq!(map.rows.len(), 1);
        assert_eq!(map.rows[0].chars, Some(CharRange { start: 18, end: 21 }));
        assert_eq!(
            map.rows[0].item_count, 2,
            "the marker still belongs to the row"
        );
    }

    /// The third comparison in `items_inserted` is the one that must **stay** `>=`, and the
    /// available mistake is changing all three because two needed it.
    ///
    /// A closed span whose `start_item` equals the insertion point genuinely begins after the
    /// inserted item, so it shifts. That case is real: a paragraph whose only content is a
    /// table opens the table's span at the paragraph's own first index, and the background fill
    /// is inserted at exactly that index once the table has been laid out and its span closed.
    /// With `>` there, the table would own the paragraph's background.
    #[test]
    fn an_insert_at_a_closed_spans_first_index_pushes_that_span_right() {
        let para = Paragraph::default();
        let table = hwp_model::control::Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: None,
            attr: 0,
            rows: 1,
            cols: 1,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: vec![1],
            border_fill: Default::default(),
            table_tail: Vec::new(),
            cells: Vec::new(),
            caption: None,
            extras: Vec::new(),
        };
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &para, &page_with(0));
        rec.begin_table(0, &table, &page_with(0)); // the table starts at the paragraph's index 0
        rec.end_segment(&page_with(2)); // and covers two items
        rec.items_inserted(0, 1); // then the paragraph's background goes in at index 0
        rec.end_segment(&page_with(3));
        rec.resolve(&[page_with(3)]);
        let map = rec.finish();
        let table_row = map
            .rows
            .iter()
            .find(|row| row.kind == kind::TABLE)
            .expect("a table row");
        let para_row = map
            .rows
            .iter()
            .find(|row| row.kind == kind::PARA)
            .expect("a paragraph row");
        assert_eq!(
            table_row.item_count, 2,
            "the table keeps its own two items and does not acquire the fill"
        );
        assert_eq!(
            para_row.item_count, 3,
            "the paragraph owns the fill as well as the table"
        );
    }

    /// The row cap has to bound **rows**. `resolve` drains the span list at the end of every
    /// section, so a cap counting spans alone reset itself per section while the row set - one
    /// row per page a span touches - grew without a bound, and `truncated` stayed false.
    #[test]
    fn the_cap_bounds_rows_and_survives_a_section_boundary() {
        let para = Paragraph::default();
        let mut rec = SegmentRecorder::new();
        let filler = SegmentRow {
            page: 0,
            kind: kind::PARA,
            id: String::new(),
            bbox: None,
            chars: None,
            item_count: 0,
        };
        rec.map.rows = vec![filler; MAX_SEGMENT_ROWS];
        rec.row_parts = vec![Part::default(); MAX_SEGMENT_ROWS];
        // Spans are empty here, exactly as they are just after a section resolve.
        assert!(rec.spans.is_empty());
        rec.begin_paragraph(0, 0, &para, &page_with(0));
        rec.end_segment(&page_with(1));
        rec.resolve(&[page_with(1)]);
        let map = rec.finish();
        assert!(
            map.rows.iter().all(|row| row.id.is_empty()),
            "the capped paragraph must not have produced a row"
        );
        assert!(map.truncated, "and the map says the set is incomplete");
    }

    /// Two fragments of one cell in different columns of a multi-column section are separated
    /// by the gutter. Unioning them would publish one box covering both columns and the space
    /// between, which is ground the cell does not occupy, so they stay separate rows.
    #[test]
    fn non_touching_fragments_are_not_merged_into_one_box() {
        let row = |x0: f32, x1: f32| SegmentRow {
            page: 0,
            kind: kind::CELL,
            id: "abc.0.1.2".into(),
            bbox: Some(BoxPt {
                x0,
                y0: 10.0,
                x1,
                y1: 20.0,
            }),
            chars: None,
            item_count: 1,
        };
        let mut rec = SegmentRecorder::new();
        // Two vertically adjacent fragments in one column, plus one across the gutter.
        rec.map.rows = vec![row(10.0, 100.0), row(100.0, 150.0), row(300.0, 400.0)];
        rec.row_parts = vec![Part::default(); 3];
        let map = rec.finish();
        assert_eq!(map.rows.len(), 2, "touching merges, a gutter does not");
        assert_eq!(map.rows[0].bbox.unwrap().x0, 10.0);
        assert_eq!(map.rows[0].bbox.unwrap().x1, 150.0);
        assert_eq!(map.rows[1].bbox.unwrap().x0, 300.0);
    }

    /// #1010: at a zero gap the parts of a paragraph in two columns touch. They stay two rows, and
    /// a part opened again for its objects joins the text of its own column, also across a space.
    #[test]
    fn touching_parts_in_two_columns_stay_two_rows() {
        let row = |x0: f32, x1: f32| SegmentRow {
            page: 0,
            kind: kind::PARA,
            id: "abc.0.1".into(),
            bbox: Some(BoxPt {
                x0,
                y0: 10.0,
                x1,
                y1: 20.0,
            }),
            chars: None,
            item_count: 1,
        };
        let part = |column, resumed| Part { column, resumed };
        let mut rec = SegmentRecorder::new();
        rec.map.rows = vec![row(10.0, 100.0), row(100.0, 190.0), row(40.0, 60.0)];
        rec.map.rows[2].bbox = Some(BoxPt {
            x0: 40.0,
            y0: 50.0,
            x1: 60.0,
            y1: 70.0,
        });
        rec.row_parts = vec![part(0, false), part(1, false), part(0, true)];
        let map = rec.finish();
        let boxes: Vec<_> = map
            .rows
            .iter()
            .map(|r| r.bbox.map(|b| (b.x0, b.y0, b.x1, b.y1)))
            .collect();
        assert_eq!(
            boxes,
            [
                Some((10.0, 10.0, 100.0, 70.0)),
                Some((100.0, 10.0, 190.0, 20.0))
            ]
        );
    }

    /// Two columns of 100 points with a gap of 10, the paragraph's first line in the left one.
    fn two_columns() -> BodyColumns {
        BodyColumns {
            left: 0.0,
            width: 100.0,
            gap: 10.0,
            count: 2,
            band: 0,
        }
    }

    /// An object belongs to the last column that begins at or before its left edge, the gap before
    /// a column included, at the precision of the file. The right column begins at 29055 HWPUNIT,
    /// and with an odd body width at 31181.5 (#1071).
    #[test]
    fn an_object_on_the_boundary_is_in_the_right_column() {
        for (left, width, right) in [(5669.0, 23386.0, 29055.0), (8504.0, 22677.5, 31181.5)] {
            let columns = BodyColumns {
                left: left / 100.0,
                width: width / 100.0,
                gap: 0.0,
                count: 2,
                band: 0,
            };
            for (at, column) in [
                (0.0, 0),
                (right - 0.5, 0),
                (right - 0.25, 0),
                (right, 1),
                (right + 0.5, 1),
            ] {
                assert_eq!(columns.index_at(at / 100.0), column, "{at} of {right}");
            }
        }
        let gap = two_columns();
        for (left, column) in [(-5.0, 0), (99.99, 0), (100.0, 1), (110.0, 1), (500.0, 1)] {
            assert_eq!(gap.index_at(left), column, "{left}");
        }
    }

    /// A paragraph that anchors a table.
    fn para_with_an_object() -> Paragraph {
        let table = first_table(&mut table_markdown()).clone();
        Paragraph {
            controls: vec![Control::Table(table)],
            ..Default::default()
        }
    }

    /// A paragraph without an object opens no part for one (#1010).
    #[test]
    fn a_paragraph_without_an_object_opens_no_part_for_one() {
        let columns = GenericControl {
            ctrl_id: *b"cold",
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
        };
        let para = Paragraph {
            controls: vec![Control::Generic(columns)],
            ..Default::default()
        };
        for (para, parts) in [(para, 2), (para_with_an_object(), 3)] {
            let mut rec = SegmentRecorder::new();
            rec.begin_paragraph(0, 0, &para, &page_with(0));
            rec.next_column(&page_with(1));
            rec.objects_in_columns(&para, &page_with(2), two_columns(), false);
            rec.end_segment(&page_with(3));
            assert_eq!(rec.spans.len(), parts);
        }
    }

    /// The objects of a paragraph that draw nothing hold no part, whichever columns they are in:
    /// the part of the text stands for the paragraph. One whose items come later holds it (#1071).
    #[test]
    fn objects_that_draw_nothing_hold_no_part() {
        let para = para_with_an_object();
        for (claimed, parts) in [(false, 1), (true, 2)] {
            let mut rec = SegmentRecorder::new();
            rec.begin_paragraph(0, 0, &para, &page_with(0));
            rec.objects_in_columns(&para, &page_with(1), two_columns(), false);
            for left in [150.0, 0.0, 150.0] {
                rec.object_column(|| left, &page_with(1));
            }
            let owner = if claimed { rec.claim() } else { None };
            rec.end_segment(&page_with(1));
            assert_eq!(rec.spans.len(), parts);
            rec.items_attached(owner, 1, 1);
            rec.resolve(&[page_with(2)]);
            assert_eq!(rec.finish().rows.len(), parts);
        }
    }

    /// The piece that goes to a later page takes its room when it is announced, and has none after
    /// a part was dropped, so that no row follows a missing one (#1071).
    #[test]
    fn a_part_to_come_takes_room_before_its_page() {
        let para = para_with_an_object();
        for (count, free) in [(0, 2), (1, 1)] {
            let mut rec = SegmentRecorder::new();
            rec.begin_paragraph(0, 0, &para, &page_with(0));
            rec.objects_in_columns(&para, &page_with(0), two_columns(), false);
            rec.carried += rec.room() - 2;
            let part = rec.part_to_come(0.0);
            assert!(part.is_some());
            assert_eq!(rec.room(), 1);
            let mut carried = CarriedSegments::default();
            rec.add_part(&mut carried, part, count);
            assert_eq!(rec.room(), free);
            assert_eq!(carried.spans.len(), count);
            rec.attach_carried(carried, 0, count);
            assert_eq!(rec.room(), free);

            rec.map.truncated = true;
            assert!(rec.part_to_come(0.0).is_none());
        }
    }

    /// A recorder with `free` rows left below the cap.
    fn nearly_full(free: usize) -> SegmentRecorder {
        let mut rec = SegmentRecorder::new();
        let filler = SegmentRow {
            page: 0,
            kind: kind::PARA,
            id: "x".to_string(),
            bbox: None,
            chars: None,
            item_count: 0,
        };
        rec.map.rows = vec![filler; MAX_SEGMENT_ROWS - free];
        rec.row_parts = vec![Part::default(); MAX_SEGMENT_ROWS - free];
        rec
    }

    /// The rows after the ones of [`nearly_full`]: paragraph, page and number of items.
    fn added(map: &SegmentMap) -> Vec<(String, usize, usize)> {
        map.rows
            .iter()
            .filter(|row| row.id != "x")
            .map(|row| {
                let (_, path) = row.id.split_once('.').expect("a path");
                (path.to_string(), row.page, row.item_count)
            })
            .collect()
    }

    /// Only what the report lists takes a place under the row cap: a picture alone in its
    /// paragraph takes one in any column, a blank paragraph none (#1070).
    #[test]
    fn a_part_that_draws_nothing_takes_no_place_under_the_cap() {
        let picture = para_with_an_object();
        for (columns, deferred) in [
            (0, false),
            (1, false),
            (2, false),
            (0, true),
            (1, true),
            (2, true),
        ] {
            for free in [1, 2] {
                let mut rec = nearly_full(free);
                for index in 0..3 {
                    rec.begin_paragraph(0, index, &Paragraph::default(), &page_with(0));
                    rec.end_segment(&page_with(0));
                }
                rec.begin_paragraph(0, 3, &picture, &page_with(0));
                for _ in 0..columns {
                    rec.next_column(&page_with(0));
                }
                rec.objects_in_columns(&picture, &page_with(0), two_columns(), false);
                // A picture in a paint layer is placed when the page ends.
                let owner = if deferred { rec.claim() } else { None };
                let drawn = usize::from(!deferred);
                rec.end_segment(&page_with(drawn));
                rec.begin_paragraph(0, 4, &Paragraph::default(), &page_with(drawn));
                rec.end_segment(&page_with(drawn + 1));
                if deferred {
                    rec.items_inserted_for(owner, 0, 1);
                }
                rec.resolve(&[page_with(2)]);
                let map = rec.finish();
                let all = [("0.3".to_string(), 0, 1), ("0.4".to_string(), 0, 1)];
                assert_eq!(added(&map), all[..free], "{columns} columns {deferred}");
                assert_eq!(map.truncated, free == 1);
            }
        }
    }

    /// A blank paragraph holds no span, so any number of them leaves the picture after them its row,
    /// and a shaded one keeps its own (#1070).
    #[test]
    fn blank_paragraphs_do_not_fill_the_recorder() {
        let picture = para_with_an_object();
        let mut rec = nearly_full(2);
        rec.begin_paragraph(0, 0, &Paragraph::default(), &page_with(0));
        rec.end_segment(&page_with(1));
        for index in 1..=MAX_PENDING_SPANS {
            rec.begin_paragraph(0, index, &Paragraph::default(), &page_with(1));
            rec.end_segment(&page_with(1));
        }
        rec.begin_paragraph(0, MAX_PENDING_SPANS + 1, &picture, &page_with(1));
        rec.objects_in_columns(&picture, &page_with(1), two_columns(), false);
        rec.end_segment(&page_with(2));
        rec.resolve(&[page_with(2)]);
        let map = rec.finish();
        let last = format!("0.{}", MAX_PENDING_SPANS + 1);
        assert_eq!(added(&map), [("0.0".to_string(), 0, 1), (last, 0, 1)]);
        assert!(!map.truncated);
    }

    /// An empty part on a later page keeps the place, and the turn under the cap, of what its
    /// paragraph draws there next: text that a split cell continues on a page stands before the
    /// cell, as it does where the paragraph is not empty on an earlier page (#1070).
    #[test]
    fn a_split_cell_lists_its_text_first_on_the_page_it_continues_on() {
        let text = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        let mut doc = table_markdown();
        let table = first_table(&mut doc).clone();
        for room in [5, 4] {
            let mut rec = nearly_full(room);
            rec.begin_paragraph(0, 0, &text, &page_with(0));
            // The cell is cut before the paragraph's text, and on the next page once more.
            for (page, items) in [(0, 0), (1, 0), (1, 1)] {
                if page > rec.page {
                    rec.page_pushed();
                }
                rec.begin_cell(0, &table.cells[0], &page_with(0));
                rec.begin_cell_paragraph(0, &text, &page_with(0));
                rec.end_segment(&page_with(items));
                rec.end_segment(&page_with(items));
            }
            rec.end_segment(&page_with(1));
            rec.resolve(&[page_with(0), page_with(1)]);
            let map = rec.finish();
            // With four places the second part of the cell on the page has none.
            let rows = [
                ("0.0.0", 0, 0),
                ("0.0.0.0", 1, 1),
                ("0.0.0", 1, room - 4),
                ("0.0", 1, 1),
            ]
            .map(|(path, page, items)| (path.to_string(), page, items));
            assert_eq!(added(&map), rows, "{room}");
            assert_eq!(map.truncated, room == 4);
        }
    }

    /// An empty part after text of the same paragraph on the page and in the column does not move the
    /// text that follows it in front of the cell beside it (#1070).
    #[test]
    fn an_empty_part_after_text_gives_its_place_to_nothing() {
        let text = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        let mut rec = SegmentRecorder::new();
        let mut page = page_with(0);
        rec.begin_paragraph(0, 0, &text, &page);
        for (index, y) in [(0, Some(0.0)), (0, None), (1, Some(0.0)), (0, Some(300.0))] {
            rec.begin_cell_paragraph(index, &text, &page);
            if let Some(y) = y {
                let mut item = glyphs(0, "A");
                if let Item::Glyphs { y: top, .. } = &mut item {
                    *top += y;
                }
                page.items.push(item);
            }
            rec.end_segment(&page);
        }
        rec.end_segment(&page);
        rec.resolve(&[page]);
        let order = added(&rec.finish()).into_iter().map(|(id, ..)| id);
        assert_eq!(
            order.collect::<Vec<_>>(),
            ["0.0.0", "0.0.1", "0.0.0", "0.0"]
        );
    }

    /// The text of a cell that a change of columns carries to the next page is listed there with its
    /// characters, also after an empty part of the same paragraph (#1070).
    #[test]
    fn carried_text_after_an_empty_part_keeps_its_row() {
        let text = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        let mut rec = SegmentRecorder::new();
        let mut page = page_with(0);
        rec.begin_paragraph(0, 0, &text, &page);
        let mut fork = rec.fork();
        for drawn in [false, true] {
            fork.begin_cell_paragraph(0, &text, &page);
            if drawn {
                page.items.push(glyphs(0, "A"));
            }
            fork.end_segment(&page);
        }
        let carried = rec.absorb(fork, None, (0, 1));
        rec.page_pushed();
        rec.attach_carried(carried, 0, 1);
        rec.page_pushed();
        rec.end_segment(&page_with(0));
        rec.resolve(&[page_with(0), page, page_with(0)]);
        let map = rec.finish();
        let row = (map.rows.iter())
            .find(|row| row.id.ends_with(".0.0.0") && row.page == 1)
            .expect("the row of the carried text");
        assert_eq!((row.item_count, row.chars.is_some()), (1, true));
    }

    /// A paragraph that closed an empty part on a page the budget then refused has no row there
    /// (#1070).
    #[test]
    fn an_empty_part_on_a_refused_page_has_no_row() {
        let text = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &text, &page_with(0));
        rec.end_segment(&page_with(1));
        rec.page_pushed();
        rec.begin_paragraph(0, 1, &text, &page_with(0));
        rec.next_column(&page_with(0));
        rec.resolve(&[page_with(1)]);
        let map = rec.finish();
        assert!(map.truncated);
        assert_eq!(added(&map), [("0.0".to_string(), 0, 1)]);
    }

    /// A picture that returns to the column its paragraph started in is listed first and is the
    /// last to be cut (#1070).
    #[test]
    fn the_cap_keeps_the_part_that_is_listed_first() {
        let picture = para_with_an_object();
        let boxes = [1, 2].map(|free| {
            let mut rec = nearly_full(free);
            rec.begin_paragraph(0, 0, &picture, &page_with(0));
            rec.next_column(&page_with(0));
            rec.objects_in_columns(&picture, &page_with(1), two_columns(), false);
            rec.end_segment(&page_with(2));
            rec.resolve(&[page_with(2)]);
            let map = rec.finish();
            let rows = map.rows.iter().filter(|row| row.id != "x");
            rows.map(|row| row.bbox.map(|b| (b.x0, b.y0)))
                .collect::<Vec<_>>()
        });
        assert_eq!((boxes[0].len(), boxes[1].len()), (1, 2));
        assert_ne!(boxes[1][0], boxes[1][1], "setup");
        assert_eq!(boxes[0][0], boxes[1][0]);
    }

    /// A section entered after a dropped part collects nothing more (#1070).
    #[test]
    fn a_truncated_recorder_collects_no_paragraph_ids() {
        let mut rec = SegmentRecorder::new();
        rec.map.truncated = true;
        rec.begin_paragraph(0, 0, &para_with_an_object(), &page_with(0));
        rec.end_segment(&page_with(1));
        assert!(rec.segmented.is_empty());
        // Nor through the recorder of a table that crosses a page.
        let mut fork = rec.fork();
        fork.begin_cell_paragraph(0, &para_with_an_object(), &page_with(0));
        fork.end_segment(&page_with(1));
        rec.absorb(fork, None, (0, 1));
        assert!(rec.segmented.is_empty());
    }

    /// A cell and its text wait for the next page while a later paragraph closes on this one. They
    /// opened first, so where the recorder has room for two or one, the later paragraph, and then the
    /// text, is left out.
    #[test]
    fn carried_parts_keep_their_places_in_a_full_recorder() {
        let text = Paragraph {
            chars: vec![HwpChar::Text('A')],
            ..Default::default()
        };
        let mut doc = table_markdown();
        let cell = first_table(&mut doc).cells[0].clone();
        for room in [4, 3, 2] {
            let mut rec = SegmentRecorder::new();
            // The open paragraph takes one place.
            rec.carried = MAX_PENDING_SPANS - room;
            rec.begin_paragraph(0, 0, &para_with_an_object(), &page_with(0));
            let mut fork = rec.fork();
            fork.begin_cell(0, &cell, &page_with(0));
            fork.begin_cell_paragraph(0, &text, &page_with(0));
            let mut piece = page_with(0);
            piece.items.push(glyphs(0, "A"));
            fork.end_segment(&piece);
            fork.end_segment(&piece);
            let carried = rec.absorb(fork, None, (0, 1));
            rec.end_segment(&page_with(0));
            let mut page = page_with(0);
            rec.begin_paragraph(0, 1, &text, &page);
            page.items.push(glyphs(0, "A"));
            rec.end_segment(&page);
            rec.page_pushed();
            rec.attach_carried(carried, 0, 1);
            rec.resolve(&[page, piece]);
            let map = rec.finish();
            let mut ids: Vec<_> = added(&map).into_iter().map(|row| row.0).collect();
            ids.sort();
            let all = ["0.0", "0.0.0", "0.0.0.0", "0.1"];
            assert_eq!(ids, all[..room], "room for {room}");
            assert_eq!(map.truncated, room < 4, "room for {room}");
        }
    }

    /// A scratch layout that dropped a part keeps the ones it recorded before.
    #[test]
    fn a_full_scratch_layout_keeps_what_it_recorded() {
        let mut doc = table_markdown();
        let cell = first_table(&mut doc).cells[0].clone();
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &para_with_an_object(), &page_with(0));
        let mut fork = rec.fork();
        fork.begin_cell(0, &cell, &page_with(0));
        let mut piece = page_with(0);
        piece.items.push(glyphs(0, "A"));
        fork.end_segment(&piece);
        fork.map.truncated = true;
        let carried = rec.absorb(fork, None, (0, 1));
        rec.end_segment(&page_with(0));
        rec.page_pushed();
        rec.attach_carried(carried, 0, 1);
        rec.resolve(&[page_with(0), piece]);
        let map = rec.finish();
        assert!(map.truncated);
        assert!(map.rows.iter().any(|row| row.id.ends_with(".0.0.0")));
    }

    /// Every picture up to the cap has its row, also when the paragraphs hold more parts than the
    /// cap has places, and the one that reaches it changes column (#1070).
    #[test]
    fn paragraphs_that_hold_only_a_picture_fill_the_cap() {
        let picture = para_with_an_object();
        let mut rec = SegmentRecorder::new();
        let mut page = page_with(0);
        for index in 0..=MAX_SEGMENT_ROWS {
            rec.begin_paragraph(0, index, &picture, &page);
            if index + 1 >= MAX_SEGMENT_ROWS {
                rec.next_column(&page);
            }
            rec.objects_in_columns(&picture, &page, two_columns(), false);
            page.items.append(&mut page_with(1).items);
            rec.end_segment(&page);
        }
        rec.resolve(&[page]);
        let map = rec.finish();
        assert!(map.truncated, "one paragraph is over the cap");
        assert_eq!(map.rows.len(), MAX_SEGMENT_ROWS);
        assert!(map.rows.iter().all(|row| row.item_count == 1));
        let last = format!(".0.{}", MAX_SEGMENT_ROWS - 1);
        assert!(map.rows[MAX_SEGMENT_ROWS - 1].id.ends_with(&last));
    }

    /// A paragraph whose text starts after empty columns holds a part only where it draws and where
    /// its objects can go, and has the row of its text in that column (#1010, #1070).
    #[test]
    fn empty_columns_before_the_text_hold_no_parts() {
        let para = Paragraph {
            chars: vec![hwp_model::HwpChar::Text('A')],
            ..Default::default()
        };
        for first_line_moved in [false, true] {
            let mut rec = SegmentRecorder::new();
            let mut page = page_with(0);
            rec.begin_paragraph(0, 0, &para, &page);
            for column in 1..8 {
                rec.next_column(&page);
                if first_line_moved && column == 1 {
                    rec.anchor_here();
                }
            }
            page.items.push(glyphs(7, "A"));
            rec.end_segment(&page);
            assert_eq!(rec.spans.len(), if first_line_moved { 3 } else { 2 });
            rec.resolve(&[page]);
            assert_eq!(rec.row_parts.len(), 1);
            assert_eq!(rec.row_parts[0].column, 7);
            let map = rec.finish();
            assert!(!map.truncated);
            let chars = map.rows[0].chars.expect("the text of the row");
            assert_eq!((chars.start, chars.end), (7, 8));
        }
    }

    /// After a dropped part nothing is recorded, in later sections either, so the rows are a prefix
    /// of the document. A paragraph on two pages takes two places (#1070).
    #[test]
    fn nothing_is_recorded_after_a_dropped_part() {
        for free in 1..5 {
            let mut rec = nearly_full(free);
            rec.begin_paragraph(0, 0, &Paragraph::default(), &page_with(0));
            rec.content_end(&page_with(1));
            rec.page_pushed();
            rec.end_segment(&page_with(1));
            rec.begin_paragraph(0, 1, &Paragraph::default(), &page_with(1));
            rec.end_segment(&page_with(2));
            rec.resolve(&[page_with(1), page_with(2)]);
            rec.begin_paragraph(1, 0, &Paragraph::default(), &page_with(2));
            rec.end_segment(&page_with(3));
            rec.resolve(&[page_with(1), page_with(3)]);
            let map = rec.finish();
            let all = [("0.0", 0), ("0.0", 1), ("0.1", 1), ("1.0", 1)]
                .map(|(path, page)| (path.to_string(), page, 1));
            assert_eq!(added(&map), all[..free], "{free}");
            assert_eq!(map.truncated, free < all.len());
        }
    }

    /// The cap cuts what opened last: the paragraph around a table keeps its row before the table,
    /// and the table before its cells, which close first (#1070).
    #[test]
    fn the_cap_cuts_cells_before_their_table() {
        let mut doc = table_markdown();
        let table = first_table(&mut doc).clone();
        for free in 1..4 {
            let mut rec = nearly_full(free);
            rec.begin_paragraph(0, 0, &Paragraph::default(), &page_with(0));
            rec.begin_table(0, &table, &page_with(0));
            rec.begin_cell(0, &table.cells[0], &page_with(0));
            rec.end_segment(&page_with(1));
            rec.end_segment(&page_with(1));
            rec.end_segment(&page_with(1));
            rec.resolve(&[page_with(1)]);
            let map = rec.finish();
            let kinds: Vec<_> = map
                .rows
                .iter()
                .filter(|row| row.id != "x")
                .map(|row| row.kind)
                .collect();
            let want = [
                &[kind::PARA][..],
                &[kind::TABLE, kind::PARA],
                &[kind::CELL, kind::TABLE, kind::PARA],
            ];
            assert_eq!(kinds, want[free - 1]);
            assert_eq!(map.truncated, free < 3);
        }
    }

    /// A column switch without an open span, or inside one that was dropped, records nothing.
    #[test]
    fn a_column_switch_outside_a_recorded_span_records_nothing() {
        let page = page_with(0);
        let para = para_with_an_object();
        for mut rec in [SegmentRecorder::new(), SegmentRecorder::disabled()] {
            rec.next_column(&page);
            assert_eq!(
                rec.objects_in_columns(&para, &page, two_columns(), false),
                None
            );
            assert!(rec.open.is_empty() && rec.spans.is_empty());
        }
        let mut rec = SegmentRecorder::new();
        rec.map.truncated = true;
        rec.begin_paragraph(0, 0, &para, &page);
        rec.next_column(&page);
        assert_eq!(
            rec.objects_in_columns(&para, &page, two_columns(), false),
            None
        );
        assert_eq!(rec.open.len(), 1, "the paragraph's own span stays open");
        rec.end_segment(&page);
        assert!(rec.spans.is_empty() && rec.open.is_empty());
    }

    /// The 2x2 table with `cells_to_empty` of its cells stripped of their text and their
    /// border.
    fn borderless_empty_table(cells_to_empty: usize) -> Document {
        let mut doc = table_markdown();
        let mut touched = 0;
        for cell in first_table(&mut doc).cells.iter_mut().take(cells_to_empty) {
            for cell_para in &mut cell.paragraphs {
                cell_para.chars.clear();
                cell_para.line_segs.clear();
            }
            // A border fill id with no entry behind it: no background and no stroked border,
            // so the cell contributes no display item at all.
            cell.border_fill = hwp_model::BorderFillId(u16::MAX);
            touched += 1;
        }
        assert_eq!(
            touched, cells_to_empty,
            "the fixture must reach that many cells"
        );
        doc
    }

    /// A borderless table whose cells are empty keeps every row, because `table` and `cell`
    /// are exempt from the no-box-no-range drop.
    ///
    /// Their `chars` is `None` by design, so for them that rule would collapse to
    /// `bbox.is_some()` - a different rule from the one it states. A borderless layout table
    /// with empty cells is an ordinary HWP construct and produces no display item, so the
    /// widened version deleted it from the published geometry: one emptied cell published 3
    /// cell rows instead of 4, and emptying all four removed the `table` row as well, leaving
    /// zero rows for a table that is really there.
    ///
    /// It also broke `render-layout-v1`'s own text. That schema says `box: null` means "this
    /// segment produced no display item, by design"; with the widened rule, `box: null` became
    /// reachable only for `bookmark`, so the emitter could no longer produce a state its own
    /// schema documents. This case had no coverage before, which is why the widening went
    /// unnoticed.
    #[test]
    fn a_borderless_table_with_empty_cells_keeps_every_row() {
        // `cells_to_empty` = how many of the 2x2 table's cells lose their text and their
        // border. Both counts are checked: one emptied cell was the reviewer's repro, all four
        // is the case that also took the table row with it.
        fn empty_cells(cells_to_empty: usize) -> (usize, usize) {
            let (_, map) = lay_out(&borderless_empty_table(cells_to_empty));
            (
                rows_of(&map, kind::CELL).len(),
                rows_of(&map, kind::TABLE).len(),
            )
        }

        let full = empty_cells(0);
        assert_eq!(full, (4, 1), "the untouched 2x2 table is the baseline");
        assert_eq!(
            empty_cells(1),
            (4, 1),
            "one borderless empty cell must still publish its own row"
        );
        assert_eq!(
            empty_cells(4),
            (4, 1),
            "a wholly borderless empty table is still a table that is there"
        );
    }

    /// An EMPTY paragraph produces no envelope segment either, so a row for it would carry an
    /// id that joins to nothing - the same rule as the unanchored bookmark below.
    ///
    /// Found by 05-06's cross-artifact join-key test, which compares the two PUBLISHED
    /// artifacts: `hwp cat --segments v2` emits nothing for a paragraph with no characters,
    /// while the recorder was emitting a row for it with no box AND no character range. Such a
    /// row measures nothing at all - it is an id, a kind and two nulls - and it made layout ids
    /// stop being a subset of envelope ids on the committed sample.
    #[test]
    fn an_empty_paragraph_produces_no_row() {
        let mut doc = hwp_convert::from_markdown("첫 문단.\n\n둘째 문단.\n");
        // An empty paragraph between the two, exactly as the committed sample carries.
        let para_shape = doc.sections[0].paragraphs[0].para_shape;
        doc.sections[0].paragraphs.insert(
            1,
            hwp_model::Paragraph {
                para_shape,
                ..Default::default()
            },
        );
        let (_, map) = lay_out(&doc);
        assert!(
            map.rows
                .iter()
                .all(|row| row.bbox.is_some() || row.chars.is_some()),
            "a row with neither a box nor a range joins to nothing: {:?}",
            map.rows
                .iter()
                .filter(|r| r.bbox.is_none() && r.chars.is_none())
                .map(|r| (&r.id, r.kind))
                .collect::<Vec<_>>()
        );
    }

    /// An unanchored `bokm` control produces no envelope segment, so a row for it would carry
    /// an id that joins to nothing.
    #[test]
    fn a_bookmark_with_no_anchor_character_produces_no_row() {
        let mut doc = hwp_convert::from_markdown("책갈피 문단.\n");
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Generic(bookmark_control()));
        let (_, map) = lay_out(&doc);
        assert!(
            rows_of(&map, kind::BOOKMARK).is_empty(),
            "no anchor character, no segment, no row"
        );
    }

    /// The layout pass can return early on an exhausted budget. The pages it returns carry
    /// content whose provenance was recorded, so the rows for them must be published too:
    /// before, the in-progress section's spans were dropped on the floor and the caller got a
    /// `DisplayList` with pages and a `SegmentMap` with nothing for them.
    #[test]
    fn an_aborted_layout_still_publishes_the_rows_it_recorded() {
        let doc = split_mid_paragraph(false);
        let mut store = FontStore::new();
        let mut warnings = RenderIssueAccumulator::new();
        warnings.set_page_limit(1); // the second page cannot be opened
        let (list, map) =
            crate::layout::layout_document_with_segments(&doc, &mut store, &mut warnings);
        assert_eq!(list.pages.len(), 1, "the budget stopped the second page");
        assert!(
            !map.rows.is_empty(),
            "the rows for the page that was returned must be published"
        );
        assert!(
            map.rows.iter().all(|row| row.page < list.pages.len()),
            "and every row must index a page the caller actually received"
        );
    }

    // --- the cross-artifact join, on documents built here ----------------------------------
    //
    // `crates/hwp-cli/tests/render_layout.rs` checks the join on the published artifacts of
    // every fixture a host has; most of those are gitignored, so these build each case the
    // join depends on and run it everywhere.

    /// Path depth of an id: `<checksum>.<section>.<indices...>`.
    fn depth(id: &str) -> usize {
        id.split('.').count() - 2
    }

    /// Both directions of the join on one document: row ids that name no envelope segment, and
    /// envelope `para`/`table`/`cell`/`bookmark` ids that have no row - anywhere, drawing-object
    /// text included.
    fn join_orphans(doc: &Document) -> (Vec<String>, Vec<String>) {
        use hwp_convert::SegmentKind;
        let (_, map) = lay_out(doc);
        let (_, segments) =
            hwp_convert::to_markdown_with_segments_v2(doc, &Default::default()).expect("no IO");
        let envelope: std::collections::HashSet<&str> =
            segments.iter().map(|s| s.id.as_str()).collect();
        let rows: std::collections::HashSet<&str> =
            map.rows.iter().map(|row| row.id.as_str()).collect();
        let mut layout_orphans: Vec<String> = rows
            .iter()
            .filter(|id| !envelope.contains(*id))
            .map(|id| id.to_string())
            .collect();
        layout_orphans.sort();
        let envelope_orphans = segments
            .iter()
            .filter(|s| {
                matches!(
                    s.kind,
                    SegmentKind::Para
                        | SegmentKind::Table
                        | SegmentKind::Cell
                        | SegmentKind::Bookmark
                ) && !rows.contains(s.id.as_str())
            })
            .map(|s| s.id.clone())
            .collect();
        (layout_orphans, envelope_orphans)
    }

    fn assert_joins(doc: &Document, what: &str) {
        let (layout, envelope) = join_orphans(doc);
        assert!(
            layout.is_empty() && envelope.is_empty(),
            "{what}: rows naming no envelope segment {layout:?}; envelope segments with no row \
             {envelope:?}"
        );
    }

    /// Appends an extended-control character bound to `control`, the way a real file anchors
    /// one.
    fn attach(para: &mut Paragraph, code: u16, control: Control) {
        para.chars.push(HwpChar::ExtCtrl {
            code,
            ctrl_id: control.ctrl_id(),
            payload: Vec::new(),
            ctrl_index: Some(para.controls.len() as u32),
        });
        para.controls.push(control);
    }

    fn table_markdown() -> Document {
        hwp_convert::from_markdown("| 가 | 나 |\n|---|---|\n| 1 | 2 |\n")
    }

    fn first_table(doc: &mut Document) -> &mut Table {
        doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|para| para.controls.iter_mut())
            .find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("the fixture carries a table")
    }

    /// A drawing object: a rectangle when `drawn`, otherwise a `gso ` with nothing the renderer
    /// can draw.
    fn drawing(drawn: bool) -> Control {
        let mut control = bookmark_control();
        control.ctrl_id = *b"gso ";
        if drawn {
            control.gso_shapes.push(hwp_model::ShapeGeom {
                placement: None,
                kind: hwp_model::ShapeKind::Rect,
                x: 1_000,
                y: 1_000,
                w: 2_000,
                h: 2_000,
                points: Vec::new(),
                fill: 0,
                fill_gradient: None,
                border_color: 0,
                border_width: 10,
                round_ratio: 0,
                border_style: 0,
                arrow_start: 0,
                arrow_end: 0,
                anchored: false,
                description: None,
                image_fill_dropped: false,
                text_margins: None,
                text_vert_align: None,
            });
        }
        Control::Generic(control)
    }

    /// #283: a cell's paragraphs, a table nested in one, the nested table's cells and their
    /// paragraphs all have rows, under exactly the paths the envelope gives them.
    #[test]
    fn cell_paragraphs_and_nested_tables_join_the_envelope_both_ways() {
        let mut doc = table_markdown();
        let inner = first_table(&mut doc).clone();
        attach(
            &mut first_table(&mut doc).cells[0].paragraphs[0],
            hwp_model::paragraph::ctrl_char::OBJECT,
            Control::Table(inner),
        );
        let (_, map) = lay_out(&doc);
        for (kind, at) in [
            (kind::PARA, 4),  // a paragraph in a cell
            (kind::TABLE, 5), // the table nested in it
            (kind::CELL, 6),  // a cell of the nested table
            (kind::PARA, 7),  // a paragraph in that cell
        ] {
            assert!(
                map.rows
                    .iter()
                    .any(|row| row.kind == kind && depth(&row.id) == at),
                "no {kind} row at depth {at}: {:?}",
                map.rows.iter().map(|r| &r.id).collect::<Vec<_>>()
            );
        }
        assert_joins(&doc, "a nested table");
    }

    /// A bookmark in a cell is recorded under its cell paragraph's path, not the body
    /// paragraph's: `begin_cell_paragraph` leaves `para_path` alone, and `bookmark` resolves
    /// against the innermost open paragraph.
    #[test]
    fn a_bookmark_inside_a_cell_keeps_its_cell_relative_path() {
        let mut doc = table_markdown();
        attach(
            &mut first_table(&mut doc).cells[1].paragraphs[0],
            hwp_model::paragraph::ctrl_char::BOOKMARK,
            Control::Generic(bookmark_control()),
        );
        let (_, map) = lay_out(&doc);
        let bookmarks = rows_of(&map, kind::BOOKMARK);
        assert_eq!(bookmarks.len(), 1, "one anchored bookmark, one row");
        assert_eq!(
            depth(&bookmarks[0].id),
            5,
            "[para, table, cell, cell paragraph, bookmark]: {}",
            bookmarks[0].id
        );
        assert_joins(&doc, "a bookmark in a cell");
    }

    /// #285: a paragraph that shapes no text but is drawn has a row, and the envelope a point
    /// `para` segment for it - a drawing alone in the body or in a cell, a drawing the renderer
    /// cannot draw, and a paragraph of whitespace.
    #[test]
    fn a_drawn_paragraph_without_text_joins_the_envelope_both_ways() {
        for (what, drawn, in_cell) in [
            ("a drawing alone", true, false),
            ("a drawing alone in a cell", true, true),
            ("a drawing that draws nothing", false, false),
        ] {
            let mut doc = table_markdown();
            let mut para = Paragraph {
                para_shape: doc.sections[0].paragraphs[0].para_shape,
                ..Default::default()
            };
            attach(
                &mut para,
                hwp_model::paragraph::ctrl_char::OBJECT,
                drawing(drawn),
            );
            let id = if in_cell {
                let cell = &mut first_table(&mut doc).cells[0];
                cell.paragraphs.push(para);
                None
            } else {
                doc.sections[0].paragraphs.push(para);
                Some(doc.sections[0].paragraphs.len() - 1)
            };
            let (_, map) = lay_out(&doc);
            if let Some(index) = id {
                let row = map
                    .rows
                    .iter()
                    .find(|row| {
                        depth(&row.id) == 1 && row.id.split('.').nth(2) == Some(&index.to_string())
                    })
                    .unwrap_or_else(|| panic!("{what}: the paragraph must have a row"));
                assert_eq!(row.bbox.is_some(), drawn, "{what}: {row:?}");
                assert_eq!(row.chars, None, "{what}: it shapes no text");
            }
            assert_joins(&doc, what);
        }

        let mut doc = hwp_convert::from_markdown("첫 문단.\n\n둘째 문단.\n");
        let para = &mut doc.sections[0].paragraphs[1];
        para.chars.retain(|ch| !matches!(ch, HwpChar::Text(_)));
        para.chars.extend("   ".chars().map(HwpChar::Text));
        assert_joins(&doc, "a paragraph of whitespace");
    }

    /// The paragraph anchoring a borderless table with empty cells draws nothing, but the
    /// envelope has a segment for it (the table's markup), so it keeps its row.
    #[test]
    fn the_paragraph_anchoring_a_borderless_empty_table_keeps_its_row() {
        let doc = borderless_empty_table(4);
        let (_, map) = lay_out(&doc);
        assert!(
            rows_of(&map, kind::PARA)
                .iter()
                .any(|row| row.bbox.is_none() && row.chars.is_none()),
            "the anchoring paragraph's row measures nothing and must survive anyway"
        );
        assert_joins(&doc, "a borderless empty table");
    }

    /// Cell 0 of the table holding its one-line fallback paragraph (no cached geometry, so it
    /// flows) and then a cached paragraph whose two lines Hancom stored at the top of the cell.
    /// The flow floor pushes the cached paragraph down below the first one by about one line,
    /// and `cell_height` - the stored row height, which a cached cell never grows past its own
    /// cache - decides how much of it stays inside the cell: `layout_box_para_iter` clips, and
    /// does not draw, every shifted line that would cross the cell's bottom edge. Positions come
    /// from the cached `LineSeg`s and the character shape's size, not from shaping, so no font
    /// decides where the edge falls.
    fn shifted_cell(cell_height: i32) -> (Document, String) {
        let mut doc = table_markdown();
        let cell = &mut first_table(&mut doc).cells[0];
        let mut cached = cell.paragraphs[0].clone();
        cached.chars.retain(|ch| !matches!(ch, HwpChar::Text(_)));
        let text_start = cached.wchar_len();
        cached.chars.extend("첫줄둘째".chars().map(HwpChar::Text));
        let seg = |text_start: u32, v_pos: i32| hwp_model::paragraph::LineSeg {
            text_start,
            v_pos,
            line_height: 1_000,
            text_height: 1_000,
            baseline_gap: 850,
            line_spacing: 0,
            col_start: 0,
            seg_width: 4_000,
            flags: 0,
        };
        cached.line_segs = vec![seg(text_start, 0), seg(text_start + 2, 1_000)];
        cell.paragraphs.push(cached);
        cell.height = hwp_model::units::HwpUnit(cell_height);
        let (para_index, control_index) = first_table_at(&doc);
        let cell_path = SegmentPath {
            section: 0,
            indices: vec![para_index, control_index, 0, 1],
        };
        let para = first_table(&mut doc).cells[0].paragraphs[1].clone();
        (doc, segment_id::paragraph_id(&cell_path, &para))
    }

    /// (body paragraph index, control index) of the first table.
    fn first_table_at(doc: &Document) -> (usize, usize) {
        doc.sections[0]
            .paragraphs
            .iter()
            .enumerate()
            .find_map(|(p, para)| {
                para.controls
                    .iter()
                    .position(|control| matches!(control, Control::Table(_)))
                    .map(|c| (p, c))
            })
            .expect("the fixture carries a table")
    }

    fn lay_out_reporting_overflow(doc: &Document) -> (SegmentMap, bool) {
        let mut store = FontStore::new();
        let mut warnings = RenderIssueAccumulator::new();
        let (_, map) = crate::layout::layout_document_with_segments(doc, &mut store, &mut warnings);
        let overflow =
            warnings.finish().issues.iter().any(|issue| {
                issue.code == crate::issues::RenderIssueCode::TableCellContentOverflow
            });
        (map, overflow)
    }

    /// A cell paragraph with text, every line of which was clipped at the cell's edge, drew
    /// nothing - but the envelope has its text segment, so it keeps exactly one row: no box,
    /// because nothing was drawn and none is invented (D-08a), and no range, because it drew
    /// none of its characters. It used to publish no row at all, which the merge-gate review
    /// measured as an envelope id with no geometry in 15 of 50 real documents.
    #[test]
    fn a_fully_clipped_cell_paragraph_keeps_one_empty_row() {
        let (doc, id) = shifted_cell(100);
        let (map, overflow) = lay_out_reporting_overflow(&doc);
        assert!(
            overflow,
            "the fixture must clip, or this test proves nothing"
        );
        let rows: Vec<&SegmentRow> = map.rows.iter().filter(|row| row.id == id).collect();
        assert_eq!(rows.len(), 1, "exactly one row: {rows:?}");
        assert_eq!(rows[0].kind, kind::PARA);
        assert_eq!(
            rows[0].bbox, None,
            "nothing was drawn, and no box is invented"
        );
        assert_eq!(rows[0].chars, None, "it drew none of its characters");
        assert_joins(&doc, "a fully clipped cell paragraph");
    }

    /// A partially clipped cell paragraph publishes the row of the lines it drew, exactly as
    /// before: one row, its box, and a range covering its first line only - no extra empty row
    /// for the clipped line.
    #[test]
    fn a_partially_clipped_cell_paragraph_publishes_the_lines_it_drew() {
        let (doc, id) = shifted_cell(3_300);
        let (map, overflow) = lay_out_reporting_overflow(&doc);
        assert!(
            overflow,
            "the second line must be clipped, or this test proves nothing"
        );
        let rows: Vec<&SegmentRow> = map.rows.iter().filter(|row| row.id == id).collect();
        assert_eq!(rows.len(), 1, "one row, for the line it drew: {rows:?}");
        assert!(rows[0].bbox.is_some(), "the first line was drawn: {rows:?}");
        let (p, c) = first_table_at(&doc);
        let Control::Table(table) = &doc.sections[0].paragraphs[p].controls[c] else {
            unreachable!("first_table_at found it")
        };
        let first_line = table.cells[0].paragraphs[1].line_segs[0].text_start;
        assert_eq!(
            rows[0].chars,
            Some(CharRange {
                start: first_line,
                end: first_line + 2,
            }),
            "the range covers the first line only"
        );
        assert_joins(&doc, "a partially clipped cell paragraph");
    }

    /// An empty paragraph just after a list draws nothing and has no envelope segment: the
    /// blank line emitted at its position closes the list block, and is not its content.
    #[test]
    fn an_empty_paragraph_after_a_list_joins_the_envelope() {
        let mut doc = hwp_convert::from_markdown("- 항목\n\n뒤 문단\n");
        let para_shape = doc.sections[0].paragraphs[1].para_shape;
        doc.sections[0].paragraphs.insert(
            1,
            Paragraph {
                para_shape,
                ..Default::default()
            },
        );
        assert_joins(&doc, "an empty paragraph after a list");
    }

    // --- drawing-object text (#350) ---------------------------------------------------------

    /// A body document whose last paragraph is a plain text template for the ones built below.
    fn prose() -> Document {
        hwp_convert::from_markdown("첫 문단.\n\n둘째 문단.\n")
    }

    /// A paragraph of `text` shaped like `template`, with no controls and no cached lines.
    fn text_like(template: &Paragraph, text: &str) -> Paragraph {
        Paragraph {
            chars: text.chars().map(HwpChar::Text).collect(),
            controls: Vec::new(),
            line_segs: Vec::new(),
            ..template.clone()
        }
    }

    fn lists(paragraphs: Vec<Vec<Paragraph>>) -> Vec<hwp_model::ParagraphList> {
        paragraphs
            .into_iter()
            .map(|paragraphs| hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs,
            })
            .collect()
    }

    /// An HWP5 text box: a floating `gso ` whose 20-byte geometry header places it.
    fn text_box(text: Vec<Vec<Paragraph>>) -> Control {
        let mut control = bookmark_control();
        control.ctrl_id = *b"gso ";
        for field in [0i32, 1_000, 1_000, 20_000, 10_000] {
            control.data.extend_from_slice(&field.to_le_bytes());
        }
        control.paragraph_lists = lists(text);
        Control::Generic(control)
    }

    /// An HWPX shape carrying text: the arm that lays text inside the first shape's box.
    fn shape_with_text(text: Vec<Vec<Paragraph>>) -> Control {
        let Control::Generic(mut control) = drawing(true) else {
            unreachable!("drawing builds a generic control")
        };
        control.ctrl_id = *b"rect";
        control.paragraph_lists = lists(text);
        Control::Generic(control)
    }

    /// `doc` with a paragraph of "앞" holding `control` appended to the body; its index.
    fn host(doc: &mut Document, control: Control) -> usize {
        let template = doc.sections[0].paragraphs.last().expect("a body").clone();
        let mut para = text_like(&template, "앞");
        attach(&mut para, hwp_model::paragraph::ctrl_char::OBJECT, control);
        doc.sections[0].paragraphs.push(para);
        doc.sections[0].paragraphs.len() - 1
    }

    /// The ids of the `para` rows whose path is `[.., control, n]` under `prefix`.
    fn rows_under<'m>(map: &'m SegmentMap, prefix: &str) -> Vec<&'m SegmentRow> {
        map.rows
            .iter()
            .filter(|row| {
                row.kind == kind::PARA
                    && row
                        .id
                        .split('.')
                        .skip(1)
                        .collect::<Vec<_>>()
                        .join(".")
                        .starts_with(prefix)
            })
            .collect()
    }

    /// The text of a text box, of an HWPX shape, and of a text box inside a cell has rows,
    /// under the paths the envelope gives them.
    #[test]
    fn drawing_object_text_joins_the_envelope_both_ways() {
        let template = prose().sections[0].paragraphs[1].clone();
        let text = || {
            vec![vec![
                text_like(&template, "가나"),
                text_like(&template, "다라"),
            ]]
        };

        for (what, control) in [
            ("a text box", text_box(text())),
            ("an HWPX shape with text", shape_with_text(text())),
        ] {
            let mut doc = prose();
            let at = host(&mut doc, control);
            let (_, map) = lay_out(&doc);
            let rows = rows_under(&map, &format!("0.{at}.0."));
            assert_eq!(
                rows.len(),
                2,
                "{what}: one row per paragraph: {:?}",
                map.rows
            );
            assert!(
                rows.iter().all(|row| depth(&row.id) == 3),
                "{what}: {rows:?}"
            );
            assert_joins(&doc, what);
        }

        let mut doc = table_markdown();
        let mut para = text_like(&template, "");
        attach(
            &mut para,
            hwp_model::paragraph::ctrl_char::OBJECT,
            text_box(text()),
        );
        first_table(&mut doc).cells[0].paragraphs.push(para);
        let (_, map) = lay_out(&doc);
        assert!(
            map.rows
                .iter()
                .any(|row| row.kind == kind::PARA && depth(&row.id) == 6),
            "a text box in a cell: [para, table, cell, cell paragraph, control, n]"
        );
        assert_joins(&doc, "a text box in a cell");
    }

    /// Hancom continues a linked text box in a new column where a paragraph's cached `v_pos`
    /// restarts. Each column is laid out on its own, but the paragraphs are numbered across the
    /// whole box, so the second column's first paragraph is `n = 2`, not 0.
    #[test]
    fn a_column_split_text_box_numbers_its_paragraphs_across_columns() {
        let template = prose().sections[0].paragraphs[1].clone();
        let cached = |text: &str, v_pos: i32| {
            let mut para = text_like(&template, text);
            para.line_segs = vec![hwp_model::paragraph::LineSeg {
                text_start: 0,
                v_pos,
                line_height: 1_000,
                text_height: 1_000,
                baseline_gap: 850,
                line_spacing: 0,
                col_start: 0,
                seg_width: 18_000,
                flags: 0,
            }];
            para
        };
        let mut doc = prose();
        let at = host(
            &mut doc,
            text_box(vec![vec![
                cached("가", 0),
                cached("나", 1_000),
                cached("다", 0), // v_pos restarts: a second column
                cached("라", 1_000),
            ]]),
        );
        let (_, map) = lay_out(&doc);
        for n in 0..4 {
            assert_eq!(
                rows_under(&map, &format!("0.{at}.0.{n}")).len(),
                1,
                "paragraph {n} has one row: {:?}",
                map.rows
            );
        }
        assert_joins(&doc, "a column-split text box");
    }

    /// An HWPX container laying each list out in its own box still numbers the paragraphs
    /// across all of its lists.
    #[test]
    fn a_containers_lists_are_numbered_across_all_of_them() {
        let template = prose().sections[0].paragraphs[1].clone();
        let mut control = bookmark_control();
        control.ctrl_id = *b"cont";
        control.paragraph_lists = lists(vec![
            vec![text_like(&template, "가"), text_like(&template, "나")],
            vec![text_like(&template, "다")],
        ]);
        control.container_box = Some(hwp_model::ContainerBox {
            x: 1_000,
            y: 1_000,
            w: 20_000,
            h: 10_000,
            anchored: false,
            skipped_objects: 0,
            text_boxes: vec![Some([0, 0, 10_000, 5_000]), Some([0, 5_000, 10_000, 5_000])],
            text_owners: Vec::new(),
            authored: false,
            description: None,
        });
        let mut doc = prose();
        let at = host(&mut doc, Control::Generic(control));
        let (_, map) = lay_out(&doc);
        assert_eq!(
            rows_under(&map, &format!("0.{at}.0.2")).len(),
            1,
            "the second list's first paragraph is n = 2: {:?}",
            map.rows
        );
        assert_joins(&doc, "a container with two lists");
    }

    /// A table and a bookmark in a text box nest under the text box paragraph that holds them.
    #[test]
    fn a_table_and_a_bookmark_in_a_text_box_have_rows() {
        let template = prose().sections[0].paragraphs[1].clone();
        let mut inner = text_like(&template, "가");
        attach(
            &mut inner,
            hwp_model::paragraph::ctrl_char::OBJECT,
            Control::Table(first_table(&mut table_markdown()).clone()),
        );
        attach(
            &mut inner,
            hwp_model::paragraph::ctrl_char::BOOKMARK,
            Control::Generic(bookmark_control()),
        );
        let mut doc = prose();
        host(&mut doc, text_box(vec![vec![inner]]));
        let (_, map) = lay_out(&doc);
        for (kind, at) in [
            (kind::TABLE, 4),    // [para, control, n, control]
            (kind::CELL, 5),     // ... cell
            (kind::PARA, 6),     // ... cell paragraph
            (kind::BOOKMARK, 4), // [para, control, n, control]
        ] {
            assert!(
                map.rows
                    .iter()
                    .any(|row| row.kind == kind && depth(&row.id) == at),
                "no {kind} row at depth {at}: {:?}",
                map.rows
            );
        }
        assert_joins(&doc, "a table and a bookmark in a text box");
    }

    /// A table in a text box paragraph flushes the envelope's output, so that paragraph is a
    /// point there; its row still joins.
    #[test]
    fn a_block_interrupted_drawing_paragraph_joins_the_envelope() {
        let template = prose().sections[0].paragraphs[1].clone();
        let mut inner = text_like(&template, "전");
        attach(
            &mut inner,
            hwp_model::paragraph::ctrl_char::OBJECT,
            Control::Table(first_table(&mut table_markdown()).clone()),
        );
        inner
            .chars
            .extend("표 뒤에 오는 긴 문장".chars().map(HwpChar::Text));
        let mut doc = prose();
        host(&mut doc, text_box(vec![vec![inner]]));
        assert_joins(&doc, "a block-interrupted text box paragraph");
    }

    /// A text-less HWPX shape is drawn but shapes no text, in the body and in a text box; both
    /// paragraphs have a row and a point segment to join it to.
    #[test]
    fn a_textless_hwpx_shape_joins_in_the_body_and_in_a_text_box() {
        let template = prose().sections[0].paragraphs[1].clone();
        let shape_alone = || {
            let mut para = text_like(&template, "");
            let Control::Generic(mut control) = drawing(true) else {
                unreachable!("drawing builds a generic control")
            };
            control.ctrl_id = *b"rect";
            attach(
                &mut para,
                hwp_model::paragraph::ctrl_char::OBJECT,
                Control::Generic(control),
            );
            para
        };
        let mut doc = prose();
        doc.sections[0].paragraphs.push(shape_alone());
        host(&mut doc, text_box(vec![vec![shape_alone()]]));
        assert_joins(&doc, "a text-less HWPX shape");
    }

    /// A chart is drawn but emits no markdown, so a paragraph holding only a chart has a row and
    /// a point segment to join it to (#1010). The row has a box when the chart is drawn, which takes
    /// valid data (#1039).
    #[test]
    fn a_chart_alone_joins() {
        chart_alone_joins(None);
        chart_alone_joins(Some(std::sync::Arc::new(
            serde_json::from_value(serde_json::json!({
                "kind": "column",
                "categories": ["A", "B"],
                "series": [{ "name": "A", "values": [2.0, 6.0] }],
            }))
            .unwrap(),
        )));
    }

    fn chart_alone_joins(data: Option<std::sync::Arc<hwp_model::ChartData>>) {
        let drawn = data.is_some();
        let mut doc = prose();
        let mut para = text_like(&doc.sections[0].paragraphs[1], "");
        let Control::Generic(mut control) = drawing(true) else {
            unreachable!("drawing builds a generic control")
        };
        control.ctrl_id = *b"chrt";
        control.gso_shapes.clear();
        control.chart = Some(Box::new(hwp_model::Chart {
            description: None,
            placement: hwp_model::GsoPlacement {
                treat_as_char: true,
                width: 15000,
                height: 9000,
                ..Default::default()
            },
            part_id: None,
            data,
            reversed_categories: false,
        }));
        attach(
            &mut para,
            hwp_model::paragraph::ctrl_char::OBJECT,
            Control::Generic(control),
        );
        assert!(always_has_para_segment(&para));
        doc.sections[0].paragraphs.push(para);
        assert_joins(&doc, "a chart alone");

        let (_, segments) =
            hwp_convert::to_markdown_with_segments_v2(&doc, &Default::default()).expect("no IO");
        let points: Vec<_> = segments
            .iter()
            .filter(|s| s.kind == hwp_convert::SegmentKind::Para && s.start == s.end)
            .collect();
        let [point] = points.as_slice() else {
            panic!("one point segment: {points:?}");
        };
        let (_, map) = lay_out(&doc);
        let rows: Vec<_> = map.rows.iter().filter(|row| row.id == point.id).collect();
        let [row] = rows.as_slice() else {
            panic!("one row: {rows:?}");
        };
        let Some(bbox) = row.bbox else {
            assert!(!drawn, "a drawn chart has a box");
            return;
        };
        assert!(drawn, "a chart without data is not drawn");
        // The stored size is 150 x 90 pt, and the bars are drawn inside it.
        assert!(
            bbox.x1 - bbox.x0 > 100.0 && bbox.y1 - bbox.y0 > 60.0,
            "{bbox:?}"
        );
    }

    /// Text the renderer never lays out - a text box whose geometry header is too short to
    /// place it, or an object kind no arm draws - still has one unmeasured row per paragraph,
    /// its table included, so the join stays total. The object carries two lists, so the
    /// numbering must run across them: the second list's paragraph is `n = 2`, not 0.
    #[test]
    fn drawing_text_the_renderer_skips_still_has_rows() {
        let template = prose().sections[0].paragraphs[1].clone();
        let text = || {
            let mut with_table = text_like(&template, "나");
            attach(
                &mut with_table,
                hwp_model::paragraph::ctrl_char::OBJECT,
                Control::Table(first_table(&mut table_markdown()).clone()),
            );
            vec![
                vec![text_like(&template, "가"), with_table],
                vec![text_like(&template, "다")],
            ]
        };
        let Control::Generic(mut short) = text_box(text()) else {
            unreachable!("text_box builds a generic control")
        };
        short.data.truncate(10);
        let mut unknown = bookmark_control();
        unknown.ctrl_id = *b"conn";
        unknown.paragraph_lists = lists(text());
        for (what, control) in [
            ("a text box that cannot be placed", short),
            ("an object kind no arm draws", unknown),
        ] {
            let mut doc = prose();
            let at = host(&mut doc, Control::Generic(control));
            let (_, map) = lay_out(&doc);
            let rows = rows_under(&map, &format!("0.{at}.0."));
            assert!(
                rows.iter().any(|row| depth(&row.id) == 3)
                    && rows.iter().all(|row| row.bbox.is_none()),
                "{what}: unmeasured rows under the object: {:?}",
                map.rows
            );
            assert_eq!(
                rows_under(&map, &format!("0.{at}.0.2")).len(),
                1,
                "{what}: the second list's paragraph is numbered on from the first list: {:?}",
                map.rows
            );
            assert_joins(&doc, what);
        }
    }

    /// The paragraph holding a text box claims its own characters only: the text box's glyphs
    /// belong to the text box paragraphs' rows, whose offsets index a different string.
    #[test]
    fn the_paragraph_holding_a_text_box_claims_none_of_its_characters() {
        let template = prose().sections[0].paragraphs[1].clone();
        let mut doc = prose();
        let at = host(
            &mut doc,
            text_box(vec![vec![text_like(&template, "가나다라마바사")]]),
        );
        let (_, map) = lay_out(&doc);
        let inner = rows_under(&map, &format!("0.{at}.0.0"));
        assert!(
            inner.iter().any(|row| row.chars.is_some()),
            "the text box paragraph must draw text, or this test proves nothing: {inner:?}"
        );
        let own = map
            .rows
            .iter()
            .find(|row| {
                row.kind == kind::PARA && depth(&row.id) == 1 && row.id.ends_with(&format!(".{at}"))
            })
            .expect("the host paragraph's row");
        assert_eq!(
            own.chars,
            Some(CharRange { start: 0, end: 1 }),
            "the host shaped \"앞\" and nothing else: {own:?}"
        );
    }

    /// `keep_rows` keeps an unmeasured row for a segmented paragraph only when the paragraph has
    /// no measured row anywhere: a cell paragraph drawn in one fragment and replayed as nothing
    /// in the next - every continuation line clipped - publishes the fragment it drew, alone.
    #[test]
    fn a_paragraph_measured_in_one_fragment_keeps_no_empty_row_from_another() {
        let para = text_like(&prose().sections[0].paragraphs[1], "가나");
        let mut rec = SegmentRecorder::new();
        let mut first = page_with(0);
        rec.begin_paragraph(0, 0, &para, &first);
        first.items.push(glyphs(0, "가나"));
        rec.end_segment(&first);
        rec.page_pushed();
        let second = page_with(0);
        rec.begin_paragraph(0, 0, &para, &second);
        rec.end_segment(&second);
        rec.resolve(&[first, second]);
        let map = rec.finish();
        assert_eq!(
            map.rows.len(),
            1,
            "the drawn fragment alone: {:?}",
            map.rows
        );
        assert_eq!(map.rows[0].page, 0);
        assert!(map.rows[0].chars.is_some());
    }

    /// #1001: a bookmark that went to the new page with its line is a span of that page, for the
    /// lookups of the page too.
    #[test]
    fn a_bookmark_that_moved_is_among_the_spans_of_its_new_page() {
        let mut para = text_like(&prose().sections[0].paragraphs[1], "가나");
        let control = bookmark_control();
        para.controls.push(Control::Generic(control.clone()));
        para.chars.insert(
            0,
            HwpChar::ExtCtrl {
                code: hwp_model::ctrl_char::BOOKMARK,
                ctrl_id: *b"bokm",
                payload: vec![0; 12],
                ctrl_index: Some(para.controls.len() as u32 - 1),
            },
        );
        let mut rec = SegmentRecorder::new();
        rec.begin_paragraph(0, 0, &para, &page_with(0));
        let owner = rec.current_owner();
        rec.bookmark(para.controls.len() - 1, &control, &para);
        rec.page_pushed();
        assert_eq!(rec.page_spans_from(), rec.spans.len());
        rec.line_moved(owner, 0, &page_with(0));
        assert_eq!(rec.page_spans_from(), rec.spans.len() - 1);
        assert_eq!(rec.spans[rec.page_spans_from()].kind, kind::BOOKMARK);
    }

    /// Recording is opt-in: an ordinary render records nothing at all.
    #[test]
    fn a_plain_layout_records_no_rows() {
        let doc = bordered("본문.\n");
        let mut store = FontStore::new();
        let mut warnings = RenderIssueAccumulator::new();
        let list = crate::layout::layout_document(&doc, &mut store, &mut warnings);
        assert!(!list.pages.is_empty());
        let (_, map) = lay_out(&doc);
        assert!(
            !map.rows.is_empty(),
            "the recording entry point does record"
        );
    }
}
