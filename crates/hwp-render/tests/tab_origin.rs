//! Tab stops are measured from the column's left edge (#898).
//!
//! Hangul measures a tab stop position from the left edge of the text column - in a table cell,
//! the left edge of the cell content after the cell margin. A paragraph's left margin and its
//! first-line or hanging indent do not move the stop. The six body and three cell cases below are
//! the measured probe of #898 (`fixtures/hwpx/gt882-tab-layout-probe.hwpx`, local only); their
//! expected positions are the Hangul measurements in that issue, in points.
//!
//! Positions are read from the display list (`Item::Glyphs.x`), which is the layout's own pen
//! position, and every expectation is an offset from another run placed by the same layout, so no
//! installed typeface or glyph advance is assumed; the system font store is opened only so the
//! runs are shaped at all. Each case runs twice: a paragraph without a line cache and one with a
//! synthesized cache take different paths through `layout.rs`, and both must agree.
//!
//! A tab definition with `autoTabLeft` set (P03) gives a hanging-indent paragraph a stop where its
//! body starts: `margin_left - indent` = 160 pt here.
//!
//! That stop is not declared by the definition, so it exists only on the measured line: a second
//! line, a centred or right-aligned paragraph and a paragraph with a right margin start on their
//! own origin, never reach it, and keep the default grid. A caption is not a cell and keeps the
//! line-start origin too.
//!
//! Being measured is not the same as sitting away from the column edge. P06 and its cell twin C12
//! are hanging paragraphs with no left margin: their measured first line starts on the edge, so
//! their inset is zero while their automatic stop still sits 60 pt from it. A line like that keeps
//! the stop, and the layout's notion of "measured" is carried separately from the inset distance.
//!
//! The second half pins what #898 does not measure: a tab on a paragraph's second line, a centred
//! or right-aligned paragraph, the default grid, the automatic right tab, a stop combined with a
//! right margin, and a right stop. Those keep the stop measured from the line start, the origin
//! every tab had before the issue, so the tab's distance from its own line's first run is the stop
//! position itself - 40 pt further right than the column-edge origin would put it.
//!
//! The last two cases pin the frame the layout pass caches a tab's gap in when the segment after it
//! has a reserved width of its own (#902). They compare the stored gap with the same paragraph
//! placed without a left margin, so nothing in them depends on a typeface or on the issue's
//! measured values.
//!
//! The closing section carries an indent into that line-start origin. A paragraph without a line
//! cache hands the wrap the rest line's start plus the first-line indent separately, so its `x0`
//! is not the first line's start; a RIGHT stop and the default grid, which keep the line-start
//! origin, must still be measured from the line's own start, as the cached path and the line-cache
//! synthesis measure them.
//!
//! A cell whose paragraphs all lack a line cache is not that case: `layout_box_para_iter`
//! synthesizes its lines (`synthesize_uncached`), so its paragraphs are placed from a cache. The
//! cacheless cell placement is only reached by a cell that mixes a cached paragraph with an
//! uncached one, and that mixed cell is the closing section's cell rows.
//!
//! The last section compares the two placements inside one cell: a cached paragraph whose saved
//! line overflows is re-wrapped (`cell_equation_cache`), and an identical paragraph after it keeps
//! its cache. The re-wrap must break its lines where the cached draw of the same content does.
//!
//! The closing case draws a paragraph whose one saved line holds a forced break inside it. The
//! line after that break keeps its own origin, so the same declared stop lands 160 pt from the
//! measured first line's start and 200 pt from the next one; `layout.rs`'s
//! `items_width_clears_the_line_inset_at_a_forced_break` pins the estimate to the same frames.

use hwp_model::{
    BinRef, Caption, CaptionDirection, CaptionSide, CharShapeId, Control, Document, GenericControl,
    HwpChar, HwpUnit, ParaShapeId, Paragraph, ParagraphList, Picture, TabDef, TabItem, ctrl_char,
};
use hwp_render::{
    FontStore, RenderIssueAccumulator,
    display::{DisplayList, Item},
    layout::layout_document,
    lineseg::synthesize_linesegs,
};

/// A paragraph's left margin and indent are stored at twice the HWPX unit, so one point is 200.
fn geometry(pt: i32) -> i32 {
    pt * 200
}

/// A tab stop position is HWPUNIT: one point is 100.
fn stop(pt: i32, kind: u8) -> TabItem {
    TabItem {
        pos: pt * 100,
        kind,
        fill: 0,
    }
}

/// Half a point is 0.18 mm, tighter than the issue's 0.5 mm acceptance, and far below the 20 pt
/// that the smallest of the four current errors (C10) shifts the pen.
const TOLERANCE_PT: f32 = 0.5;

fn tabbed(shape: ParaShapeId, parts: &[&str]) -> Paragraph {
    let mut chars = Vec::new();
    for part in parts {
        if *part == "\t" {
            chars.push(HwpChar::InlineCtrl {
                code: ctrl_char::TAB,
                payload: vec![0; 12],
            });
        } else if *part == "\n" {
            chars.push(HwpChar::CharCtrl(ctrl_char::LINE_BREAK));
        } else {
            chars.extend(part.chars().map(HwpChar::Text));
        }
    }
    Paragraph {
        chars,
        char_shape_runs: vec![(0, CharShapeId(0))],
        para_shape: shape,
        ..Default::default()
    }
}

/// The probe document: body paragraphs P00-P05, then a one-column table whose cells carry the
/// three cell cases. Every run is a single letter, unique in the document, so a case is found by
/// the letter that follows its tab.
fn document() -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // P03's tab definition: no stops, `autoTabLeft` set.
        TabDef {
            attr: 1,
            items: vec![],
        },
        TabDef {
            attr: 0,
            items: vec![],
        },
        // The measured body stop, the P04 left/right pair, and the two cell stops.
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
        TabDef {
            attr: 0,
            items: vec![stop(120, 0), stop(300, 1)],
        },
        TabDef {
            attr: 0,
            items: vec![stop(120, 0)],
        },
        TabDef {
            attr: 0,
            items: vec![stop(150, 1)],
        },
    ];
    let base = {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape
    };
    let shape_for = |doc: &mut Document, margin_left: i32, indent: i32, tab: u16| {
        let mut shape = base.clone();
        shape.margin_left = geometry(margin_left);
        shape.indent = geometry(indent);
        shape.tab_def_id = tab;
        doc.header.para_shapes.push(shape);
        ParaShapeId((doc.header.para_shapes.len() - 1) as u16)
    };
    // The issue's probe values, in points (HWPUNIT / 100).
    let plain = shape_for(&mut doc, 0, 0, 3);
    let left_margin = shape_for(&mut doc, 40, 0, 3);
    let hanging = shape_for(&mut doc, 80, -80, 3);
    let automatic = shape_for(&mut doc, 80, -80, 1);
    let pair = shape_for(&mut doc, 0, 0, 4);
    let first_indent = shape_for(&mut doc, 0, 40, 3);
    // The measured line that starts on the column edge: no left margin and a hanging indent, so
    // the automatic stop is 60 pt from the edge and the first line's inset is zero.
    let zero_inset = shape_for(&mut doc, 0, -60, 1);
    let cell_stop = shape_for(&mut doc, 0, 0, 5);
    let cell_margin = shape_for(&mut doc, 20, 0, 5);
    let cell_right = shape_for(&mut doc, 0, 0, 6);
    let reference = shape_for(&mut doc, 0, 0, 0);

    let mut first = tabbed(plain, &["a", "\t", "b"]);
    first.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    let body = vec![
        first,
        tabbed(left_margin, &["c", "\t", "d"]),
        tabbed(hanging, &["e", "\t", "f"]),
        tabbed(automatic, &["g", "\t", "h"]),
        tabbed(pair, &["i", "\t", "j", "\t", "k"]),
        tabbed(first_indent, &["l", "\t", "m"]),
        tabbed(zero_inset, &["u", "\t", "v"]),
    ];

    // One cell holds every cell case, so the reference paragraph before them fixes the cell
    // content's left edge for all three.
    let cell = vec![
        tabbed(reference, &["N"]),
        tabbed(cell_stop, &["O", "\t", "P"]),
        tabbed(cell_margin, &["Q", "\t", "R"]),
        tabbed(cell_right, &["S", "\t", "T"]),
        tabbed(zero_inset, &["W", "\t", "X"]),
    ];
    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    table.cells[0].paragraphs = cell;

    let mut paragraphs = body;
    paragraphs.push(anchor);
    doc.sections[0].paragraphs = paragraphs;
    doc
}

/// The pen position and advance of the one glyph run whose text is `text`.
fn glyph(display: &DisplayList, text: &str) -> (f32, f32) {
    let mut found = display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Glyphs { x, run, .. } if run.text == text => Some((*x, run.width_pt)),
            _ => None,
        });
    let first = found
        .next()
        .unwrap_or_else(|| panic!("no glyph run {text:?}"));
    assert!(found.next().is_none(), "more than one glyph run {text:?}");
    first
}

