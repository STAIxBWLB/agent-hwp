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
//! The second half pins what #898 does not measure: a tab on a paragraph's second line, a centred
//! or right-aligned paragraph, the default grid, the automatic right tab, a stop combined with a
//! right margin, and a right stop. Those keep the stop measured from the line start, the origin
//! every tab had before the issue, so the tab's distance from its own line's first run is the stop
//! position itself - 40 pt further right than the column-edge origin would put it.

use hwp_model::{
    CharShapeId, Control, Document, HwpChar, ParaShapeId, Paragraph, TabDef, TabItem, ctrl_char,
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
