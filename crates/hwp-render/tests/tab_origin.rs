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
//! The second half pins what #898 does not measure: a tab on a paragraph's second line, a centred
//! or right-aligned paragraph, the default grid, the automatic right tab, a stop combined with a
//! right margin, and a right stop. Those keep the stop measured from the line start, the origin
//! every tab had before the issue, so the tab's distance from its own line's first run is the stop
//! position itself - 40 pt further right than the column-edge origin would put it.

use hwp_model::{
    Caption, CaptionDirection, CaptionSide, CharShapeId, Control, Document, GenericControl,
    HwpChar, ParaShapeId, Paragraph, TabDef, TabItem, ctrl_char,
};
use hwp_render::{
    FontStore, RenderIssueAccumulator,
    display::{DisplayList, Item, PathCmd},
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
    ];

    // One cell holds every cell case, so the reference paragraph before them fixes the cell
    // content's left edge for all three.
    let cell = vec![
        tabbed(reference, &["N"]),
        tabbed(cell_stop, &["O", "\t", "P"]),
        tabbed(cell_margin, &["Q", "\t", "R"]),
        tabbed(cell_right, &["S", "\t", "T"]),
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
    near("C01 (cell margin 3000)", after("P") - cell, 120.0);
    near("C10 (cell margin 510, left 2000)", after("R") - cell, 120.0);
    let (t, t_width) = glyph(display, "T");
    near("C11 (right stop)", t + t_width - cell, 150.0);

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
        // The measured case, as a control: the column-edge origin still fires.
        tabbed(shape_for(&mut doc, 1, 40, 0, 2), &["B", "\t", "C"]),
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
    let edge = glyph(display, "A").0;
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

    // 40 pt left margin: the column-edge origin lands 200 pt from the edge, base 240 pt.
    near(
        "B00 measured first line",
        glyph(display, "C").0 - edge,
        200.0,
    );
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

/// A tab followed by a page-number field keeps the field's width as the tab's segment, so the
/// synthesis stores a gap and the layout pass recomputes its own (#902). Both read the stop from
/// the line start; only the pen moved when #898 shifted the stop to the column edge.
fn from_pen_document(after_break: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("a");
    doc.header.properties.start_numbers[0] = 1;
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![
        TabDef {
            attr: 0,
            items: vec![],
        },
        // A right stop 300 pt from the column edge, with a leader to see the gap.
        TabDef {
            attr: 0,
            items: vec![TabItem {
                pos: 30_000,
                kind: 1,
                fill: 3,
            }],
        },
    ];
    let mut shape = doc.header.para_shapes[0].clone();
    shape.attr1 = (shape.attr1 & !(7 << 2)) | (1 << 2); // left alignment
    shape.margin_left = geometry(40);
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
    line.chars.push(HwpChar::InlineCtrl {
        code: ctrl_char::TAB,
        payload: vec![0; 12],
    });
    let control = Control::Generic(GenericControl {
        ctrl_id: *b"atno",
        data: vec![0; 12],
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
    });
    let ctrl_id = control.ctrl_id();
    line.controls.push(control);
    line.chars.push(HwpChar::ExtCtrl {
        code: 18,
        ctrl_id,
        payload: vec![0; 12],
        ctrl_index: Some(0),
    });
    doc.sections[0].paragraphs.push(line);
    doc
}

/// The drawn leader of the document's only tab: its length is the gap the layout placed.
fn leader_width(doc: &Document, fonts: &mut FontStore) -> f32 {
    let display = layout_document(doc, fonts, &mut RenderIssueAccumulator::new());
    display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .find_map(|item| match item {
            Item::Path { commands, .. } => match commands.as_slice() {
                [PathCmd::MoveTo(x, y), PathCmd::LineTo(end, y2)] if y == y2 => Some(end - x),
                _ => None,
            },
            _ => None,
        })
        .expect("rendered tab leader")
}

/// The gap the synthesis wrote into the tab, in HWPUNIT.
fn cached_gap(doc: &Document) -> u32 {
    let para = &doc.sections[0].paragraphs[1];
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

fn check_from_pen(after_break: bool) {
    let mut fonts = FontStore::new();
    let drawn = leader_width(&from_pen_document(after_break), &mut fonts);
    let mut doc = from_pen_document(after_break);
    synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let cached = cached_gap(&doc);
    // Rounding differs between the two passes by at most one HWPUNIT.
    assert!(
        cached.abs_diff((drawn * 100.0).round() as u32) <= 1,
        "cached {cached} HWPUNIT, drawn leader {drawn} pt"
    );
}

#[test]
fn a_from_pen_tab_agrees_with_its_drawn_leader_on_a_measured_line() {
    check_from_pen(false);
}

#[test]
fn a_from_pen_tab_agrees_with_its_drawn_leader_on_a_later_line() {
    check_from_pen(true);
}