fn check(display: &DisplayList, path: &str) {
    // P00 has no margin and no indent, so its first run sits on the column edge; the cell's
    // reference paragraph does the same on the cell content's left edge.
    let edge = glyph(display, "a").0;
    let cell = glyph(display, "N").0;
    let mut wrong: Vec<String> = Vec::new();
    let mut near = |case: &str, actual: f32, expected: f32| {
        if (actual - expected).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: {actual:.2} pt from its edge, expected {expected:.1}"
            ));
        }
    };
    let after = |text: &str| glyph(display, text).0;

    near("P00 (0/0)", after("b") - edge, 200.0);
    near("P01 (left 4000)", after("d") - edge, 200.0);
    near("P02 first line", after("e") - edge, 80.0);
    near("P02 (left 8000, indent -8000)", after("f") - edge, 200.0);
    near("P03 first line", after("g") - edge, 80.0);
    near("P03 (autoTabLeft)", after("h") - edge, 160.0);
    near("P04 left stop", after("j") - edge, 120.0);
    let (k, k_width) = glyph(display, "k");
    near("P04 right stop", k + k_width - edge, 300.0);
    near("P05 (indent 4000)", after("m") - edge, 200.0);
    near(
        "P06 first line (left 0, indent -60 pt)",
        after("u") - edge,
        0.0,
    );
    near("P06 (autoTabLeft, zero inset)", after("v") - edge, 60.0);
    near("C01 (cell margin 3000)", after("P") - cell, 120.0);
    near("C10 (cell margin 510, left 2000)", after("R") - cell, 120.0);
    let (t, t_width) = glyph(display, "T");
    near("C11 (right stop)", t + t_width - cell, 150.0);
    near(
        "C12 (cell, autoTabLeft, zero inset)",
        after("X") - cell,
        60.0,
    );

    assert!(wrong.is_empty(), "{path}: {wrong:#?}");
}

#[test]
fn tab_stops_are_measured_from_the_column_edge_without_a_line_cache() {
    let doc = document();
    let mut fonts = FontStore::new();
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check(&display, "no line cache");
}

#[test]
fn tab_stops_are_measured_from_the_column_edge_with_a_synthesized_line_cache() {
    let mut doc = document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check(&display, "synthesized line cache");
}

/// The same probe for what #898 does not measure. Every case keeps the position it had before
/// that issue - the stop is measured from the line start - so a tab's distance from its own
/// line's first run is the stop position. The column-edge origin would move it left by the
/// paragraph's 40 pt left margin.
fn base_document() -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // `autoTabRight` with no stops: this crate synthesizes nothing for it.
        TabDef {
            attr: 2,
            items: vec![],
        },
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
        TabDef {
            attr: 0,
            items: vec![stop(300, 1)],
        },
    ];
    let plain = doc.header.para_shapes[0].clone();
    // align is the para-shape alignment code: 1 left, 2 right, 3 centre.
    let shape_for =
        |doc: &mut Document, align: u32, margin_left: i32, margin_right: i32, tab: u16| {
            let mut shape = plain.clone();
            shape.attr1 = (shape.attr1 & !(7 << 2)) | (align << 2);
            shape.margin_left = geometry(margin_left);
            shape.margin_right = geometry(margin_right);
            shape.tab_def_id = tab;
            doc.header.para_shapes.push(shape);
            ParaShapeId((doc.header.para_shapes.len() - 1) as u16)
        };

    let reference = shape_for(&mut doc, 1, 0, 0, 0);
    let mut first = tabbed(reference, &["A"]);
    first.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    let body = vec![
        first,
        // A tab on the paragraph's second line. A hard break reaches the same reset that a soft
        // wrap does, and keeps the expectation free of any shaped advance.
        tabbed(
            shape_for(&mut doc, 1, 40, 0, 2),
            &["D", "\n", "E", "\t", "F"],
        ),
        tabbed(shape_for(&mut doc, 3, 40, 0, 2), &["G", "\t", "H"]),
        tabbed(shape_for(&mut doc, 2, 40, 0, 2), &["I", "\t", "J"]),
        // No explicit stop: the default grid.
        tabbed(shape_for(&mut doc, 1, 40, 0, 0), &["K", "\t", "L"]),
        tabbed(shape_for(&mut doc, 1, 40, 0, 1), &["M", "\t", "N"]),
        tabbed(shape_for(&mut doc, 1, 40, 20, 2), &["O", "\t", "P"]),
        // A right stop in a left-aligned paragraph: only a left stop is measured.
        tabbed(shape_for(&mut doc, 1, 40, 0, 3), &["Q", "\t", "R"]),
    ];
    doc.sections[0].paragraphs = body;
    doc
}

fn check_base(display: &DisplayList, path: &str) {
    let mut wrong: Vec<String> = Vec::new();
    let mut near = |case: &str, actual: f32, expected: f32| {
        if (actual - expected).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: {actual:.2} pt from its line's first run, expected {expected:.1}"
            ));
        }
    };
    // Distance between two runs of the same line.
    let gap = |first: &str, after: &str| glyph(display, after).0 - glyph(display, first).0;

    near("B01 second line", gap("E", "F"), 200.0);
    near("B02 centred", gap("G", "H"), 200.0);
    near("B03 right-aligned", gap("I", "J"), 200.0);
    near("B04 default grid", gap("K", "L"), 40.0);
    near("B05 autoTabRight", gap("M", "N"), 40.0);
    near("B06 stop with a right margin", gap("O", "P"), 200.0);
    let (r, r_width) = glyph(display, "R");
    near("B07 right stop", r + r_width - glyph(display, "Q").0, 300.0);

    assert!(wrong.is_empty(), "{path}: {wrong:#?}");
}

#[test]
fn unmeasured_tab_cases_keep_the_line_start_origin_without_a_line_cache() {
    let doc = base_document();
    let mut fonts = FontStore::new();
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_base(&display, "no line cache");
}

#[test]
fn unmeasured_tab_cases_keep_the_line_start_origin_with_a_synthesized_line_cache() {
    let mut doc = base_document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_base(&display, "synthesized line cache");
}

/// The automatic left stop exists only on the measured line, and a caption was never in the
/// measured scope. Each case below keeps the position it had before #898: the tab lands on the
/// default grid 40 pt right of its own line's first run, or on the caption's declared 200 pt stop.
fn scope_document() -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // `autoTabLeft` alone: for a hanging paragraph this synthesizes a stop at 160 pt.
        TabDef {
            attr: 1,
            items: vec![],
        },
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
    ];
    let plain = doc.header.para_shapes[0].clone();
    // align is the para-shape alignment code: 1 left, 2 right, 3 centre.
    let shape_for = |doc: &mut Document,
                     align: u32,
                     margin_left: i32,
                     indent: i32,
                     margin_right: i32,
                     tab: u16| {
        let mut shape = plain.clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (align << 2);
        shape.margin_left = geometry(margin_left);
        shape.indent = geometry(indent);
        shape.margin_right = geometry(margin_right);
        shape.tab_def_id = tab;
        doc.header.para_shapes.push(shape);
        ParaShapeId((doc.header.para_shapes.len() - 1) as u16)
    };

    let reference = shape_for(&mut doc, 1, 0, 0, 0, 0);
    let mut first = tabbed(reference, &["A"]);
    first.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    let body = vec![
        first,
        // A tab on the hanging paragraph's second line: the hard break starts an unmeasured
        // line, which is where the automatic stop does not apply.
        tabbed(
            shape_for(&mut doc, 1, 80, -80, 0, 1),
            &["B", "\n", "C", "\t", "D"],
        ),
        // Centred: the line is placed from the paragraph's own centre.
        tabbed(shape_for(&mut doc, 3, 80, -80, 0, 1), &["E", "\t", "F"]),
        // A right margin keeps the paragraph out of the measured scope.
        tabbed(shape_for(&mut doc, 1, 80, -80, 20, 1), &["G", "\t", "H"]),
    ];

    // A caption is box content but not a cell, so its 40 pt left margin never moves a stop.
    let caption = tabbed(shape_for(&mut doc, 1, 40, 0, 0, 2), &["I", "\t", "J"]);
    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 200,
        width: Some(42_000),
        last_width: 42_000,
        paragraphs: vec![caption],
    });

    let mut paragraphs = body;
    paragraphs.push(anchor);
    doc.sections[0].paragraphs = paragraphs;
    doc
}

fn check_scope(display: &DisplayList, path: &str) {
    let mut wrong: Vec<String> = Vec::new();
    let mut near = |case: &str, actual: f32, expected: f32| {
        if (actual - expected).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: {actual:.2} pt from its line's first run, expected {expected:.1}"
            ));
        }
    };
    let gap = |first: &str, after: &str| glyph(display, after).0 - glyph(display, first).0;

    near("S00 automatic stop on a second line", gap("C", "D"), 40.0);
    near(
        "S01 automatic stop in a centred paragraph",
        gap("E", "F"),
        40.0,
    );
    near(
        "S02 automatic stop with a right margin",
        gap("G", "H"),
        40.0,
    );
    near("S03 caption", gap("I", "J"), 200.0);

    assert!(wrong.is_empty(), "{path}: {wrong:#?}");
}

#[test]
fn the_automatic_stop_and_a_caption_keep_the_line_start_origin_without_a_line_cache() {
    let doc = scope_document();
    let mut fonts = FontStore::new();
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_scope(&display, "no line cache");
}

#[test]
fn the_automatic_stop_and_a_caption_keep_the_line_start_origin_with_a_synthesized_cache() {
    let mut doc = scope_document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_scope(&display, "synthesized line cache");
}

/// A tab that leads into a page-number field stores the field's reserved em instead of its drawn
/// width, so `lineseg::TabSegment` marks the segment `FromPen` and the layout pass recomputes the
/// gap from the pen it actually placed (#902). The two numbers must share one frame, and #898
/// moved that frame on a paragraph's measured first line: the line start sits `margin_left` right
/// of the column edge the stop is measured from.
///
/// The paragraph is in the body, because a table cell cannot carry this case at all. A cell's
/// render pass supplies no page number, so the field draws no glyph
/// (`layout::layout_box_para_iter`'s `page_number: None`, then `shape.rs`), and a cell's synthesis
/// is `CacheArea::Nested`, where `lineseg::tab_segments` withholds `page_number_em`, so the
/// segment never becomes `FromPen`.
///
/// The stop is a right stop 300 pt from the column edge, with a leader. A left stop cannot show a
/// pen-frame error: `tab::next_tab_at_inset` returns it as `pos_pt - inset`, so the inset moves the
/// stop along with the pen and the two cancel. A right, centre or decimal stop keeps the position
/// `cached_tab_advance` chose, which only `tab::tab_segment_offset` reduces by the segment's own
/// width - a quantity the pen's frame never enters.
///
/// So the cache is compared with the same paragraph placed without a left margin, where the line
/// start is the column edge and the two frames coincide. The same stop is chosen at the same
/// position relative to the line start, after the same pen advance, so the stored gap cannot
/// depend on the inset.
fn from_pen_document(margin_left: i32, after_break: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.properties.start_numbers[0] = 1;
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // A right stop 300 pt from the column edge, with a leader to mark the pen's move.
        TabDef {
            attr: 0,
            items: vec![TabItem {
                pos: 30_000,
                kind: 1,
                fill: 3,
            }],
        },
    ];
    let plain = doc.header.para_shapes[0].clone();
    let mut shape = plain;
    shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
    shape.margin_left = geometry(margin_left);
    shape.indent = 0;
    shape.margin_right = 0;
    shape.tab_def_id = 1;
    doc.header.para_shapes.push(shape);
    let line_shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);

    let mut line = Paragraph {
        chars: Vec::new(),
        char_shape_runs: vec![(0, CharShapeId(0))],
        para_shape: line_shape,
        ..Default::default()
    };
    if after_break {
        line.chars.push(HwpChar::Text('Z'));
        line.chars.push(HwpChar::CharCtrl(ctrl_char::LINE_BREAK));
    }
    // A page-number field before the tab makes the tab's pen depend on placement
    // (`lineseg::TabSegment::dynamic_pen`), which is what selects `FromPen` at all. The roman
    // format keeps its own glyph apart from the field on the tab's far side.
    line.controls.push(atno_control(1 << 4));
    line.controls.push(atno_control(0));
    line.chars.push(HwpChar::ExtCtrl {
        code: 18,
        ctrl_id: *b"atno",
        payload: vec![0; 12],
        ctrl_index: Some(0),
    });
    line.chars.push(HwpChar::InlineCtrl {
        code: ctrl_char::TAB,
        payload: vec![0; 12],
    });
    line.chars.push(HwpChar::ExtCtrl {
        code: 18,
        ctrl_id: *b"atno",
        payload: vec![0; 12],
        ctrl_index: Some(1),
    });

    let mut paragraphs = std::mem::take(&mut doc.sections[0].paragraphs);
    paragraphs.push(line);
    doc.sections[0].paragraphs = paragraphs;
    doc
}

/// The atno a `HwpChar::ExtCtrl` points at with `ctrl_index`. `props` holds the number's kind in
/// bits 0-3 and its format in bits 4-11 (`page_number::parse_atno`); format 0 is plain digits, the
/// one `lineseg::page_number_em` measures.
fn atno_control(props: u32) -> Control {
    let mut data = vec![0; 12];
    data[..4].copy_from_slice(&props.to_le_bytes());
    Control::Generic(GenericControl {
        ctrl_id: *b"atno",
        data,
        paragraph_lists: vec![],
        extras: vec![],
        raw_children: vec![],
        gso_shapes: vec![],
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    })
}

/// The gap the layout wrote into `para`'s tab, in HWPUNIT.
fn tab_gap(para: &Paragraph) -> u32 {
    assert!(
        !para.line_segs.is_empty(),
        "expected a synthesized line cache"
    );
    let payload = para
        .chars
        .iter()
        .find_map(|ch| match ch {
            HwpChar::InlineCtrl {
                code: ctrl_char::TAB,
                payload,
            } => Some(payload),
            _ => None,
        })
        .expect("the tab");
    u32::from_le_bytes(payload[..4].try_into().unwrap())
}

/// The gap the layout wrote into the fixture's tab, in HWPUNIT.
fn cached_gap(doc: &Document) -> u32 {
    let para = doc.sections[0]
        .paragraphs
        .iter()
        .find(|para| {
            para.chars.iter().any(|ch| {
                matches!(
                    ch,
                    HwpChar::InlineCtrl {
                        code: ctrl_char::TAB,
                        ..
                    }
                )
            })
        })
        .expect("the paragraph with the tab");
    tab_gap(para)
}

/// Every glyph run the layout placed, for a failure message.
fn dump(display: &DisplayList) -> String {
    display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Glyphs { x, run, .. } => Some(format!("{:?} at {x:.2}", run.text)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn check_from_pen(after_break: bool) {
    let mut measured = from_pen_document(40, after_break);
    // `TabPlacement::FromPen` is chosen only while the field's character shape reserves exactly
    // one em (`lineseg::page_number_em`); otherwise this case silently becomes a drawn tab and
    // pins nothing.
    let shape = &measured.header.char_shapes[0];
    assert!(
        shape.ratios[1] == 100
            && shape.spacings[1] == 0
            && shape.rel_sizes[1] == 100
            && shape.base_size > 0,
        "the field's character shape must reserve one em: ratios {} spacings {} rel_sizes {} \
         base_size {}",
        shape.ratios[1],
        shape.spacings[1],
        shape.rel_sizes[1],
        shape.base_size
    );
    let mut edge = from_pen_document(0, after_break);
    let mut fonts = FontStore::new();
    synthesize_linesegs(
        &mut measured,
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
    );
    synthesize_linesegs(&mut edge, &mut fonts, &mut RenderIssueAccumulator::new());
    let inset = cached_gap(&measured);
    let plain = cached_gap(&edge);
    assert!(
        inset == plain,
        "the 40 pt left margin moved the tab's frame: the measured line caches {inset} HWPUNIT \
         from its pen, the same paragraph starting on the column edge caches {plain}. measured: \
         {} | column edge: {}",
        dump(&layout_document(
            &measured,
            &mut fonts,
            &mut RenderIssueAccumulator::new()
        )),
        dump(&layout_document(
            &edge,
            &mut fonts,
            &mut RenderIssueAccumulator::new()
        )),
    );
}

/// The measured first line's pen is the line start, not the column edge, and the gap is stored in
/// that same frame. Recording the pen from the column edge instead makes this line's gap 40 pt
/// short (4000 HWPUNIT) while the paragraph starting on the edge stays right, which is the failure
/// this pin reports.
#[test]
fn a_from_pen_tab_keeps_one_frame_on_a_measured_line() {
    check_from_pen(false);
}

/// The control: behind a hard break the tab sits on a later line, where #898 measures from the
/// line start anyway, so the two frames coincide and the inset never enters the gap. It passes
/// before and after the fix, on the same paragraph as the pin above.
#[test]
fn a_from_pen_tab_keeps_one_frame_on_a_later_line() {
    check_from_pen(true);
}

/// A hanging paragraph with `margin_left` points of left margin and a -60 pt indent, so its first
/// line is measured and its automatic stop sits `margin_left + 60` pt from the column edge. At
/// `margin_left` 0 the first line starts on the edge and the inset is zero; at 60 the line starts
/// 60 pt in and the stop sits 60 pt from that start either way.
fn zero_inset_document(margin_left: i32) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![TabDef {
        attr: 1, // autoTabLeft, no declared stops
        items: vec![],
    }];
    let mut shape = doc.header.para_shapes[0].clone();
    shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
    shape.margin_left = geometry(margin_left);
    shape.indent = geometry(-60);
    shape.margin_right = 0;
    shape.tab_def_id = 0;
    doc.header.para_shapes.push(shape);
    let line_shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);

    let mut line = tabbed(line_shape, &["U", "\t", "V"]);
    line.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    doc.sections[0].paragraphs = vec![line];
    doc
}

/// The HWP5 line synthesis stores a tab's gap from its line's start. Both paragraphs above tab to
/// an automatic stop 60 pt from their own line start, so both must cache the same gap: the
/// zero-inset one because its measured line still reaches the stop, the shifted one because its
/// line start moved with it. A synthesiser that reads "inset 0" as "not measured" drops the stop
/// on the first line and caches the 40 pt grid instead, 20 pt short of the other.
#[test]
fn a_zero_inset_measured_line_keeps_the_automatic_stop_in_synthesis() {
    let mut edge = zero_inset_document(0);
    let mut shifted = zero_inset_document(60);
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut edge, &mut fonts, &mut RenderIssueAccumulator::new());
    synthesize_linesegs(&mut shifted, &mut fonts, &mut RenderIssueAccumulator::new());
    let zero = cached_gap(&edge);
    let inset = cached_gap(&shifted);
    assert!(
        zero == inset,
        "the zero-inset measured line caches {zero} HWPUNIT from its line start, the same \
         paragraph with a 60 pt left margin caches {inset}: the automatic stop 60 pt from the \
         column edge was dropped for the 40 pt grid"
    );
}

/// One tabbed paragraph in a measured list (the body, a table cell) and in every list #898 leaves
/// unmeasured that `lineseg::synthesize_paragraph` is reached from: a table caption, a picture
/// caption, a drawing object's own caption, its text list (a text box or other generic list), a
/// footnote, a header and a footer.
///
/// The renderer decides the origin by the list the paragraph sits in, not by the paragraph shape:
/// `layout::layout_box_para_iter` measures a tab stop from the cell content's left edge only for
/// `BoxTextKind::Cell`, and the body walk measures for the body. A caption, a text box, a generic
/// list, a note, a header and a footer draw their tab from the line start. The cache the synthesis
/// writes has to agree, so that a conversion does not store an advance the renderer never draws.
#[derive(Clone, Copy, Debug)]
enum List {
    Body,
    Cell,
    Caption,
    PictureCaption,
    GenericCaption,
    TextBox,
    Header,
    Footer,
    Note,
}

impl List {
    /// Whether the renderer measures this list's tab stops from the container's left edge.
    fn measured(self) -> bool {
        matches!(self, List::Body | List::Cell)
    }

    fn label(self) -> &'static str {
        match self {
            List::Body => "body",
            List::Cell => "table cell",
            List::Caption => "table caption",
            List::PictureCaption => "picture caption",
            List::GenericCaption => "object caption",
            List::TextBox => "text box",
            List::Header => "header",
            List::Footer => "footer",
            List::Note => "footnote",
        }
    }
}

/// The tabbed paragraph in `list`, tabbing to a declared LEFT stop 200 pt from the line start,
/// with `margin_left` points of left margin. The paragraph is left-aligned and has no right
/// margin, so the paragraph shape alone says "measured": only the list decides the rest.
fn stored_gap_document(list: List, margin_left: i32) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
    ];
    let base = {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape
    };
    let mut reference_shape = base.clone();
    reference_shape.tab_def_id = 0;
    doc.header.para_shapes.push(reference_shape);
    let reference = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    let mut line_shape = base;
    line_shape.margin_left = geometry(margin_left);
    line_shape.indent = 0;
    line_shape.margin_right = 0;
    line_shape.tab_def_id = 1;
    doc.header.para_shapes.push(line_shape);
    let line_shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    let line = tabbed(line_shape, &["u", "\t", "v"]);

    if let List::Body = list {
        let mut line = line;
        line.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
        doc.sections[0].paragraphs = vec![line];
        return doc;
    }

    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    match list {
        List::Cell => table.cells[0].paragraphs = vec![line],
        List::Caption => {
            table.caption = Some(Caption {
                side: CaptionSide::Bottom,
                direction: CaptionDirection::Horizontal,
                gap: 200,
                width: Some(42_000),
                last_width: 42_000,
                paragraphs: vec![line],
            })
        }
        List::PictureCaption => {
            anchor.controls.push(Control::Picture(Picture {
                instance_id: None,
                common_data: Vec::new(),
                width: HwpUnit(42_000),
                height: HwpUnit(2_000),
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
                    direction: CaptionDirection::Horizontal,
                    gap: 200,
                    width: Some(42_000),
                    last_width: 42_000,
                    paragraphs: vec![line],
                }),
                // No picture is drawn or written; only its caption cache is synthesized.
                bin_ref: BinRef::ItemRef("synthetic-unrendered-picture".to_string()),
                extras: vec![],
            }));
        }
        // A drawing object's text list is a `gso ` generic control; a note, a header and a footer
        // are the same shape under their own control ids. The same control carries its own
        // caption (`g.caption`), which is the last unmeasured arm of `lineseg::fill_nested`.
        List::TextBox | List::Header | List::Footer | List::Note | List::GenericCaption => {
            let ctrl_id = match list {
                List::TextBox => *b"gso ",
                List::Header => *b"head",
                List::Footer => *b"foot",
                List::Note => *b"fn  ",
                List::GenericCaption => *b"gso ",
                _ => unreachable!(),
            };
            let paragraph_lists = match list {
                List::GenericCaption => Vec::new(),
                _ => vec![ParagraphList {
                    header_data: vec![],
                    paragraphs: vec![line.clone()],
                }],
            };
            anchor.controls.push(Control::Generic(GenericControl {
                ctrl_id,
                data: vec![0; 36],
                paragraph_lists,
                extras: vec![],
                raw_children: vec![],
                gso_shapes: vec![],
                equation: None,
                column_def: None,
                caption: match list {
                    List::GenericCaption => Some(Caption {
                        side: CaptionSide::Bottom,
                        direction: CaptionDirection::Horizontal,
                        gap: 200,
                        width: Some(42_000),
                        last_width: 42_000,
                        paragraphs: vec![line],
                    }),
                    _ => None,
                },
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }));
        }
        List::Body => unreachable!(),
    }
    doc.sections[0].paragraphs = vec![anchor];
    doc
}

/// The tabbed paragraph `stored_gap_document` placed in `list`.
fn stored_paragraph(doc: &Document, list: List) -> &Paragraph {
    let anchor = &doc.sections[0].paragraphs[0];
    let table = || {
        anchor
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
            .expect("the markdown table control")
    };
    match list {
        List::Body => anchor,
        List::Cell => &table().cells[0].paragraphs[0],
        List::Caption => &table().caption.as_ref().expect("the caption").paragraphs[0],
        List::PictureCaption => anchor
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Picture(picture) => picture.caption.as_ref(),
                _ => None,
            })
            .expect("the picture caption")
            .paragraphs
            .first()
            .expect("the picture caption paragraph"),
        List::GenericCaption => anchor
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Generic(g) => g.caption.as_ref(),
                _ => None,
            })
            .expect("the object caption")
            .paragraphs
            .first()
            .expect("the object caption paragraph"),
        List::TextBox | List::Header | List::Footer | List::Note => anchor
            .controls
            .iter()
            .find_map(|control| match control {
                Control::Generic(g) => g.paragraph_lists.first(),
                _ => None,
            })
            .map(|list| &list.paragraphs[0])
            .expect("the generic paragraph list"),
    }
}

/// `margin_left` points of left margin must not move a tab stop the renderer measures from the
/// line start, and must move one it measures from the column edge by exactly those points. Both
/// paragraphs tab to the same declared LEFT stop 200 pt from the line start, so a measured list
/// stores the gap 40 pt (4000 HWPUNIT) short of the other.
fn check_stored_gap(list: List) {
    let mut inset = stored_gap_document(list, 40);
    let mut edge = stored_gap_document(list, 0);
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut inset, &mut fonts, &mut RenderIssueAccumulator::new());
    synthesize_linesegs(&mut edge, &mut fonts, &mut RenderIssueAccumulator::new());
    let inset_gap = tab_gap(stored_paragraph(&inset, list));
    let edge_gap = tab_gap(stored_paragraph(&edge, list));
    if list.measured() {
        assert_eq!(
            edge_gap.checked_sub(inset_gap),
            Some(4_000),
            "the {} caches {inset_gap} HWPUNIT from its line start with a 40 pt left margin and \
             {edge_gap} without one; a measured list must lose exactly the margin",
            list.label()
        );
    } else {
        assert_eq!(
            inset_gap,
            edge_gap,
            "the {} caches {inset_gap} HWPUNIT from its line start with a 40 pt left margin and \
             {edge_gap} without one; an unmeasured list measures its stop from the line start, so \
             the margin must not move it",
            list.label()
        );
    }
}

#[test]
fn the_body_measures_its_tab_from_the_column_edge_in_synthesis() {
    check_stored_gap(List::Body);
}

#[test]
fn a_table_cell_measures_its_tab_from_the_column_edge_in_synthesis() {
    check_stored_gap(List::Cell);
}

#[test]
fn a_table_caption_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::Caption);
}

#[test]
fn a_picture_caption_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::PictureCaption);
}

#[test]
fn an_object_caption_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::GenericCaption);
}

#[test]
fn a_text_box_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::TextBox);
}

#[test]
fn a_note_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::Note);
}

#[test]
fn a_header_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::Header);
}

#[test]
fn a_footer_measures_its_tab_from_the_line_start_in_synthesis() {
    check_stored_gap(List::Footer);
}

/// A caption whose tab definition carries `autoTabLeft` and whose paragraph has a hanging indent.
/// The automatic stop sits where the paragraph's body starts, `margin_left - indent` = 160 pt from
/// the column edge, and it belongs to the measured first line only (`tab::next_tab_at_inset` skips
/// an `auto` stop when the line keeps its own origin). A caption is not measured, so the caption
/// must land on the default grid exactly as it does under a definition without the automatic tab.
fn automatic_stop_caption_document(auto_left: bool, margin_left: i32, indent: i32) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // `autoTabLeft` alone: for a hanging paragraph this synthesizes a stop 160 pt out.
        TabDef {
            attr: 1,
            items: vec![],
        },
    ];
    let base = {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape
    };
    let mut reference_shape = base.clone();
    reference_shape.tab_def_id = 0;
    doc.header.para_shapes.push(reference_shape);
    let reference = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    let mut line_shape = base;
    line_shape.margin_left = geometry(margin_left);
    line_shape.indent = geometry(indent);
    line_shape.margin_right = 0;
    line_shape.tab_def_id = if auto_left { 1 } else { 0 };
    doc.header.para_shapes.push(line_shape);
    let line_shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    let line = tabbed(line_shape, &["I", "\t", "J"]);

    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 200,
        width: Some(42_000),
        last_width: 42_000,
        paragraphs: vec![line],
    });
    doc.sections[0].paragraphs = vec![anchor];
    doc
}

fn table_caption(doc: &Document) -> &Caption {
    doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Table(table) => table.caption.as_ref(),
            _ => None,
        })
        .expect("the caption")
}

/// The automatic stop is not declared by the definition, so it exists only on the measured line.
/// A hanging caption under `autoTabLeft` keeps the default grid, and its cache must hold the same
/// gap as the same caption under a definition with no automatic tab: reading the stop on the
/// caption would cache the 160 pt stop instead, 40 pt past the grid this case lands on.
#[test]
fn a_hanging_caption_does_not_gain_the_automatic_stop_in_synthesis() {
    let mut automatic = automatic_stop_caption_document(true, 80, -80);
    let mut plain = automatic_stop_caption_document(false, 80, -80);
    let mut fonts = FontStore::new();
    synthesize_linesegs(
        &mut automatic,
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
    );
    synthesize_linesegs(&mut plain, &mut fonts, &mut RenderIssueAccumulator::new());
    let with_auto = tab_gap(&table_caption(&automatic).paragraphs[0]);
    let without = tab_gap(&table_caption(&plain).paragraphs[0]);
    assert_eq!(
        with_auto, without,
        "the hanging caption under autoTabLeft caches {with_auto} HWPUNIT from its line start, \
         the same caption without the automatic tab caches {without}: the automatic stop belongs \
         to the measured first line, which a caption is not"
    );
}

/// A list paragraph carries a marker the renderer paints left of its first line and shifts that
/// line by the marker's advance. Hangul's tab position next to a marker is not measured, so #898
/// leaves such a paragraph out of the measured scope entirely: its stop stays measured from the
/// line start, the origin the cached line and the synthesized advance are both stored from.
/// Drawing it in the scope would count the marker's advance inside the measured inset, which the
/// synthesized advance taken from the same line start does not.
///
/// Each case declares a LEFT stop 200 pt out, carries a 40 pt left margin and one tab, and sits
/// in a list #898 does measure: the body holds a numbered paragraph (`u`) and a bulleted one
/// (`w`), the table cell a numbered one (`c`). The pen after the tab is 200 pt right of its own
/// line's first run, and the synthesized PARA_TEXT advance is the one the same paragraph caches
/// with no marker and no left margin, the shape whose line start is the stop's own origin.
fn marker_document(marked: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // The declared LEFT stop every case tabs to.
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
    ];
    let base = {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape.margin_right = 0;
        shape
    };
    // Head type 2 numbers a paragraph and 3 bullets it (`ParaShape::head_type`).
    let shape_for = |doc: &mut Document, head_type: u32, margin_left: i32| {
        let mut shape = base.clone();
        shape.attr1 = (shape.attr1 & !(3 << 23)) | (head_type << 23) | (1 << 25);
        shape.margin_left = geometry(margin_left);
        shape.indent = 0;
        shape.tab_def_id = 1;
        doc.header.para_shapes.push(shape);
        ParaShapeId((doc.header.para_shapes.len() - 1) as u16)
    };
    let reference = shape_for(&mut doc, 0, 0);
    let (numbered, bulleted, cell_numbered) = if marked {
        (
            shape_for(&mut doc, 2, 40),
            shape_for(&mut doc, 3, 40),
            shape_for(&mut doc, 2, 40),
        )
    } else {
        (reference, reference, reference)
    };

    let mut first = tabbed(reference, &["a"]);
    first.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    let body = vec![
        first,
        tabbed(numbered, &["u", "\t", "v"]),
        tabbed(bulleted, &["w", "\t", "x"]),
    ];

    let cell = vec![
        tabbed(reference, &["N"]),
        tabbed(cell_numbered, &["c", "\t", "d"]),
    ];
    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    table.cells[0].paragraphs = cell;

    let mut paragraphs = body;
    paragraphs.push(anchor);
    doc.sections[0].paragraphs = paragraphs;
    doc
}

/// The three marker paragraphs of `marker_document`, with the case names used in failures.
fn marker_paragraphs(doc: &Document) -> [(&'static str, &Paragraph); 3] {
    let paragraphs = &doc.sections[0].paragraphs;
    let cell = paragraphs
        .last()
        .and_then(|anchor| {
            anchor.controls.iter().find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
        })
        .expect("the markdown table control")
        .cells[0]
        .paragraphs
        .as_slice();
    [
        ("numbered body", &paragraphs[1]),
        ("bulleted body", &paragraphs[2]),
        ("numbered cell", &cell[1]),
    ]
}

fn check_markers(display: &DisplayList, path: &str) {
    let edge = glyph(display, "a").0;
    let cell_edge = glyph(display, "N").0;
    let mut wrong: Vec<String> = Vec::new();
    let mut check_gap = |case: &str, from: &str, after: &str, edge: f32, what: &str| {
        // The marker is painted left of the line, so a paragraph that keeps the marker starts
        // its text past the 40 pt margin. Without that advance this case would pin no marker.
        let start = glyph(display, from).0 - edge;
        if start <= 40.0 + TOLERANCE_PT {
            wrong.push(format!(
                "{case}: its first run sits {start:.2} pt past the {what} edge, so the paragraph \
                 carries no marker advance and pins nothing"
            ));
        }
        let gap = glyph(display, after).0 - glyph(display, from).0;
        if (gap - 200.0).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: the pen after the tab is {gap:.2} pt from its line's first run, expected \
                 the stop's own 200.0 from the line start"
            ));
        }
    };
    check_gap("numbered body", "u", "v", edge, "column");
    check_gap("bulleted body", "w", "x", edge, "column");
    check_gap("numbered cell", "c", "d", cell_edge, "cell content");

    assert!(wrong.is_empty(), "{path}: {wrong:#?}\n{}", dump(display));
}

#[test]
fn a_marker_paragraph_keeps_the_line_start_origin_without_a_line_cache() {
    let doc = marker_document(true);
    let mut fonts = FontStore::new();
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_markers(&display, "no line cache");
}

/// The indent these cases carry into the measured first line: a positive first-line indent, or a
/// hanging indent of the same width. 60 pt is not a multiple of the 40 pt grid interval, so a stop
/// read from the rest line's start lands on a different grid step than one read from the line's
/// own start.
const INDENT_PT: f32 = 60.0;

fn cell_paragraphs(doc: &Document) -> &[Paragraph] {
    doc.sections[0]
        .paragraphs
        .last()
        .and_then(|anchor| {
            anchor.controls.iter().find_map(|control| match control {
                Control::Table(table) => Some(table),
                _ => None,
            })
        })
        .expect("the markdown table control")
        .cells[0]
        .paragraphs
        .as_slice()
}

/// A measured first line that carries an indent of its own, in the body and in a table cell. No
/// paragraph of it has a line cache.
///
/// `place_cacheless_paragraph` hands the wrap the rest line's start (`left + rest_indent`) as its
/// `x0` and the first-line indent as a separate term, so on the first line `x0` is not that line's
/// start: a positive first-line indent starts the line right of `x0`, and a hanging indent starts
/// it left of `x0`, on the paragraph's left margin. A stop that keeps the line-start origin - a
/// RIGHT stop and the default grid - must be measured from the line's own start, which is what the
/// cached path (`x0` already carries the indent) and the line-cache synthesis (`acc` counts from
/// the line start) both do.
///
/// The cell rows here are the control: this cell has no cache at all, so it is synthesized and
/// placed from a cache. `cacheless_indented_document` reaches the cacheless cell placement by
/// keeping one cached cell paragraph and stripping the rest.
///
/// The LEFT stop is the control: its inset moves with the line, so it keeps the column-edge
/// position it has on an unindented first line either way.
///
/// Each case is one tab between two single letters, and every expectation is read from the
/// following run's own width or from the grid interval, so no typeface is assumed.
fn indented_document() -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        // The default grid.
        TabDef {
            attr: 0,
            items: vec![],
        },
        // The right stop the line-start origin is measured from.
        TabDef {
            attr: 0,
            items: vec![stop(240, 1)],
        },
        // The left stop, which keeps its column-edge position.
        TabDef {
            attr: 0,
            items: vec![stop(200, 0)],
        },
    ];
    let base = {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
        shape.margin_right = 0;
        shape
    };
    let shape_for = |doc: &mut Document, margin_left: i32, indent: i32, tab: u16| {
        let mut shape = base.clone();
        shape.margin_left = geometry(margin_left);
        shape.indent = geometry(indent);
        shape.tab_def_id = tab;
        doc.header.para_shapes.push(shape);
        ParaShapeId((doc.header.para_shapes.len() - 1) as u16)
    };
    let reference = shape_for(&mut doc, 0, 0, 0);
    let indented_right = shape_for(&mut doc, 0, 60, 1);
    let indented_grid = shape_for(&mut doc, 0, 60, 0);
    let hanging_right = shape_for(&mut doc, 60, -60, 1);
    let hanging_grid = shape_for(&mut doc, 60, -60, 0);
    let indented_left = shape_for(&mut doc, 0, 60, 2);

    let mut first = tabbed(reference, &["a"]);
    first.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    let body = vec![
        first,
        tabbed(indented_right, &["b", "\t", "c"]),
        tabbed(indented_grid, &["d", "\t", "e"]),
        tabbed(hanging_right, &["f", "\t", "g"]),
        tabbed(hanging_grid, &["h", "\t", "i"]),
        tabbed(indented_left, &["j", "\t", "k"]),
    ];

    // The cell holds every cell case, so the reference paragraph before them fixes the cell
    // content's left edge for all five.
    let cell = vec![
        tabbed(reference, &["N"]),
        tabbed(indented_right, &["O", "\t", "P"]),
        tabbed(indented_grid, &["Q", "\t", "R"]),
        tabbed(hanging_right, &["S", "\t", "T"]),
        tabbed(hanging_grid, &["U", "\t", "V"]),
        tabbed(indented_left, &["W", "\t", "X"]),
    ];
    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = reference;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    table.cells[0].width.0 = 42_000;
    table.cells[0].paragraphs = cell;

    let mut paragraphs = body;
    paragraphs.push(anchor);
    doc.sections[0].paragraphs = paragraphs;
    doc
}

/// `indented_document` with a line cache synthesized for every paragraph and then stripped from
/// every indented paragraph, so those are placed cacheless while their references `a` and `N`
/// keep theirs.
///
/// The cell needs the mixed shape: a cell whose paragraphs are all uncached is synthesized by
/// `layout_box_para_iter` and placed from that cache, so only a mixed cell reaches the cacheless
/// placement of a cell paragraph.
fn cacheless_indented_document() -> Document {
    fn strip(paragraphs: &mut [Paragraph]) {
        for para in paragraphs {
            para.line_segs.clear();
        }
    }

    let mut doc = indented_document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let section = &mut doc.sections[0];
    let (anchor, body) = section
        .paragraphs
        .split_last_mut()
        .expect("the body paragraphs and the table's anchor");
    strip(&mut body[1..]);
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    strip(&mut table.cells[0].paragraphs[1..]);
    doc
}

/// Every case of `indented_document`, as (case name, run before the tab, run after it, the
/// container's left edge, that container's name).
fn indented_cases(
    display: &DisplayList,
) -> Vec<(&'static str, &'static str, &'static str, f32, &'static str)> {
    let edge = glyph(display, "a").0;
    let cell = glyph(display, "N").0;
    vec![
        (
            "body, indented first line, right stop",
            "b",
            "c",
            edge,
            "column",
        ),
        (
            "body, indented first line, default grid",
            "d",
            "e",
            edge,
            "column",
        ),
        (
            "body, hanging first line, right stop",
            "f",
            "g",
            edge,
            "column",
        ),
        (
            "body, hanging first line, default grid",
            "h",
            "i",
            edge,
            "column",
        ),
        (
            "body, indented first line, left stop",
            "j",
            "k",
            edge,
            "column",
        ),
        (
            "cell, indented first line, right stop",
            "O",
            "P",
            cell,
            "cell content",
        ),
        (
            "cell, indented first line, default grid",
            "Q",
            "R",
            cell,
            "cell content",
        ),
        (
            "cell, hanging first line, right stop",
            "S",
            "T",
            cell,
            "cell content",
        ),
        (
            "cell, hanging first line, default grid",
            "U",
            "V",
            cell,
            "cell content",
        ),
        (
            "cell, indented first line, left stop",
            "W",
            "X",
            cell,
            "cell content",
        ),
    ]
}

fn check_indented(display: &DisplayList, path: &str) {
    let mut wrong: Vec<String> = Vec::new();
    for (case, from, after, container, what) in indented_cases(display) {
        let start = glyph(display, from).0;
        let indented = start - container;
        if (indented - INDENT_PT).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: its first run sits {indented:.2} pt past the {what} edge, so the case \
                 does not pin an indented first line"
            ));
        }
        let pen = glyph(display, after).0;
        let gap = pen - start;
        // A right stop's pen is the stop's own distance from the line's own start less the
        // following run's width, the default grid is one 40 pt interval out, and a left stop keeps
        // its column-edge position, which on a line indented by `INDENT_PT` is that much less from
        // the line's own start.
        let (expected_gap, expected_edge) = if case.ends_with("left stop") {
            (200.0 - INDENT_PT, Some(200.0))
        } else if case.ends_with("right stop") {
            (240.0 - glyph(display, after).1, None)
        } else {
            (40.0, None)
        };
        if (gap - expected_gap).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: the pen after the tab is {gap:.2} pt from its line's own start, expected \
                 {expected_gap:.2}"
            ));
        }
        if let Some(position) = expected_edge {
            let from_edge = pen - container;
            if (from_edge - position).abs() > TOLERANCE_PT {
                wrong.push(format!(
                    "{case}: the pen after the tab is {from_edge:.2} pt from the {what} edge, \
                     expected the stop's column-edge position {position:.2}"
                ));
            }
        }
    }

    assert!(wrong.is_empty(), "{path}: {wrong:#?}\n{}", dump(display));
}

#[test]
fn an_indented_measured_first_line_keeps_the_line_start_origin_without_a_line_cache() {
    let doc = cacheless_indented_document();
    let mut fonts = FontStore::new();
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_indented(&display, "no line cache");
}

/// The same paragraphs with a line cache synthesized: the cached path and the synthesis both
/// frame every line at its own start, so the cacheless placement must agree with the advance the
/// synthesis stored (plus the run before the tab's own advance, since the synthesis counts `acc`
/// from the line start) and with the same paragraph placed from its cache.
#[test]
fn an_indented_measured_first_line_agrees_with_a_synthesized_line_cache() {
    let cacheless = cacheless_indented_document();
    let mut cached = indented_document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut cached, &mut fonts, &mut RenderIssueAccumulator::new());
    let without = layout_document(&cacheless, &mut fonts, &mut RenderIssueAccumulator::new());
    let with = layout_document(&cached, &mut fonts, &mut RenderIssueAccumulator::new());

    let body = &cached.sections[0].paragraphs;
    let cell = cell_paragraphs(&cached);
    let cases = [
        ("body, indented first line, right stop", &body[1], "b", "c"),
        (
            "body, indented first line, default grid",
            &body[2],
            "d",
            "e",
        ),
        ("body, hanging first line, right stop", &body[3], "f", "g"),
        ("body, hanging first line, default grid", &body[4], "h", "i"),
        ("body, indented first line, left stop", &body[5], "j", "k"),
        ("cell, indented first line, right stop", &cell[1], "O", "P"),
        (
            "cell, indented first line, default grid",
            &cell[2],
            "Q",
            "R",
        ),
        ("cell, hanging first line, right stop", &cell[3], "S", "T"),
        ("cell, hanging first line, default grid", &cell[4], "U", "V"),
        ("cell, indented first line, left stop", &cell[5], "W", "X"),
    ];
    let mut wrong: Vec<String> = Vec::new();
    for (case, para, from, after) in cases {
        let placed = glyph(&without, after).0 - glyph(&without, from).0;
        let stored = tab_gap(para) as f32 / 100.0 + glyph(&without, from).1;
        let cached_pen = glyph(&with, after).0 - glyph(&with, from).0;
        if (placed - stored).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: the cacheless pen is {placed:.2} pt from its line's own start, the \
                 synthesized advance plus the run's own width is {stored:.2}"
            ));
        }
        if (placed - cached_pen).abs() > TOLERANCE_PT {
            wrong.push(format!(
                "{case}: the cacheless pen is {placed:.2} pt from its line's own start, the same \
                 paragraph placed from a synthesized line cache puts it {cached_pen:.2} pt from"
            ));
        }
    }

    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_marker_paragraph_keeps_the_line_start_origin_with_a_synthesized_line_cache() {
    let mut doc = marker_document(true);
    let mut plain = marker_document(false);
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    synthesize_linesegs(&mut plain, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    check_markers(&display, "synthesized line cache");
    for ((case, para), (_, origin)) in marker_paragraphs(&doc)
        .into_iter()
        .zip(marker_paragraphs(&plain))
    {
        let gap = tab_gap(para);
        let expected = tab_gap(origin);
        assert_eq!(
            gap, expected,
            "the {case} caches {gap} HWPUNIT from its line start, the same paragraph with no \
             marker and no left margin caches {expected}: a marker paragraph keeps the line-start \
             origin in synthesis too"
        );
    }
}

/// The re-wrapped paragraph's measured first line: a 40 pt left margin and a LEFT stop 200 pt
/// from the cell content's edge. The two frames differ by the margin, 40 pt, which is exactly one
/// default grid interval, so a stop read from the line start cannot land on the same syllable
/// count as one read from the edge by rounding.
const REFLOW_MARGIN_PT: i32 = 40;
const REFLOW_STOP_PT: i32 = 200;

/// How many distinct Hangul syllables the reflow case draws, one character shape each, so a break
/// between two of them moves a run this test can name. Hangul advances one em per syllable, so the
/// count that fits past the stop is what separates the two frames.
///
/// The count also has to make the equation-free control's single saved line overflow its text
/// width by more than `CACHE_OVERFLOW_TOLERANCE`: below that margin the cached draw keeps the
/// overflowing stored line instead of breaking it, and the comparison below would read a line the
/// draw never chose. The run is this many ems wide, so it plus the stop's 160 pt gap passes the 5%
/// margin over the 369.8 pt text width once an em reaches 2.86 pt, which the gap alone never does;
/// the test's precondition names the failure if a typeface were finer than that.
const REFLOW_SYLLABLES: u32 = 80;

/// `REFLOW_SYLLABLES` consecutive syllables from U+AC00, so a drawn character names its position
/// by offset and no lookup table can drift from the text.
fn reflow_text() -> String {
    (0..REFLOW_SYLLABLES)
        .map(|index| char::from_u32(0xAC00 + index).expect("a Hangul syllable"))
        .collect()
}

/// The position of a drawn character in `reflow_text`, or `None` for anything else: the tab
/// lead-in, the inline equation and the sibling cell's text all reach this map.
fn reflow_position(ch: char) -> Option<usize> {
    let offset = (ch as u32).checked_sub(0xAC00)?;
    (offset < REFLOW_SYLLABLES).then_some(offset as usize)
}

/// One cell paragraph of the reflow case: a tab to the LEFT stop, then the syllable run, then - on
/// the re-wrapped paragraph - an inline equation.
fn reflow_paragraph(shape: ParaShapeId, equation: bool) -> Paragraph {
    let text = reflow_text();
    let mut para = tabbed(shape, &["a", "\t", &text]);
    para.char_shape_runs = vec![(0, CharShapeId(0))];
    // Runs are keyed by wchar position, where an inline control - the tab - occupies eight, so
    // the text starts nine positions in. Both run shapes are copies of the fixture's own first
    // one, so a break changes only where a run starts: the syllable is found by its text
    // whatever the typeface advances.
    let start = para.chars[..2]
        .iter()
        .map(HwpChar::wchar_width)
        .sum::<u32>();
    for index in 0..REFLOW_SYLLABLES {
        para.char_shape_runs
            .push((start + index, CharShapeId(((index + 1) % 2) as u16)));
    }
    if equation {
        para.chars.push(HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"eqed",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        });
        para.controls.push(Control::Generic(GenericControl {
            ctrl_id: *b"eqed",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: Some(Box::new(hwp_model::Equation {
                script: "Q".into(),
                inline: true,
                width: 0,
                height: 0,
                ..hwp_model::Equation::authored()
            })),
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
    }
    para
}

/// One cell holding two paragraphs of the same text: the first carries an inline equation and the
/// saved line its caller replaces, so `cell_equation_cache` re-wraps it; the second carries no
/// equation, so it keeps the cache the synthesis wrote and is drawn from it. Both paragraphs are
/// cached, which is what the projection requires of the cell.
fn reflow_document() -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![TabDef {
        attr: 0,
        items: vec![stop(REFLOW_STOP_PT, 0)],
    }];
    let mut shape = doc.header.para_shapes[0].clone();
    shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
    shape.margin_left = geometry(REFLOW_MARGIN_PT);
    shape.indent = 0;
    shape.margin_right = 0;
    shape.tab_def_id = 0;
    doc.header.para_shapes.push(shape);
    let line_shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    doc.header
        .char_shapes
        .push(doc.header.char_shapes[0].clone());

    let mut source = hwp_convert::from_markdown("| z |\n| --- |\n| z |");
    let mut anchor = source.sections.remove(0).paragraphs.remove(0);
    anchor.para_shape = line_shape;
    anchor.char_shape_runs = vec![(0, CharShapeId(0))];
    let table = anchor
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table control");
    // One 420 pt column on the table's default 5.1 pt cell margins. Every row states that width,
    // so the drawn column is 420 pt too (`table_true_width` is the widest row) and the cell
    // content box is 409.8 pt in the line-cache synthesis and in the draw alike: the paragraph's
    // 40 pt left margin then leaves 369.8 pt to break at. The cell keeps the default margins for
    // the same reason - with margins of its own the two passes would resolve different boxes.
    for cell in &mut table.cells {
        cell.width.0 = 42_000;
        cell.list_attr &= !hwp_model::Cell::OWN_MARGIN;
    }
    table.cells[0].paragraphs = vec![
        reflow_paragraph(line_shape, true),
        reflow_paragraph(line_shape, false),
    ];

    doc.sections[0].paragraphs = vec![anchor];
    doc
}

fn cell_paragraphs_mut(doc: &mut Document) -> &mut [Paragraph] {
    doc.sections[0]
        .paragraphs
        .last_mut()
        .and_then(|anchor| {
            anchor
                .controls
                .iter_mut()
                .find_map(|control| match control {
                    Control::Table(table) => Some(table),
                    _ => None,
                })
        })
        .expect("the markdown table control")
        .cells[0]
        .paragraphs
        .as_mut_slice()
}

/// Every glyph run of a display in draw order, as (text, pen position, baseline).
fn glyph_runs(display: &DisplayList) -> Vec<(&str, f32, f32)> {
    display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Glyphs { x, y, run } => Some((run.text.as_str(), *x, *y)),
            _ => None,
        })
        .collect()
}

/// The lines `runs` are drawn on, in reading order, each as the `reflow_text` syllables on it with
/// their pen offset from `edge`.
fn reflow_lines(runs: &[(&str, f32, f32)], edge: f32) -> Vec<Vec<(usize, f32)>> {
    let mut lines: Vec<(f32, Vec<(usize, f32)>)> = Vec::new();
    for (text, x, y) in runs {
        let chars: Vec<char> = text.chars().collect();
        let &[ch] = chars.as_slice() else { continue };
        let Some(at) = reflow_position(ch) else {
            continue;
        };
        match lines
            .iter_mut()
            .find(|(line_y, _)| (line_y - y).abs() <= TOLERANCE_PT)
        {
            Some((_, line)) => line.push((at, x - edge)),
            None => lines.push((*y, vec![(at, x - edge)])),
        }
    }
    lines.sort_by(|left, right| left.0.total_cmp(&right.0));
    lines.into_iter().map(|(_, line)| line).collect()
}

/// #898 leaves one caller of `place_cacheless_paragraph` without the measured edge, and it is the
/// one `cell_equation_cache` uses to re-wrap a cached cell paragraph whose saved line overflows.
/// Everything that draws or measures those re-wrapped lines frames the first line from the cell
/// content's edge: the cached cell pass caches the tab's gap from `seg.col_start`, and
/// `measure_cached_equation_lines`, which reports the overflow in the first place, measures the
/// same line from the same edge. So the re-wrap's own placement has to agree, or the break it
/// picks and the line it then draws disagree: with a LEFT stop read from the line start the
/// re-wrap reserves the margin twice - a stop 200 pt from the edge becomes 240 pt from the line
/// start - and breaks the line four syllables early, and a hanging indent overruns instead.
///
/// The cell holds the control: the second paragraph is the same text without an equation, so its
/// cache is the synthesis's own and its line is drawn from that cache. Both paragraphs must break
/// between the same syllables of `reflow_text()` and place each of them the same distance from
/// their own first run. That comparison is relative to the two runs it compares, so no typeface
/// or equation size is assumed.
#[test]
fn a_reflowed_equation_cell_line_breaks_where_its_cached_draw_does() {
    let mut doc = reflow_document();
    let mut fonts = FontStore::new();
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    // A saved first line narrower than the line the cache measures: `measure_cached_equation_lines`
    // reports the overflow, so the projection re-wraps this paragraph rather than drawing its
    // saved line.
    cell_paragraphs_mut(&mut doc)[0].line_segs = vec![hwp_model::LineSeg {
        text_start: 0,
        v_pos: 0,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: REFLOW_MARGIN_PT * 100,
        seg_width: 20_000,
        flags: 0,
    }];
    // The equation-free control keeps one saved line for all of its text, so the cached draw
    // breaks it itself, at the width and tab frame the draw uses for the re-wrapped paragraph.
    // Its saved segmentation would instead be the synthesis's own break, which is not the
    // decision this test compares against. `seg_width` is the text width - the 420 pt cell's
    // 409.8 pt content box less this paragraph's 40 pt left margin - as `lineseg.rs` writes it,
    // because the draw starts that width at `col_start`.
    let control = &mut cell_paragraphs_mut(&mut doc)[1];
    control.line_segs = vec![hwp_model::LineSeg {
        text_start: 0,
        v_pos: control.line_segs[0].v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: REFLOW_MARGIN_PT * 100,
        seg_width: 36_980,
        flags: 0,
    }];
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());

    // Each paragraph starts its first line with "a", and the draw emits a paragraph's runs in
    // order, so the two runs split the display.
    let runs = glyph_runs(&display);
    let starts: Vec<usize> = runs
        .iter()
        .enumerate()
        .filter(|(_, (text, _, _))| *text == "a")
        .map(|(index, _)| index)
        .collect();
    assert_eq!(
        starts.len(),
        2,
        "one line-start run per cell paragraph: {}",
        dump(&display)
    );
    // Both paragraphs start their first line at the same offset from the cell content's edge, so
    // one edge serves both readings below.
    let edge = runs[starts[0]].1;
    assert!(
        (runs[starts[1]].1 - edge).abs() <= TOLERANCE_PT,
        "both paragraphs must start their first line at the same offset from the cell content's \
         edge: {edge:.2} and {:.2}",
        runs[starts[1]].1
    );
    let reflowed = reflow_lines(&runs[..starts[1]], edge);
    let cached = reflow_lines(&runs[starts[1]..], edge);
    for (case, lines) in [("re-wrapped", &reflowed), ("cached", &cached)] {
        let seen: usize = lines.iter().map(Vec::len).sum();
        assert_eq!(
            seen,
            REFLOW_SYLLABLES as usize,
            "the {case} paragraph must draw every syllable once: {}",
            dump(&display)
        );
    }
    // The premise the comparison rests on: the control's one saved line has to overflow its text
    // width by more than `CACHE_OVERFLOW_TOLERANCE` (`layout.rs`), or the cached draw keeps the
    // overflowing stored line whole - its wrap width stays infinite - and draws the whole run on
    // one line while the projection re-wraps the equation paragraph. Read that off the display:
    // the control's first line has to end before its last syllable. A typeface fine enough to fit
    // the run is no defect, so this names the premise instead of reporting a break mismatch.
    let first_line_ends = cached[0]
        .iter()
        .map(|(at, _)| *at)
        .max()
        .expect("the control draws a syllable");
    assert!(
        first_line_ends + 1 < REFLOW_SYLLABLES as usize,
        "the cached draw kept the control's saved line whole - syllables 0..={first_line_ends} \
         all land on its first line - so that line's overflow of the text width is within \
         `CACHE_OVERFLOW_TOLERANCE` and this case compares nothing. Set `REFLOW_SYLLABLES` above \
         the run that fits, or narrow the column: {}",
        dump(&display)
    );

    let mut wrong: Vec<String> = Vec::new();
    if reflowed.len() != cached.len() {
        wrong.push(format!(
            "the re-wrapped paragraph draws its text on {} line(s), the cached one on {}",
            reflowed.len(),
            cached.len()
        ));
    }
    for (index, (reflowed_line, cached_line)) in reflowed.iter().zip(&cached).enumerate() {
        let line = index + 1;
        let reflowed_breaks: Vec<usize> = reflowed_line.iter().map(|(at, _)| *at).collect();
        let cached_breaks: Vec<usize> = cached_line.iter().map(|(at, _)| *at).collect();
        if reflowed_breaks != cached_breaks {
            wrong.push(format!(
                "line {line} holds syllables {reflowed_breaks:?} in the re-wrapped paragraph and \
                 {cached_breaks:?} in the cached one"
            ));
            continue;
        }
        for ((at, reflowed_x), (_, cached_x)) in reflowed_line.iter().zip(cached_line) {
            if (reflowed_x - cached_x).abs() > TOLERANCE_PT {
                wrong.push(format!(
                    "line {line}: syllable {at} sits {reflowed_x:.2} pt from its line's first run \
                     in the re-wrapped paragraph, {cached_x:.2} pt in the cached one"
                ));
            }
        }
    }

    assert!(wrong.is_empty(), "{wrong:#?}\n{}", dump(&display));
}

/// `a<TAB>b<LINE_BREAK><TAB>c`: one left-aligned paragraph with a 40 pt left margin and a LEFT
/// stop 200 pt from the column edge, so its measured first line starts 40 pt past that edge. With
/// `stored`, the whole paragraph is one saved line - the shape whose estimate keeps a mid-line
/// forced break in place, and the one `cached_line_width` cannot trim the break off.
fn forced_break_document(stored: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![TabDef {
        attr: 0,
        items: vec![stop(200, 0)],
    }];
    let mut shape = doc.header.para_shapes[0].clone();
    shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment, the measured case
    shape.margin_left = geometry(40);
    shape.indent = 0;
    shape.margin_right = 0;
    shape.tab_def_id = 0;
    doc.header.para_shapes.push(shape);
    let shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);

    let mut line = tabbed(shape, &["a", "\t", "b", "\n", "\t", "c"]);
    line.controls = std::mem::take(&mut doc.sections[0].paragraphs[0].controls);
    if stored {
        // One saved line over the whole paragraph: `col_start` is the 40 pt left margin in
        // HWPUNIT, and the width leaves the segment room for both lines.
        line.line_segs = vec![hwp_model::LineSeg {
            text_start: 0,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 4_000,
            seg_width: 30_000,
            flags: 0,
        }];
    }
    doc.sections[0].paragraphs = vec![line];
    doc
}

/// Both tabs of `forced_break_document`, each from the first line's own start run. Every expected
/// position is an offset from that run, so no typeface's advance enters the check.
fn check_forced_break(display: &DisplayList, path: &str) -> (f32, f32) {
    let start = glyph(display, "a").0;
    let first = glyph(display, "b").0 - start;
    let second = glyph(display, "c").0 - start;
    assert!(
        (first - 160.0).abs() <= TOLERANCE_PT,
        "{path}: the first line's tab is {first:.2} pt from the line start, expected 160 - the \
         200 pt stop read from the column edge 40 pt back: {}",
        dump(display)
    );
    assert!(
        (second - 200.0).abs() <= TOLERANCE_PT,
        "{path}: the tab after the forced break is {second:.2} pt from the line start, expected \
         200 - the line the break starts keeps its own origin, where the first line's 160 pt \
         frame must not carry over: {}",
        dump(display)
    );
    (first, second)
}

/// The draw half of the rule `items_width` follows at a forced break. A saved line that holds the
/// break inside it is drawn by the cached path, which clears the column-edge inset at that break;
/// the estimate for the same segment has to clear it too, or a re-wrap decision and this draw
/// disagree. The paragraph without a line cache is the control: both must place the two tabs the
/// same distance from the line start, 160 pt and 200 pt.
#[test]
fn a_stored_line_holding_a_forced_break_draws_both_tabs_from_the_line_start() {
    let mut fonts = FontStore::new();
    let stored = layout_document(
        &forced_break_document(true),
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
    );
    let uncached = layout_document(
        &forced_break_document(false),
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
    );
    let (stored_first, stored_second) = check_forced_break(&stored, "one saved line");
    let (first, second) = check_forced_break(&uncached, "no line cache");
    assert!(
        (stored_first - first).abs() <= TOLERANCE_PT
            && (stored_second - second).abs() <= TOLERANCE_PT,
        "the saved line draws its tabs {stored_first:.2} and {stored_second:.2} pt from the line \
         start, the uncached paragraph {first:.2} and {second:.2} pt"
    );
}
