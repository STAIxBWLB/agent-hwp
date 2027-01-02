//! Rules B20 and B23 (#633): a floating object that is IN_FRONT_OF_TEXT or BEHIND_TEXT, anchored
//! in a top-level body paragraph of a one-column section (or its cells and text boxes, and the
//! right column after #713's measured switch: phase B), sits at the frame its relation names (PAPER
//! the sheet, PAGE the body box, COLUMN the column, PARA the anchor paragraph) plus its alignment
//! and offsets, takes no room in the flow, and paints in front of or behind the page's body text,
//! as the Hancom probes in `corpus/hancom-repro/issue-633` measured. Every other case keeps the
//! placement, flow and paint order it had before (main), and the `main_*` tests pin that.
//!
//! Each test names its design row (`design-152.md`). Every expected number is page geometry, a
//! stored offset or another item's position in the same layout, so no assertion depends on a
//! host font, and none counts pages or glyphs.

use hwp_model::{
    BinRef, BinStream, BorderFillId, Caption, CaptionDirection, CaptionSide, Cell, Chart,
    ChartData, ChartKind, ChartLegend, ChartSeries, ColumnDef, Control, Document, GenericControl,
    GsoPlacement, HwpChar, HwpUnit, LineSeg, PageDef, Paragraph, ParagraphList, Picture, Table,
    TextWrap,
};
use hwp_render::display::{DisplayList, Item};
use hwp_render::{FontStore, RenderIssueAccumulator};

/// 56.70 pt square, the probes' picture size.
const SIZE: i32 = 5670;
const PAPER: u8 = 0;
const PAGE: u8 = 1;
const PARA_V: u8 = 2;
const COLUMN: u8 = 2;
const PARA_H: u8 = 3;
const START: u8 = 0;
const CENTER: u8 = 1;
const END: u8 = 2;

fn placement(vert: (u8, u8), horz: (u8, u8), wrap: TextWrap) -> GsoPlacement {
    GsoPlacement {
        vert_rel_to: vert.0,
        vert_align: vert.1,
        horz_rel_to: horz.0,
        horz_align: horz.1,
        vert_offset: 1000,
        horz_offset: 1000,
        text_wrap: wrap,
        ..Default::default()
    }
}

fn front(vert: (u8, u8), horz: (u8, u8)) -> Picture {
    picture(placement(vert, horz, TextWrap::InFrontOfText))
}

fn picture(p: GsoPlacement) -> Picture {
    Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: HwpUnit(SIZE),
        height: HwpUnit(SIZE),
        treat_as_char: false,
        z_order: 0,
        vert_offset: p.vert_offset,
        horz_offset: p.horz_offset,
        description: None,
        crop: None,
        flip: 0,
        rotation: None,
        brightness: 0,
        contrast: 0,
        effect_flags: 0,
        effects_raw: Vec::new(),
        placement: Some(p),
        caption: None,
        bin_ref: BinRef::ItemRef("float-image".to_string()),
        extras: Vec::new(),
    }
}

/// A cacheless document of `paras` text paragraphs; paragraph 0 holds the section definition.
fn document(paras: usize) -> Document {
    let text: Vec<String> = (0..paras).map(|i| format!("p{i} text\n")).collect();
    let mut doc = hwp_convert::from_markdown(&text.join("\n"));
    doc.bin_streams.push(BinStream {
        name: "float-image".to_string(),
        data: vec![0; 16],
    });
    for para in &mut doc.sections[0].paragraphs {
        para.line_segs.clear();
    }
    assert_eq!(doc.sections[0].paragraphs.len(), paras);
    doc
}

fn page_def(doc: &Document) -> PageDef {
    doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|c| match c {
            Control::SectionDef(s) => s.page,
            _ => None,
        })
        .expect("section page definition")
}

/// Page geometry in pt: the paper size and the body box, which starts below the header band
/// and ends above the footer band (`lineseg::body_box`).
struct Frames {
    paper_w: f32,
    paper_h: f32,
    left: f32,
    top: f32,
    width: f32,
    bottom: f32,
}

fn frames(doc: &Document) -> Frames {
    let p = page_def(doc);
    let pt = |h: HwpUnit| h.0 as f32 / 100.0;
    Frames {
        paper_w: pt(p.width),
        paper_h: pt(p.height),
        left: pt(p.margin_left),
        top: pt(p.margin_top) + pt(p.margin_header),
        width: pt(p.width) - pt(p.margin_left) - pt(p.margin_right),
        bottom: pt(p.height) - pt(p.margin_bottom) - pt(p.margin_footer),
    }
}

fn layout(doc: &Document) -> DisplayList {
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    hwp_render::layout::layout_document(doc, &mut store, &mut warns)
}

/// Every image box in document order: (page, item index, x, y, w, h).
fn images(list: &DisplayList) -> Vec<(usize, usize, f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for (page, p) in list.pages.iter().enumerate() {
        for (index, item) in p.items.iter().enumerate() {
            if let Item::Image { x, y, w, h, .. } = item {
                out.push((page, index, *x, *y, *w, *h));
            }
        }
    }
    out
}

fn origin(doc: &Document) -> (f32, f32) {
    let img = images(&layout(doc));
    let first = img.first().expect("the picture must draw");
    (first.2, first.3)
}

fn with_pictures(paras: usize, at: usize, pics: Vec<Picture>) -> Document {
    let mut doc = document(paras);
    for pic in pics {
        doc.sections[0].paragraphs[at]
            .controls
            .push(Control::Picture(pic));
    }
    doc
}

fn close(got: (f32, f32), want: (f32, f32), what: &str) {
    assert!(
        (got.0 - want.0).abs() < 0.02 && (got.1 - want.1).abs() < 0.02,
        "{what}: picture at {got:?}, expected {want:?}"
    );
}

const S: f32 = SIZE as f32 / 100.0;

/// The PARA frame top of paragraph 0 of a cacheless document: its line top minus its
/// spacing-above, which is the body top.
fn para0_origin(doc: &Document, pic: Picture) -> (f32, f32, Frames) {
    let mut doc = doc.clone();
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(pic));
    let (x, y) = origin(&doc);
    (x, y, frames(&doc))
}

// ---- Position rows (measured / derived): each fails on main, where the picture sits at the
// ---- body left edge and the anchor line top.

#[test]
fn p1_paper_left_top_adds_offsets_to_the_sheet() {
    let (x, y, _) = para0_origin(&document(1), front((PAPER, START), (PAPER, START)));
    close((x, y), (10.0, 10.0), "P1 PAPER L/T (floats p1)");
}

#[test]
fn p2_page_and_column_left_top_add_offsets_to_the_body_box() {
    let (x, y, f) = para0_origin(&document(1), front((PAGE, START), (PAGE, START)));
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "P2 PAGE L/T (floats p2)",
    );
    let (x, y, f) = para0_origin(&document(1), front((PAGE, START), (COLUMN, START)));
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "P2 COLUMN L / PAGE T (floats p3)",
    );
}

#[test]
fn p3_para_left_top_adds_offsets_to_the_anchor_paragraph() {
    let (x, y, f) = para0_origin(&document(1), front((PARA_V, START), (PARA_H, START)));
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "P3 PARA L/T (floats p4)",
    );
}

#[test]
fn p4_center_and_far_edges_align_inside_their_frame() {
    let (x, y, f) = para0_origin(&document(1), front((PAGE, CENTER), (PAGE, CENTER)));
    close(
        (x, y),
        (
            f.left + (f.width - S) / 2.0 + 10.0,
            f.top + (f.bottom - f.top - S) / 2.0 + 10.0,
        ),
        "P4 PAGE C/C (floats p5)",
    );
    let (x, y, f) = para0_origin(&document(1), front((PAGE, END), (PAGE, END)));
    close(
        (x, y),
        (f.left + f.width - 10.0 - S, f.bottom - 10.0 - S),
        "P4 PAGE R/B (floats p6)",
    );
    let (x, y, f) = para0_origin(&document(1), front((PAPER, END), (PAPER, END)));
    close(
        (x, y),
        (f.paper_w - 10.0 - S, f.paper_h - 10.0 - S),
        "P4 PAPER R/B (floats p7)",
    );
}

#[test]
fn p5_para_right_and_column_center_with_para_top() {
    let (x, y, f) = para0_origin(&document(1), front((PARA_V, START), (PARA_H, END)));
    close(
        (x, y),
        (f.left + f.width - 10.0 - S, f.top + 10.0),
        "P5 PARA R / PARA T (floats p8)",
    );
    let (x, y, f) = para0_origin(&document(1), front((PARA_V, START), (COLUMN, CENTER)));
    close(
        (x, y),
        (f.left + (f.width - S) / 2.0 + 10.0, f.top + 10.0),
        "P5 COLUMN C / PARA T (floats p9)",
    );
}

#[test]
fn p6_para_vertical_center_and_bottom_resolve_as_top() {
    for align in [CENTER, END] {
        let (x, y, f) = para0_origin(&document(1), front((PARA_V, align), (PARA_H, START)));
        close(
            (x, y),
            (f.left + 10.0, f.top + 10.0),
            "P6 PARA vert CENTER/BOTTOM (floats2 p17-18)",
        );
    }
}

fn caption(side: CaptionSide, gap: i32) -> Caption {
    Caption {
        side,
        direction: CaptionDirection::Horizontal,
        gap,
        width: None,
        last_width: 0,
        paragraphs: vec![Paragraph::default()],
    }
}

#[test]
fn p7_a_bottom_caption_joins_the_box_aligned_to_the_bottom() {
    // floats2 p14: PAGE BOTTOM 10 with a BOTTOM caption ends the caption, not the picture, at
    // the aligned edge, so the picture rises by the gap plus the caption height.
    let doc = document(1);
    let (_, bare, f) = para0_origin(&doc, front((PAGE, END), (PAGE, START)));
    let mut pic = front((PAGE, END), (PAGE, START));
    pic.caption = Some(caption(CaptionSide::Bottom, 850));
    let (x, y, _) = para0_origin(&doc, pic);
    assert!((x - (f.left + 10.0)).abs() < 0.02, "P7 caption x {x}");
    assert!(
        y <= bare - 8.5 + 0.02,
        "P7 picture top {y} must rise at least the 8.5 pt gap above {bare}"
    );
    assert!(y + S + 8.5 < f.bottom - 10.0 + 0.02, "P7 caption inside");
    // TOP alignment keeps the captionless position (floats2 p13, p15, p16).
    let mut pic = front((PAGE, START), (PAGE, START));
    pic.caption = Some(caption(CaptionSide::Bottom, 850));
    let (x, y, f) = para0_origin(&doc, pic);
    close((x, y), (f.left + 10.0, f.top + 10.0), "P7 TOP with caption");
}

#[test]
fn p11_behind_text_takes_the_same_position() {
    let pic = picture(placement(
        (PAGE, START),
        (PAGE, START),
        TextWrap::BehindText,
    ));
    let (x, y, f) = para0_origin(&document(1), pic);
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "P11 BEHIND_TEXT (wrap p5)",
    );
}

#[test]
fn p13_a_picture_crossing_the_body_bottom_is_neither_moved_nor_clamped() {
    // cont2 Q1-Q4: drawn once at full size from the anchor, past the body bottom.
    let mut pic = front((PAGE, END), (PAGE, START));
    pic.height = HwpUnit(17010);
    pic.vert_offset = -9000; // 90 pt below the aligned bottom edge
    let doc = with_pictures(1, 0, vec![pic.clone()]);
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 1, "P13: drawn exactly once: {img:?}");
    assert_eq!(img[0].0, 0, "P13: on the anchor page");
    let (_, y, f) = para0_origin(&document(1), pic);
    let h = 170.1;
    assert!(
        (y - (f.bottom - h + 90.0)).abs() < 0.02,
        "P13 y {y}, expected {}",
        f.bottom - h + 90.0
    );
}

#[test]
fn p14_an_empty_anchor_paragraph_resolves_from_its_own_line_top() {
    let mut doc = document(1);
    doc.sections[0].paragraphs[0].chars.clear();
    let (x, y, f) = para0_origin(&doc, front((PARA_V, START), (PARA_H, START)));
    close((x, y), (f.left + 10.0, f.top + 10.0), "P14 empty anchor");
}

fn cached_line(v_pos: i32) -> LineSeg {
    LineSeg {
        text_start: 0,
        v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: 0,
        seg_width: 42520,
        flags: 0,
    }
}

#[test]
fn p15_a_multi_line_anchor_resolves_from_its_first_line() {
    let mut doc = document(1);
    let para = &mut doc.sections[0].paragraphs[0];
    let mut second = cached_line(1600);
    second.text_start = 2;
    para.line_segs = vec![cached_line(0), second];
    let (x, y, f) = para0_origin(&doc, front((PARA_V, START), (PARA_H, START)));
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "P15 multi-line cached anchor",
    );
}

#[test]
fn p20_several_pictures_on_one_anchor_resolve_independently() {
    let doc = with_pictures(
        1,
        0,
        vec![
            front((PARA_V, START), (PARA_H, START)),
            front((PARA_V, START), (PARA_H, START)),
        ],
    );
    let f = frames(&doc);
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 2);
    for (_, _, x, y, _, _) in img {
        close((x, y), (f.left + 10.0, f.top + 10.0), "P20 each picture");
    }
}

#[test]
fn p24_negative_offsets_and_oversize_pictures_use_the_same_sum() {
    let mut pic = front((PAPER, START), (PAPER, START));
    pic.horz_offset = -1000;
    pic.vert_offset = -2000;
    let (x, y, _) = para0_origin(&document(1), pic);
    close((x, y), (-10.0, -20.0), "P24 negative offsets");
    let mut pic = front((PAPER, START), (PAPER, START));
    pic.width = HwpUnit(70000);
    pic.height = HwpUnit(100000);
    let mut doc = document(1);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(pic));
    let img = images(&layout(&doc));
    let (_, _, x, y, w, h) = img[0];
    close((x, y), (10.0, 10.0), "P24 oversize origin");
    assert!(
        (w - 700.0).abs() < 0.02 && (h - 1000.0).abs() < 0.02,
        "P24 full size"
    );
}

// ---- Flow rows.

/// The top of paragraph `at`, read from a main-placed (SQUARE) floating picture it holds:
/// main draws such a picture at its anchor line top.
fn probe_para_top(mut doc: Document, at: usize) -> f32 {
    let probe = picture(placement(
        (PARA_V, START),
        (PARA_H, START),
        TextWrap::Square,
    ));
    doc.sections[0].paragraphs[at]
        .controls
        .push(Control::Picture(probe));
    let list = layout(&doc);
    let img = images(&list);
    img.last().expect("probe picture").3
}

/// A B20-capable picture 0.01 pt tall: the reference for "as if the picture were not there"
/// (removing the picture altogether would also change the host paragraph's synthesized cache).
fn sliver(wrap: TextWrap) -> Picture {
    let mut pic = picture(placement((PARA_V, START), (PARA_H, START), wrap));
    pic.height = HwpUnit(1);
    pic
}

#[test]
fn f1_the_next_paragraph_ignores_a_b20_picture() {
    // cont2 Q1-Q5 (IN_FRONT) and wrap p5 (BEHIND): the paragraph after the anchor starts one
    // line step below it, as if the picture were not there. On main the 56.7 pt picture pushed
    // it down by its height.
    for wrap in [TextWrap::InFrontOfText, TextWrap::BehindText] {
        let reference = probe_para_top(with_pictures(2, 0, vec![sliver(wrap)]), 1);
        let doc = with_pictures(
            2,
            0,
            vec![picture(placement((PARA_V, START), (PARA_H, START), wrap))],
        );
        let with = probe_para_top(doc, 1);
        assert!(
            (with - reference).abs() < 0.02,
            "F1 {wrap:?}: next paragraph at {with}, with a 0.01 pt picture {reference}"
        );
    }
}

fn table(height: i32) -> Table {
    Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: true,
            ..Default::default()
        }),
        attr: 1,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        // A table Hangul saved states its default padding, and a stated zero is a zero (#893).
        inner_margins: hwp_model::control::DEFAULT_CELL_MARGINS,
        row_cell_counts: vec![1],
        border_fill: BorderFillId(1),
        table_tail: Vec::new(),
        cells: vec![Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(10000),
            height: HwpUnit(height),
            margins: [0; 4],
            border_fill: BorderFillId(1),
            header_tail: Vec::new(),
            paragraphs: vec![Paragraph::default()],
        }],
        caption: None,
        extras: Vec::new(),
    }
}

#[test]
fn f3_a_flow_object_before_a_b20_picture_keeps_its_chain() {
    let mut base = document(2);
    base.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table(3000)));
    let mut reference = base.clone();
    reference.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(sliver(TextWrap::InFrontOfText)));
    let without = probe_para_top(reference, 1);
    let mut doc = base;
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(front((PARA_V, START), (PARA_H, START))));
    let f = frames(&doc);
    let list = layout(&doc);
    let (_, _, x, y, _, _) = images(&list)[0];
    close(
        (x, y),
        (f.left + 10.0, f.top + 10.0),
        "F3 picture after a table",
    );
    let with = probe_para_top(doc, 1);
    assert!(
        (with - without).abs() < 0.02,
        "F3 next paragraph at {with}, with a 0.01 pt picture {without}"
    );
}

// ---- Paint order rows.

/// Indices of the page's body content: text glyphs (when a font is present) and filled rects
/// (the cell backgrounds of [`with_body_tables`]).
fn body_indices(list: &DisplayList, page: usize) -> Vec<usize> {
    list.pages[page]
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            matches!(item, Item::Glyphs { .. }) || matches!(item, Item::Rect { .. })
        })
        .map(|(i, _)| i)
        .collect()
}

/// Gives every paragraph a filled inline table, so each paragraph draws body content without
/// depending on a host font.
fn with_body_tables(mut doc: Document) -> Document {
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00ff_0000),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    for para in &mut doc.sections[0].paragraphs {
        let mut t = table(2000);
        t.border_fill = fill;
        t.cells[0].border_fill = fill;
        para.controls.insert(0, Control::Table(t));
    }
    doc
}

#[test]
fn z1_z2_front_pictures_paint_after_all_body_text_of_their_page() {
    // floats p2 covers the earlier body text (Z1); later text must not paint over it (Z2).
    let doc = with_body_tables(with_pictures(
        3,
        0,
        vec![front((PAGE, START), (PAGE, START))],
    ));
    let list = layout(&doc);
    let glyphs = body_indices(&list, 0);
    assert!(
        glyphs.len() >= 3,
        "every paragraph draws body content: {glyphs:?}"
    );
    let (page, index, ..) = images(&list)[0];
    assert_eq!(page, 0);
    assert!(
        glyphs.iter().all(|&g| g < index),
        "Z2: image index {index} must follow every text item {glyphs:?}"
    );
}

#[test]
fn z3_behind_pictures_paint_before_the_first_body_text() {
    let doc = with_body_tables(with_pictures(
        3,
        1,
        vec![
            picture(placement(
                (PAGE, START),
                (PAGE, START),
                TextWrap::BehindText,
            )),
            picture(placement((PAGE, END), (PAGE, END), TextWrap::BehindText)),
        ],
    ));
    let list = layout(&doc);
    let glyphs = body_indices(&list, 0);
    assert!(
        glyphs.len() >= 3,
        "every paragraph draws body content: {glyphs:?}"
    );
    let img = images(&list);
    assert_eq!(img.len(), 2);
    assert!(img[0].1 < img[1].1, "Z3 document order");
    assert!(
        img.iter().all(|&(_, i, ..)| glyphs.iter().all(|&g| i < g)),
        "Z3: images {img:?} before every text item {glyphs:?}"
    );
}

#[test]
fn z4_two_front_pictures_keep_document_order() {
    let doc = with_pictures(
        2,
        0,
        vec![
            front((PAGE, START), (PAGE, START)),
            front((PAGE, END), (PAGE, END)),
        ],
    );
    let f = frames(&doc);
    let img = images(&layout(&doc));
    assert!(img[0].1 < img[1].1);
    close(
        (img[0].2, img[0].3),
        (f.left + 10.0, f.top + 10.0),
        "Z4 first",
    );
}

// ---- Main rows: each keeps main's position (body left, anchor line top) and flow, and fails
// ---- if the eligibility were broader.

/// Main draws a floating picture at the body left edge and the anchor line top.
fn assert_main(x: f32, y: f32, f: &Frames, what: &str) {
    assert!(
        (x - f.left).abs() < 0.02,
        "{what}: x {x} must stay at main's body left {}",
        f.left
    );
    assert!(
        (y - f.top).abs() < 0.02,
        "{what}: y {y} must stay at main's anchor top {}",
        f.top
    );
}

#[test]
fn main_p8_p9_top_and_side_captions() {
    for side in [CaptionSide::Top, CaptionSide::Left, CaptionSide::Right] {
        let mut pic = front((PAGE, START), (PAGE, START));
        pic.caption = Some(caption(side, 850));
        let (x, _, f) = para0_origin(&document(1), pic);
        assert!(
            (x - f.left).abs() < 0.02,
            "P8/P9 {side:?}: x {x} must stay at main's {}",
            f.left
        );
    }
}

#[test]
fn main_p10_p12_other_wrap_modes() {
    for wrap in [
        TextWrap::Square,
        TextWrap::TopAndBottom,
        TextWrap::Tight,
        TextWrap::Through,
        TextWrap::Hwp5Code(5),
    ] {
        let pic = picture(placement((PAGE, START), (PAGE, START), wrap));
        let (x, y, f) = para0_origin(&document(1), pic);
        assert_main(x, y, &f, &format!("P10/P12 {wrap:?}"));
    }
}

#[test]
fn main_unknown_codes_and_missing_placement() {
    let mut p = placement((PAGE, START), (PAGE, START), TextWrap::InFrontOfText);
    p.vert_align = 3;
    let (x, y, f) = para0_origin(&document(1), picture(p));
    assert_main(x, y, &f, "unknown alignment code");
    let mut pic = front((PAGE, START), (PAGE, START));
    pic.placement = None;
    let (x, y, f) = para0_origin(&document(1), pic);
    assert_main(x, y, &f, "no placement");
    let mut pic = front((PAGE, START), (PAGE, START));
    pic.treat_as_char = true;
    let (x, _, f) = para0_origin(&document(1), pic);
    assert!((x - f.left).abs() < 0.02, "inline picture");
}

#[test]
fn main_p16_p17_boundaries_in_the_anchor_paragraph() {
    // A cached anchor whose second line starts a new page (P16), and one whose cache starts
    // with a page-break flag (P17).
    let mut doc = document(1);
    let para = &mut doc.sections[0].paragraphs[0];
    let mut second = cached_line(0);
    second.text_start = 2;
    second.flags = 0x1;
    para.line_segs = vec![cached_line(0), second];
    let (x, _, f) = para0_origin(&doc, front((PAGE, START), (PAGE, START)));
    assert!((x - f.left).abs() < 0.02, "P16 crossing paragraph: x {x}");

    let mut doc = document(1);
    let mut first = cached_line(0);
    first.flags = 0x1;
    doc.sections[0].paragraphs[0].line_segs = vec![first];
    let (x, _, f) = para0_origin(&doc, front((PAGE, START), (PAGE, START)));
    assert!((x - f.left).abs() < 0.02, "P17 break flag on line 0: x {x}");
}

#[test]
fn main_p18_after_a_table_splits_across_pages() {
    // A 200-row table splits across pages; the picture after it in the same paragraph keeps
    // main's placement, because the anchor no longer describes the page it lands on.
    let mut md = String::from("| a | b |\n|---|---|\n");
    for i in 0..200 {
        md.push_str(&format!("| {i} | v |\n"));
    }
    let mut doc = hwp_convert::from_markdown(&md);
    doc.bin_streams.push(BinStream {
        name: "float-image".to_string(),
        data: vec![0; 16],
    });
    let host = doc.sections[0]
        .paragraphs
        .iter_mut()
        .find(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .expect("table paragraph");
    host.controls
        .push(Control::Picture(front((PAGE, START), (PAGE, START))));
    let f = frames(&doc);
    let list = layout(&doc);
    let (page, _, x, ..) = images(&list)[0];
    assert!(
        page > 0,
        "P18 setup: the table must split before the picture"
    );
    assert!((x - f.left).abs() < 0.02, "P18: x {x}");
}

#[test]
fn main_p17_an_empty_first_cached_line_creates_no_anchor() {
    // The first cached line holds no text (the next line starts at the same offset), so the
    // line loop skips it before the anchor is made and the picture keeps main's placement.
    let mut doc = document(1);
    let para = &mut doc.sections[0].paragraphs[0];
    para.line_segs = vec![cached_line(0), cached_line(1600)];
    para.controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 1);
    assert!(
        off_corner((img[0].2, img[0].3)),
        "P17 empty first cached line keeps main: {img:?}"
    );
}

#[test]
fn main_p18_after_a_table_moves_whole_to_the_next_page() {
    // An unsplittable table that does not fit the rest of page 1 moves whole to page 2; the
    // picture after it in the same paragraph keeps main's placement.
    let mut doc = document(31);
    let mut t = table(25000);
    t.attr = 0; // no page split: the table moves as one fragment
    let host = &mut doc.sections[0].paragraphs[30];
    host.controls.push(Control::Table(t));
    host.controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 1);
    assert!(
        img[0].0 > 0,
        "P18 setup: the table must move to the next page: {img:?}"
    );
    assert!(
        off_corner((img[0].2, img[0].3)),
        "P18 whole move keeps main: {img:?}"
    );
}

#[test]
fn main_p19_a_multi_column_section() {
    let mut doc = document(1);
    let para = &mut doc.sections[0].paragraphs[0];
    para.header.break_type |= 0x08; // a column break: the section is not one column throughout
    let (x, _, f) = para0_origin(&doc, front((PAGE, START), (PAGE, START)));
    assert!((x - f.left).abs() < 0.02, "P19: x {x}");
}

#[test]
fn q7_a_picture_in_a_body_table_cell_resolves_against_the_body_paragraph() {
    // Phase B (design-150 B1, row Q7; round 1 p12-13): a cell picture of a top-level body
    // paragraph resolves PARA against the outer body paragraph and the body column. This
    // replaces #152's main row P21.
    let mut doc = document(1);
    let mut t = table(8000);
    t.cells[0].paragraphs[0]
        .controls
        .push(Control::Picture(front((PARA_V, START), (PARA_H, START))));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(t));
    let f = frames(&doc);
    close(
        origin(&doc),
        (f.left + 10.0, f.top + 10.0),
        "Q7 cell picture PARA L/T",
    );
}

#[test]
fn main_f2_an_object_after_a_b20_picture_keeps_the_whole_paragraph_at_main() {
    let mut doc = document(1);
    let para = &mut doc.sections[0].paragraphs[0];
    para.controls
        .push(Control::Picture(front((PAGE, START), (PAGE, START))));
    para.controls.push(Control::Table(table(3000)));
    let (x, y, f) = {
        let f = frames(&doc);
        let (x, y) = origin(&doc);
        (x, y, f)
    };
    assert_main(x, y, &f, "F2 picture before a table");
}

#[test]
fn main_p25_a_zero_size_picture_is_omitted() {
    let mut pic = front((PAGE, START), (PAGE, START));
    pic.width = HwpUnit(0);
    let doc = with_pictures(1, 0, vec![pic]);
    assert!(images(&layout(&doc)).is_empty());
}

// ---- Segment output.

fn segment_rows(doc: &Document) -> (DisplayList, hwp_render::segment_map::SegmentMap) {
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    hwp_render::layout::layout_document_with_segments(doc, &mut store, &mut warns)
}

fn contains(outer: &hwp_render::segment_map::BoxPt, b: (f32, f32, f32, f32)) -> bool {
    outer.x0 <= b.0 + 0.01
        && outer.y0 <= b.1 + 0.01
        && outer.x1 + 0.01 >= b.2
        && outer.y1 + 0.01 >= b.3
}

#[test]
fn segments_a_front_picture_belongs_to_its_paragraph_row() {
    let doc = with_body_tables(with_pictures(3, 0, vec![front((PAGE, END), (PAGE, END))]));
    let (list, map) = segment_rows(&doc);
    let (_, _, x, y, w, h) = images(&list)[0];
    let paras: Vec<_> = map.rows.iter().filter(|r| r.kind == "para").collect();
    let owner: Vec<_> = paras
        .iter()
        .filter(|r| {
            r.bbox
                .as_ref()
                .is_some_and(|b| contains(b, (x, y, x + w, y + h)))
        })
        .collect();
    assert_eq!(
        owner.len(),
        1,
        "exactly one paragraph row holds the front picture: {paras:?}"
    );
    assert!(
        owner[0].id == paras[0].id,
        "the anchor paragraph owns it: {:?}",
        owner[0]
    );
}

#[test]
fn segments_b_a_behind_picture_shifts_no_other_row() {
    let behind = with_body_tables(with_pictures(
        3,
        1,
        vec![picture(placement(
            (PAGE, END),
            (PAGE, END),
            TextWrap::BehindText,
        ))],
    ));
    let front_doc = with_body_tables(with_pictures(3, 1, vec![front((PAGE, END), (PAGE, END))]));
    let (list, rows_behind) = segment_rows(&behind);
    let (_, rows_front) = segment_rows(&front_doc);
    let (_, index, x, y, w, h) = images(&list)[0];
    assert!(body_indices(&list, 0).iter().all(|&g| index < g));
    // Same flow, only the layer differs: every row is identical, and the anchor's row holds
    // the picture in both.
    assert_eq!(rows_behind.rows.len(), rows_front.rows.len());
    for (a, b) in rows_behind.rows.iter().zip(&rows_front.rows) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.item_count, b.item_count, "row {}", a.id);
        assert_eq!(a.bbox, b.bbox, "row {}", a.id);
    }
    let anchor = &rows_behind
        .rows
        .iter()
        .filter(|r| r.kind == "para")
        .nth(1)
        .unwrap();
    assert!(contains(
        anchor.bbox.as_ref().unwrap(),
        (x, y, x + w, y + h)
    ));
}

#[test]
fn segments_c_an_exhausted_budget_leaves_no_dangling_row() {
    // Every display-item limit from 1 up to the full count: layout stops at a different
    // object each time, sometimes with B20 pictures still queued in a layer, and every row the
    // recorder publishes must still describe items that exist on its page.
    let doc = with_body_tables(with_pictures(
        3,
        1,
        vec![
            front((PAGE, START), (PAGE, START)),
            picture(placement((PAGE, END), (PAGE, END), TextWrap::BehindText)),
        ],
    ));
    let full: usize = segment_rows(&doc)
        .0
        .pages
        .iter()
        .map(|p| p.items.len())
        .sum();
    let mut truncated = 0;
    for limit in 1..=full {
        let mut store = FontStore::new_isolated();
        let mut warns = RenderIssueAccumulator::new();
        warns.set_display_item_limit(limit);
        let (list, map) =
            hwp_render::layout::layout_document_with_segments(&doc, &mut store, &mut warns);
        truncated += usize::from(warns.display_item_budget_exceeded());
        for row in &map.rows {
            let page = list.pages.get(row.page).expect("row page exists");
            assert!(
                row.item_count <= page.items.len(),
                "limit {limit}: row {row:?} counts more items than its page holds"
            );
        }
    }
    assert!(truncated > 0, "some limit must stop the layout");
}

#[test]
fn segments_c_a_captioned_picture_keeps_its_image_before_its_caption() {
    // The budget charges the image before its bottom caption, as main does: the smallest
    // display-item limit that draws the image is the same with and without a caption whose
    // paragraph draws items (a filled table).
    fn first_limit_with_image(doc: &Document) -> usize {
        (1..=4096)
            .find(|&limit| {
                let mut store = FontStore::new_isolated();
                let mut warns = RenderIssueAccumulator::new();
                warns.set_display_item_limit(limit);
                let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
                !images(&list).is_empty()
            })
            .expect("the image draws under some limit")
    }
    let bare = with_body_tables(with_pictures(
        1,
        0,
        vec![front((PAGE, START), (PAGE, START))],
    ));
    let mut captioned = bare.clone();
    let fill = BorderFillId(captioned.header.border_fills.len() as u16);
    let mut cap = caption(CaptionSide::Bottom, 850);
    let mut t = table(2000);
    t.border_fill = fill;
    t.cells[0].border_fill = fill;
    cap.paragraphs[0].controls.push(Control::Table(t));
    let Control::Picture(pic) = captioned.sections[0].paragraphs[0]
        .controls
        .last_mut()
        .unwrap()
    else {
        unreachable!("with_pictures pushes the picture last")
    };
    pic.caption = Some(cap);
    let caption_items = {
        let full = layout(&captioned);
        let plain = layout(&bare);
        full.pages[0].items.len() - plain.pages[0].items.len()
    };
    assert!(caption_items > 0, "setup: the caption draws items");
    assert_eq!(
        first_limit_with_image(&captioned),
        first_limit_with_image(&bare),
        "the caption must not take the image's display item"
    );
}

#[test]
fn segments_c_a_bottom_aligned_captioned_picture_keeps_its_image_with_one_item_left() {
    // PAGE BOTTOM uses the caption height, so the caption is measured first. The measure is
    // held to the items left after the image, and the image still charges live before the
    // caption: with one item left the image draws, as on main.
    let mut bare = with_body_tables(with_pictures(1, 0, vec![front((PAGE, END), (PAGE, START))]));
    let before_picture = {
        let mut d = bare.clone();
        d.sections[0].paragraphs[0].controls.pop();
        layout(&d)
            .pages
            .iter()
            .map(|p| p.items.len())
            .sum::<usize>()
    };
    bare.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00ff_0000),
        ..Default::default()
    });
    let fill = BorderFillId(bare.header.border_fills.len() as u16);
    let mut cap = caption(CaptionSide::Bottom, 850);
    let mut t = table(2000);
    t.border_fill = fill;
    t.cells[0].border_fill = fill;
    cap.paragraphs[0].controls.push(Control::Table(t));
    let Control::Picture(pic) = bare.sections[0].paragraphs[0].controls.last_mut().unwrap() else {
        unreachable!("with_pictures pushes the picture last")
    };
    pic.caption = Some(cap);
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    warns.set_display_item_limit(before_picture + 1);
    let list = hwp_render::layout::layout_document(&bare, &mut store, &mut warns);
    assert_eq!(images(&list).len(), 1, "the image keeps the last item");
    assert!(warns.display_item_budget_exceeded(), "the caption runs out");
}

/// A native WMF with no drawing record: it draws no item.
fn empty_wmf() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&9u16.to_le_bytes());
    out.extend_from_slice(&0x0300u16.to_le_bytes());
    out.extend_from_slice(&(((18 + 6) / 2) as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn z3_an_empty_behind_wmf_leaves_the_page_order_as_main() {
    // A behind picture that draws nothing queues no layer entry, so the paragraph fills are
    // not hoisted and the page equals the same page without the picture.
    let base = with_background(with_body_tables(document(3)), 1, BG);
    let mut with_pic = base.clone();
    with_pic.sections[0].paragraphs[2]
        .controls
        .push(Control::Picture(picture(placement(
            (PAGE, START),
            (PAGE, START),
            TextWrap::BehindText,
        ))));
    for stream in &mut with_pic.bin_streams {
        if stream.name == "float-image" {
            stream.data = empty_wmf();
        }
    }
    let key = |list: &DisplayList| -> Vec<String> {
        list.pages[0]
            .items
            .iter()
            .map(|item| match item {
                Item::Glyphs { x, y, .. } => format!("g {x} {y}"),
                Item::Rect { x, y, w, h, fill } => format!("r {x} {y} {w} {h} {fill}"),
                Item::Image { x, y, .. } => format!("i {x} {y}"),
                other => format!("o {:?}", std::mem::discriminant(other)),
            })
            .collect()
    };
    let got = layout(&with_pic);
    assert!(
        images(&got).is_empty(),
        "setup: the empty WMF draws no raster"
    );
    assert!(
        !rect_indices(&got, 0, BG).is_empty(),
        "setup: P1 draws its background"
    );
    assert_eq!(key(&got), key(&layout(&base)));
}

/// A minimal native WMF: window 200 x 100, one polyline stroke with the default pen.
fn stroke_wmf() -> Vec<u8> {
    let mut recs = Vec::new();
    let mut rec = |func: u16, params: &[i16]| {
        recs.extend_from_slice(&(3 + params.len() as u32).to_le_bytes());
        recs.extend_from_slice(&func.to_le_bytes());
        for p in params {
            recs.extend_from_slice(&p.to_le_bytes());
        }
    };
    rec(0x020B, &[0, 0]); // SetWindowOrg
    rec(0x020C, &[100, 200]); // SetWindowExt (y, x)
    rec(0x0325, &[2, 10, 10, 190, 90]); // Polyline, two points
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&9u16.to_le_bytes());
    out.extend_from_slice(&0x0300u16.to_le_bytes());
    out.extend_from_slice(&(((18 + recs.len() + 6) / 2) as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&recs);
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn segments_c_a_captioned_wmf_keeps_its_stroke_before_its_caption() {
    // A native WMF draws its own items. As on main they come before the bottom caption's, so
    // the smallest display-item limit that draws the stroke does not grow with a caption.
    fn first_limit_with_stroke(doc: &Document) -> usize {
        (1..=4096)
            .find(|&limit| {
                let mut store = FontStore::new_isolated();
                let mut warns = RenderIssueAccumulator::new();
                warns.set_display_item_limit(limit);
                let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
                list.pages
                    .iter()
                    .any(|p| p.items.iter().any(|i| matches!(i, Item::Path { .. })))
            })
            .expect("the stroke draws under some limit")
    }
    let mut bare = with_pictures(1, 0, vec![front((PAGE, START), (PAGE, START))]);
    for stream in &mut bare.bin_streams {
        if stream.name == "float-image" {
            stream.data = stroke_wmf();
        }
    }
    let mut captioned = bare.clone();
    captioned.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00ff_0000),
        ..Default::default()
    });
    let fill = BorderFillId(captioned.header.border_fills.len() as u16);
    let mut cap = caption(CaptionSide::Bottom, 850);
    let mut t = table(2000);
    t.border_fill = fill;
    t.cells[0].border_fill = fill;
    cap.paragraphs[0].controls.push(Control::Table(t));
    let Control::Picture(pic) = captioned.sections[0].paragraphs[0]
        .controls
        .last_mut()
        .unwrap()
    else {
        unreachable!("with_pictures pushes the picture last")
    };
    pic.caption = Some(cap);
    let paths = |doc: &Document| {
        layout(doc).pages[0]
            .items
            .iter()
            .filter(|i| matches!(i, Item::Path { .. }))
            .count()
    };
    assert!(paths(&bare) > 0, "setup: the WMF draws a stroke");
    assert!(
        layout(&captioned).pages[0].items.len() > layout(&bare).pages[0].items.len(),
        "setup: the caption draws items"
    );
    assert_eq!(
        first_limit_with_stroke(&captioned),
        first_limit_with_stroke(&bare),
        "the caption must not take the WMF's display items"
    );
}

/// A paragraph background (solid `color`) for paragraph `at`.
fn with_background(mut doc: Document, at: usize, color: u32) -> Document {
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(color),
        ..Default::default()
    });
    let fill = doc.header.border_fills.len() as u16;
    let current = doc.sections[0].paragraphs[at].para_shape.0 as usize;
    let mut shape = doc.header.para_shapes[current].clone();
    shape.border_fill_id = fill;
    doc.header.para_shapes.push(shape);
    let id = (doc.header.para_shapes.len() - 1) as u16;
    doc.sections[0].paragraphs[at].para_shape = hwp_model::ParaShapeId(id);
    doc
}

fn rect_indices(list: &DisplayList, page: usize, color: u32) -> Vec<usize> {
    list.pages[page]
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches!(item, Item::Rect { fill, .. } if *fill == color))
        .map(|(i, _)| i)
        .collect()
}

const BG: u32 = 0x0000_ff00;

#[test]
fn z3_behind_pictures_paint_below_every_paragraph_background() {
    // P0 has no background, P1 an opaque one, and P2 anchors a behind picture: the picture
    // paints below P1's fill, as in Hangul (#992), and below every other body item.
    let doc = with_background(
        with_body_tables(with_pictures(
            3,
            2,
            vec![picture(placement(
                (PAGE, START),
                (PAGE, START),
                TextWrap::BehindText,
            ))],
        )),
        1,
        BG,
    );
    let list = layout(&doc);
    let fills = rect_indices(&list, 0, BG);
    assert!(!fills.is_empty(), "setup: P1 draws its background");
    let (_, index, ..) = images(&list)[0];
    assert!(
        fills.iter().all(|&f| index < f),
        "Z3: picture {index} below backgrounds {fills:?}"
    );
    let body: Vec<usize> = body_indices(&list, 0)
        .into_iter()
        .filter(|i| !fills.contains(i))
        .collect();
    assert!(
        !body.is_empty() && body.iter().all(|&b| index < b),
        "Z3: picture {index} below body {body:?}"
    );
}

/// A shaded paragraph that continues onto a second page keeps its shading above a behind
/// picture there too (#992).
#[test]
fn z3_a_background_continued_on_the_next_page_paints_above_a_behind_picture() {
    // The shaded paragraph's second cached line opens the next page, where P1 anchors the
    // picture.
    let mut doc = with_background(document(3), 0, BG);
    let mut second = cached_line(0);
    second.text_start = 2;
    second.flags = 0x1;
    doc.sections[0].paragraphs[0].line_segs = vec![cached_line(0), second];
    doc.sections[0].paragraphs[1].line_segs = vec![cached_line(1600)];
    doc.sections[0].paragraphs[2].line_segs = vec![cached_line(3200)];
    let list = layout(&layered(&doc, 1, TextWrap::BehindText));
    assert_eq!(
        rect_indices(&list, 0, BG).len(),
        1,
        "setup: the first slice"
    );
    let (page, picture, ..) = images(&list)[0];
    assert_eq!(page, 1, "setup: the picture is on the second page");
    let fills = rect_indices(&list, 1, BG);
    assert_eq!(fills.len(), 1, "setup: the continued slice");
    assert!(
        picture < fills[0],
        "picture {picture}, background {fills:?}"
    );
}

/// The same for a paragraph that continues in the right column of a two-column body (#992).
#[test]
fn z3_a_background_continued_in_the_next_column_paints_above_a_behind_picture() {
    // Paragraph 4 starts in the left column and its second saved line opens the right one;
    // paragraph 5 stands under that line and its picture reaches up over it.
    let mut doc = with_background(mid_page_switch(&[0, 1600, 1600]), 4, BG);
    let mut second = saved_line(0, 20000);
    second.text_start = 2;
    doc.sections[0].paragraphs[4].line_segs.push(second);
    let mut pic = picture(placement(
        (PARA_V, START),
        (PARA_H, START),
        TextWrap::BehindText,
    ));
    pic.vert_offset = -1000;
    doc.sections[0].paragraphs[5]
        .controls
        .push(Control::Picture(pic));
    let list = layout(&doc);
    let (page, picture, x, y, w, h) = images(&list)[0];
    let slices: Vec<(usize, f32, f32, f32, f32)> = rect_indices(&list, page, BG)
        .into_iter()
        .map(|i| match &list.pages[page].items[i] {
            Item::Rect { x, y, w, h, .. } => (i, *x, *y, *w, *h),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(slices.len(), 2, "setup: one slice in each column");
    let (left, right) = (slices[0], slices[1]);
    assert!(
        left.1 + left.3 < right.1,
        "setup: the slices stand in two columns: {slices:?}"
    );
    assert!(
        x < right.1 + right.3 && right.1 < x + w && y < right.2 + right.4 && right.2 < y + h,
        "setup: the picture covers the continued slice: {x} {y} {w} {h}, {right:?}"
    );
    assert!(
        slices.iter().all(|s| picture < s.0),
        "picture {picture}, backgrounds {slices:?}"
    );
}

/// A behind picture on the page moves the paragraph backgrounds below every body item, so a
/// shape in front of the text that an earlier paragraph drew directly stays visible (#992).
#[test]
fn z3_a_shape_of_an_earlier_paragraph_stays_above_a_later_background() {
    let mut doc = with_background(document(3), 1, BG);
    // Drawn where its paragraph is laid out, not in the front layer.
    let shape = hwp5_gso((PARA_V, START), (PARA_H, START), W_FRONT, false);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(shape));
    let list = layout(&layered(&doc, 2, TextWrap::BehindText));
    let (page, picture, ..) = images(&list)[0];
    assert_eq!(page, 0, "setup: everything is on one page");
    let fills = rect_indices(&list, 0, BG);
    let shape = list.pages[0]
        .items
        .iter()
        .position(|item| matches!(item, Item::Path { .. }))
        .expect("setup: the shape draws");
    assert_eq!(fills.len(), 1, "setup: the background draws");
    assert!(
        picture < fills[0] && fills[0] < shape,
        "picture {picture}, background {fills:?}, shape {shape}"
    );
}

/// The page that continues a BEHIND_TEXT table keeps the order it had before #992, which
/// measured pictures only: paragraph backgrounds, the table, body pictures behind the text,
/// header pictures. With or without paragraph backgrounds, the table never covers a picture.
#[test]
fn z3_a_page_with_a_carried_behind_table_keeps_its_order() {
    let behind = |size: i32, rel: (u8, u8)| {
        let mut pic = picture(placement(rel, rel, TextWrap::BehindText));
        pic.width = HwpUnit(size);
        Control::Picture(pic)
    };
    const BODY: i32 = 3000;
    const HEADER: i32 = 4000;
    for shaded in [true, false] {
        let mut doc = crossing_doc(400, 30.0, 100.0, W_BEHIND, &[]);
        for at in 11..400 {
            doc.sections[0].paragraphs[at].controls = vec![behind(BODY, (PAGE, START))];
            if shaded {
                doc = with_background(doc, at, BG);
            }
        }
        let mut header = Paragraph::default();
        header.controls.push(behind(HEADER, (PAPER, START)));
        push_ctrl(
            &mut doc.sections[0].paragraphs[0],
            16,
            *b"head",
            Control::Generic(list_control(*b"head", vec![header])),
        );
        let list = layout(&doc);
        let page = CROSS_PAGE + 1;
        // The left column resolves no anchor (P19): its pictures stand in the flow, at their own
        // places, so only the pictures at the page's corner are in the layer.
        let sized = |size: i32| -> Vec<usize> {
            let of_size: Vec<_> = images(&list)
                .into_iter()
                .filter(|&(p, _, _, _, w, _)| p == page && (w - size as f32 / 100.0).abs() < 0.1)
                .collect();
            let corner = of_size.iter().map(|&(_, _, x, ..)| x).fold(0.0, f32::max);
            let layer = of_size.iter().filter(|&&(_, _, x, ..)| x == corner);
            layer.map(|&(_, index, ..)| index).collect()
        };
        let fills = rect_indices(&list, page, BG);
        let table = rect_indices(&list, page, CROSS_FILL);
        let (body, headers) = (sized(BODY), sized(HEADER));
        assert_eq!(!fills.is_empty(), shaded, "setup: backgrounds {fills:?}");
        assert!(
            !table.is_empty() && !body.is_empty() && headers.len() == 1,
            "setup: table {table:?}, body {body:?}, header {headers:?}"
        );
        let order = [&fills, &table, &body, &headers];
        let drawn: Vec<usize> = order.into_iter().flatten().copied().collect();
        assert!(
            drawn.windows(2).all(|w| w[0] < w[1]),
            "shaded {shaded}: backgrounds {fills:?}, table {table:?}, body {body:?}, \
             header {headers:?}"
        );
    }
}

/// A continuation that draws nothing has no order to keep: the backgrounds of its page paint above
/// the behind pictures of the body and the header, as on every other page (#992).
#[test]
fn z3_a_carried_behind_table_that_draws_nothing_keeps_no_order() {
    let behind = |size: i32, rel: (u8, u8)| {
        let mut pic = picture(placement(rel, rel, TextWrap::BehindText));
        pic.width = HwpUnit(size);
        Control::Picture(pic)
    };
    let mut doc = crossing_doc(400, 30.0, 100.0, W_BEHIND, &[]);
    let Control::Table(table) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
        unreachable!()
    };
    table.border_fill = BorderFillId(1);
    table.cells[0].border_fill = BorderFillId(1);
    for at in 11..400 {
        doc.sections[0].paragraphs[at].controls = vec![behind(3000, (PAGE, START))];
        doc = with_background(doc, at, BG);
    }
    let mut header = Paragraph::default();
    header.controls.push(behind(4000, (PAPER, START)));
    push_ctrl(
        &mut doc.sections[0].paragraphs[0],
        16,
        *b"head",
        Control::Generic(list_control(*b"head", vec![header])),
    );
    let (list, map) = segment_rows(&doc);
    let page = CROSS_PAGE + 1;
    // The blank rest still has its row on the page: the same cell, without a box.
    let cells = |page: usize| -> Vec<_> {
        let rows = map.page(page).filter(|row| row.kind == "cell");
        rows.map(|row| (row.id.clone(), row.bbox.is_some()))
            .collect()
    };
    let carried = cells(page);
    assert!(
        carried.len() == 1 && !carried[0].1,
        "the carried cell has one row without a box: {carried:?}"
    );
    assert!(
        cells(CROSS_PAGE).iter().any(|cell| cell.0 == carried[0].0),
        "the carried cell keeps its id"
    );
    let fills = rect_indices(&list, page, BG);
    let sized = |size: f32| -> Vec<(usize, f32)> {
        let all = images(&list).into_iter();
        all.filter(|&(p, _, _, _, w, _)| p == page && (w - size).abs() < 0.1)
            .map(|(_, index, x, ..)| (index, x))
            .collect()
    };
    let headers = sized(40.0);
    let body = sized(30.0);
    // As above, the pictures of the left column stand in the flow.
    let corner = body.iter().map(|b| b.1).fold(0.0, f32::max);
    let layer = body.iter().filter(|b| b.1 == corner).chain(&headers);
    let layer: Vec<usize> = layer.map(|&(index, _)| index).collect();
    assert!(
        headers.len() == 1 && layer.len() > 1 && !fills.is_empty(),
        "setup: pictures {layer:?}, backgrounds {fills:?}"
    );
    assert!(
        layer.iter().max() < fills.iter().min(),
        "pictures {layer:?}, backgrounds {fills:?}"
    );
}

/// Behind-text pictures of the body, the header (`head`) and the footer (`foot`) on one page whose
/// second paragraph has a background. The picture at `index` is `30 + 5 * index` pt wide.
/// `caption` is `None` without one, `Some(false)` for a blank one and `Some(true)` for one that
/// draws a table filled with [`CAPTION`].
fn behind_pictures(pictures: &[(&[u8; 4], Option<bool>)]) -> Document {
    let mut doc = document(3);
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(CAPTION),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    for (index, &(place, caption_draws)) in pictures.iter().enumerate() {
        let paper = placement((PAPER, START), (PAPER, START), TextWrap::BehindText);
        let mut pic = picture(paper);
        pic.width = HwpUnit(3000 + 500 * index as i32);
        pic.caption = caption_draws.map(|draws| {
            let mut cap = caption(CaptionSide::Bottom, 850);
            if draws {
                let mut t = table(2000);
                t.border_fill = fill;
                t.cells[0].border_fill = fill;
                cap.paragraphs[0].controls.push(Control::Table(t));
            }
            cap
        });
        let pic = Control::Picture(pic);
        if place == b"body" {
            doc.sections[0].paragraphs[2].controls.push(pic);
            continue;
        }
        let mut para = Paragraph::default();
        para.controls.push(pic);
        push_ctrl(
            &mut doc.sections[0].paragraphs[0],
            16,
            *place,
            Control::Generic(list_control(*place, vec![para])),
        );
    }
    with_background(doc, 1, BG)
}

const CAPTION: u32 = 0x00ff_0000;

#[test]
fn z3_a_drawn_caption_keeps_the_order_of_its_pictures() {
    // Hangul's order of a caption against a paragraph background is not measured (#992), so a
    // picture that draws one stays above the backgrounds, with every picture after it. The ones
    // before it stay below.
    const S: usize = usize::MAX;
    const DRAWN: Option<bool> = Some(true);
    let order = |pictures: &[(&[u8; 4], Option<bool>)]| {
        let list = layout(&behind_pictures(pictures));
        assert_eq!(
            !rect_indices(&list, 0, CAPTION).is_empty(),
            pictures.iter().any(|p| p.1 == DRAWN),
            "setup: only a caption with a table draws"
        );
        let mut found: Vec<(usize, usize)> = images(&list)
            .iter()
            .map(|i| (i.1, ((i.4 - 30.0) / 5.0).round() as usize))
            .collect();
        assert_eq!(found.len(), pictures.len(), "setup: every picture draws");
        found.push((rect_indices(&list, 0, BG)[0], S));
        found.sort_unstable();
        found.into_iter().map(|f| f.1).collect::<Vec<_>>()
    };
    let (body, head, foot) = (b"body", b"head", b"foot");
    assert_eq!(order(&[(body, None), (head, None)]), [0, 1, S]);
    assert_eq!(
        order(&[(body, Some(false)), (head, Some(false))]),
        [0, 1, S],
        "blank captions"
    );
    assert_eq!(order(&[(body, DRAWN), (head, None)]), [S, 0, 1]);
    assert_eq!(order(&[(body, None), (head, DRAWN)]), [0, S, 1]);
    // Only the picture with the caption and what follows it go above the background.
    assert_eq!(
        order(&[(body, None), (body, DRAWN), (body, None), (head, None)]),
        [0, S, 1, 2, 3]
    );
    assert_eq!(
        order(&[(body, None), (head, None), (foot, DRAWN)]),
        [0, 1, S, 2]
    );
    assert_eq!(
        order(&[(body, None), (head, DRAWN), (foot, None)]),
        [0, S, 1, 2]
    );
}

/// The pictures of the header and footer belong to no segment, wherever they go among the behind
/// pictures and the backgrounds of the body: no row changes when they come or go.
#[test]
fn z3_header_and_footer_pictures_change_no_row() {
    for body in [None, Some(true)] {
        let plain = [(b"body", None), (b"body", body)];
        let rows = |more: &[(&[u8; 4], Option<bool>)]| {
            let pictures = [&plain[..], more].concat();
            let (list, map) = segment_rows(&with_inline_equation(behind_pictures(&pictures), 1));
            assert_eq!(images(&list).len(), pictures.len(), "setup: all draw");
            // The hash that opens an id covers the controls the first paragraph holds.
            let mut rows = map.rows;
            for row in &mut rows {
                row.id = row.id.split_once('.').expect("hash.position").1.to_string();
            }
            rows
        };
        let without = rows(&[]);
        assert!(
            without.iter().any(|row| row.chars.is_some()),
            "setup has rows with text"
        );
        for (head, foot) in [(None, None), (None, Some(true)), (Some(true), None)] {
            assert_eq!(
                rows(&[(b"head", head), (b"foot", foot)]),
                without,
                "captions: body {body:?}, header {head:?}, footer {foot:?}"
            );
        }
    }
}

/// An inline equation without a stored size at the end of paragraph `at`: it draws an item with
/// source characters and needs no font.
fn with_inline_equation(mut doc: Document, at: usize) -> Document {
    let mut g = list_control(*b"eqed", Vec::new());
    g.paragraph_lists.clear();
    g.equation = Some(Box::new(hwp_model::Equation {
        script: "a over b".to_string(),
        inline: true,
        ..hwp_model::Equation::default()
    }));
    push_ctrl(
        &mut doc.sections[0].paragraphs[at],
        11,
        *b"eqed",
        Control::Generic(g),
    );
    doc
}

/// The rows of two documents that differ only in the picture's layer must match exactly: the
/// layer moves the picture, never what any row holds.
fn assert_same_rows(behind: &Document, front_doc: &Document, what: &str) {
    let (list, rows_behind) = segment_rows(behind);
    let (_, rows_front) = segment_rows(front_doc);
    assert!(!images(&list).is_empty(), "{what}: setup draws the picture");
    assert!(
        rows_behind.rows.iter().any(|row| row.chars.is_some()),
        "{what}: setup has rows with text"
    );
    assert_eq!(rows_behind, rows_front, "{what}");
}

/// Many behind pictures and background slices on one page: the layer flush puts every behind
/// picture at the head in document order, then the backgrounds, then the rest in its order, and
/// no row changes. The front-layer document is the reference order (the front
/// layer only appends), so this compares the page against the order it came from.
#[test]
fn z3_many_behind_pictures_and_fills_keep_the_reference_order_and_rows() {
    fn build(wrap: TextWrap) -> Document {
        let mut doc = with_body_tables(document(8));
        for at in (1..8).step_by(2) {
            doc = with_background(with_inline_equation(doc, at), at, BG);
        }
        for at in (0..8).step_by(2) {
            for k in 0..2 {
                let mut pic = picture(placement((PAGE, START), (PAGE, START), wrap));
                pic.horz_offset = 1000 * (at as i32 + k);
                doc.sections[0].paragraphs[at]
                    .controls
                    .push(Control::Picture(pic));
            }
        }
        doc
    }
    let behind = build(TextWrap::BehindText);
    let front_doc = build(TextWrap::InFrontOfText);
    let (list_b, _) = segment_rows(&behind);
    let (list_f, _) = segment_rows(&front_doc);
    assert_eq!(images(&list_b).len(), 8, "setup: eight pictures draw");
    assert_eq!(list_b.pages.len(), list_f.pages.len());
    for (page, (pb, pf)) in list_b.pages.iter().zip(&list_f.pages).enumerate() {
        let is_image = |item: &Item| matches!(item, Item::Image { .. });
        // Items have no Debug or PartialEq: identify each by its variant and position.
        let key = |item: &Item| match item {
            Item::Glyphs { x, y, .. } => format!("g {x} {y}"),
            Item::Rect { x, y, w, h, fill } => format!("r {x} {y} {w} {h} {fill}"),
            Item::Image { x, y, w, h, .. } => format!("i {x} {y} {w} {h}"),
            other => format!("o {:?}", std::mem::discriminant(other)),
        };
        let mut want: Vec<String> = pf.items.iter().filter(|i| is_image(i)).map(key).collect();
        let is_fill = |item: &Item| matches!(item, Item::Rect { fill, .. } if *fill == BG);
        want.extend(pf.items.iter().filter(|i| is_fill(i)).map(key));
        want.extend(
            pf.items
                .iter()
                .filter(|i| !is_image(i) && !is_fill(i))
                .map(key),
        );
        let got: Vec<String> = pb.items.iter().map(key).collect();
        assert_eq!(got, want, "page {page}: pictures, backgrounds, rest");
    }
    assert_same_rows(&behind, &front_doc, "many behind pictures and fills");
}

fn layered(doc: &Document, at: usize, wrap: TextWrap) -> Document {
    let mut doc = doc.clone();
    doc.sections[0].paragraphs[at]
        .controls
        .push(Control::Picture(picture(placement(
            (PAGE, END),
            (PAGE, END),
            wrap,
        ))));
    doc
}

#[test]
fn segments_d_a_behind_picture_stays_out_of_a_continued_paragraph() {
    // Page 2 opens with P0 continued from page 1 (its second cached line starts a page), and
    // P1 on page 2 anchors the picture.
    let mut doc = with_inline_equation(with_body_tables(document(2)), 0);
    doc = with_background(doc, 0, BG);
    let mut second = cached_line(0);
    second.text_start = 2;
    second.flags = 0x1;
    doc.sections[0].paragraphs[0].line_segs = vec![cached_line(0), second];
    doc.sections[0].paragraphs[1].line_segs = vec![cached_line(1600)];
    let behind = layered(&doc, 1, TextWrap::BehindText);
    let front_doc = layered(&doc, 1, TextWrap::InFrontOfText);
    let (list, _) = segment_rows(&behind);
    assert!(
        list.pages.len() > 1 && images(&list)[0].0 == 1,
        "setup: P0 continues onto page 2, where P1 anchors the picture"
    );
    assert_same_rows(&behind, &front_doc, "continued paragraph");
}

#[test]
fn segments_e_a_behind_picture_stays_out_of_a_first_paragraph_with_a_background() {
    // P0's fill and its table both sit on the page before P1's picture.
    let doc = with_inline_equation(with_body_tables(document(3)), 0);
    let doc = with_background(doc, 0, BG);
    assert_same_rows(
        &layered(&doc, 1, TextWrap::BehindText),
        &layered(&doc, 1, TextWrap::InFrontOfText),
        "first paragraph background",
    );
}

// ---- More main rows: nested contexts, charts and multi-column sections.

fn list_control(ctrl_id: [u8; 4], paragraphs: Vec<Paragraph>) -> GenericControl {
    GenericControl {
        ctrl_id,
        data: vec![0; 8],
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs,
        }],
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

fn push_ctrl(para: &mut Paragraph, code: u16, ctrl_id: [u8; 4], control: Control) {
    let index = para.controls.len() as u32;
    para.chars.push(HwpChar::ExtCtrl {
        code,
        ctrl_id,
        payload: vec![0; 12],
        ctrl_index: Some(index),
    });
    para.controls.push(control);
}

fn picture_para() -> Paragraph {
    let mut p = Paragraph::default();
    p.controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    p
}

fn off_corner((x, y): (f32, f32)) -> bool {
    (x - 10.0).abs() > 0.5 || (y - 10.0).abs() > 0.5
}

#[test]
fn main_p22_z6_header_footer_note_and_caption_pictures() {
    // A PAPER L/T 10 pt picture would land at (10, 10) under B20; in these contexts it keeps
    // main's flow placement, which never reaches the sheet's corner.
    for (code, ctrl_id) in [
        (16u16, *b"head"),
        (16, *b"foot"),
        (hwp_model::ctrl_char::FOOTNOTE_ENDNOTE, *b"fn  "),
    ] {
        let mut doc = document(1);
        push_ctrl(
            &mut doc.sections[0].paragraphs[0],
            code,
            ctrl_id,
            Control::Generic(list_control(ctrl_id, vec![picture_para()])),
        );
        let got = origin(&doc);
        assert!(
            off_corner(got),
            "P22 {}: picture at {got:?}",
            String::from_utf8_lossy(&ctrl_id)
        );
    }
    let mut doc = document(1);
    let mut t = table(2000);
    let mut cap = caption(CaptionSide::Bottom, 0);
    cap.paragraphs = vec![picture_para()];
    t.caption = Some(cap);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(t));
    let got = origin(&doc);
    assert!(off_corner(got), "P22 caption: picture at {got:?}");
}

fn chart_control(p: GsoPlacement) -> Control {
    Control::Generic(GenericControl {
        chart: Some(Box::new(Chart {
            description: None,
            placement: p,
            part_id: None,
            reversed_categories: false,
            data: Some(std::sync::Arc::new(ChartData {
                kind: ChartKind::Bar,
                title: String::new(),
                categories: Vec::new(),
                series: vec![ChartSeries {
                    name: String::new(),
                    values: vec![2.0, 6.0],
                    x_values: Vec::new(),
                    point_colors: Vec::new(),
                    point_labels: Default::default(),
                    data_labels: None,
                    color: Some("#173F73".into()),
                }],
                legend: ChartLegend::None,
                x_label: String::new(),
                stacking: Default::default(),
                data_labels: None,
                axes: None,
                gap_width_percent: None,
                y_label: String::new(),
            })),
        })),
        ..list_control(*b"chrt", Vec::new())
    })
}

fn chart_origin(doc: &Document) -> (f32, f32) {
    layout(doc).pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Rect { x, y, w, h, .. }
                if (*w - 60.0).abs() < 0.01 && (*h - 40.0).abs() < 0.01 =>
            {
                Some((*x, *y))
            }
            _ => None,
        })
        .expect("the chart frame must draw")
}

#[test]
fn p23_para_chart_uses_the_anchor_after_body_text() {
    let mut p = placement((PARA_V, START), (PARA_H, START), TextWrap::InFrontOfText);
    p.width = 6000;
    p.height = 4000;
    let mut doc = document(4);
    let want = probe_para_top(doc.clone(), 3);
    doc.sections[0].paragraphs[3]
        .controls
        .push(chart_control(p));
    close(
        chart_origin(&doc),
        (frames(&doc).left + 10.0, want + 10.0),
        "floats p10 chart",
    );
}

#[test]
fn p23_page_chart_uses_the_body_margins() {
    let mut p = placement((PAGE, START), (PAGE, START), TextWrap::InFrontOfText);
    p.width = 6000;
    p.height = 4000;
    let mut doc = document(4);
    doc.sections[0].paragraphs[3]
        .controls
        .push(chart_control(p));
    let f = frames(&doc);
    close(
        chart_origin(&doc),
        (f.left + 10.0, f.top + 10.0),
        "floats p11 chart",
    );
}

#[test]
fn p23_a_chart_with_unmeasured_wrap_keeps_its_raw_offsets() {
    let mut p = placement((PAGE, START), (PAGE, START), TextWrap::TopAndBottom);
    p.width = 6000;
    p.height = 4000;
    let mut doc = document(1);
    doc.sections[0].paragraphs[0]
        .controls
        .push(chart_control(p));
    assert_eq!(chart_origin(&doc), (10.0, 10.0));
}

fn column_def(count: u16) -> Control {
    Control::Generic(GenericControl {
        column_def: Some(ColumnDef {
            count,
            kind: 0,
            direction: 0,
            same_width: true,
            gap: 2268,
            widths: Vec::new(),
            gaps: Vec::new(),
            divider: None,
        }),
        ..list_control(*b"cold", Vec::new())
    })
}

#[test]
fn main_p19_after_the_measured_one_to_two_column_switch() {
    // #710's measured switch: one column at the section start, then an equal-width two-column
    // definition at an explicit page break. The body flow is in the active columns from there,
    // so a picture anchored after the switch keeps main's placement (P19). A gate that read
    // the section's first column definition (one column) would place it at the sheet corner.
    let mut doc = document(4);
    doc.sections[0].paragraphs[0].controls.push(column_def(1));
    doc.sections[0].paragraphs[1].controls.push(column_def(2));
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[3]
        .controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 1);
    assert!(
        off_corner((img[0].2, img[0].3)),
        "P19 after the switch keeps main: {img:?}"
    );
}

/// Every picture and every glyph run, by page and position.
fn placed(doc: &Document) -> Vec<String> {
    let list = layout(doc);
    let mut out = Vec::new();
    for (page, p) in list.pages.iter().enumerate() {
        for item in &p.items {
            match item {
                Item::Image { x, y, .. } => out.push(format!("{page} image {x:.2} {y:.2}")),
                Item::Glyphs { x, y, .. } => out.push(format!("{page} text {x:.2} {y:.2}")),
                _ => {}
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_left_column_picture_paragraph_starts_an_unplaced_picture_at_its_line() {
    // #880 lays a paragraph of nothing but floating pictures out as an empty one. In the left
    // column after the switch only a picture placed from its paragraph takes B20 (#730 L2). One
    // that names the paper or the page is drawn in the flow, from the line, exactly like a
    // picture with a wrap B20 never takes: it must not start below the empty line. The rows
    // before the picture also cross the column end, alone and in a kept group.
    let host = |rows: usize, keep: bool, lead: i32, (frame, size): (u8, i32), wrap: TextWrap| {
        let mut doc = document(rows + 4);
        doc.sections[0].paragraphs[0].controls.push(column_def(1));
        let mut kept = doc.header.para_shapes[0].clone();
        kept.attr1 |= 1 << 17;
        doc.header.para_shapes.push(kept);
        let kept = hwp_model::ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
        // An empty line is as tall as its own character size.
        let mut large = doc.header.char_shapes[0].clone();
        large.base_size = 2000;
        doc.header.char_shapes.push(large);
        let large = hwp_model::CharShapeId((doc.header.char_shapes.len() - 1) as u16);
        let mut first = doc.header.para_shapes[0].clone();
        first.spacing_top = lead;
        doc.header.para_shapes.push(first);
        let first = hwp_model::ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
        let paras = &mut doc.sections[0].paragraphs;
        paras[1].controls.push(column_def(2));
        paras[1].header.break_type |= 0x04;
        paras[1].para_shape = first;
        if keep {
            paras[rows + 1].para_shape = kept;
        }
        let mut pic = picture(placement((frame, START), (frame, START), wrap));
        pic.height = HwpUnit(size);
        paras[rows + 2].char_shape_runs = vec![(0, large)];
        paras[rows + 2].chars.clear();
        push_ctrl(
            &mut paras[rows + 2],
            hwp_model::ctrl_char::OBJECT,
            *b"gso ",
            Control::Picture(pic),
        );
        doc
    };
    let mut checked = 0;
    for (rows, keep, lead) in (1..60)
        .flat_map(|rows| [false, true].map(|keep| (rows, keep)))
        .flat_map(|(rows, keep)| (0..5).map(move |step| (rows, keep, step * 700)))
    {
        // A picture taller than its line, and one the line outgrows.
        for pic in [(PAPER, SIZE), (PAGE, SIZE), (PAPER, 100)] {
            let square = host(rows, keep, lead, pic, TextWrap::Square);
            // In the right column the picture takes its anchor and leaves the flow.
            if origin(&square).0 > frames(&square).paper_w / 2.0 {
                continue;
            }
            let flow = placed(&square);
            for wrap in [TextWrap::InFrontOfText, TextWrap::BehindText] {
                checked += 1;
                assert_eq!(
                    placed(&host(rows, keep, lead, pic, wrap)),
                    flow,
                    "rows {rows} keep {keep} lead {lead} {pic:?} {wrap:?}"
                );
            }
        }
    }
    assert!(checked > 0, "no picture stayed in the left column");
}

#[test]
fn main_p19_multi_column_definitions() {
    // A two-column definition in the first paragraph: the whole section keeps main.
    let mut doc = document(1);
    doc.sections[0].paragraphs[0].controls.push(column_def(2));
    let (x, _, f) = para0_origin(&doc, front((PAGE, START), (PAGE, START)));
    assert!((x - f.left).abs() < 0.02, "P19 two columns: x {x}");
    // A mid-section change to two columns: paragraphs before it keep B20, those from it on
    // keep main.
    // Layout reads the section's first definition (one column here), as the probe floats.hwpx
    // does before its two-column page.
    let mut doc = document(3);
    doc.sections[0].paragraphs[0].controls.push(column_def(1));
    doc.sections[0].paragraphs[1].controls.push(column_def(2));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    doc.sections[0].paragraphs[2]
        .controls
        .push(Control::Picture(front((PAPER, START), (PAPER, START))));
    let img = images(&layout(&doc));
    assert_eq!(img.len(), 2);
    // The main-placed picture paints in the flow, the B20 one in the front layer after it.
    let b20: Vec<_> = img.iter().filter(|i| !off_corner((i.2, i.3))).collect();
    assert_eq!(
        b20.len(),
        1,
        "P19: only the picture before the change takes B20: {img:?}"
    );
    let before = images(&layout(&{
        let mut d = doc.clone();
        d.sections[0].paragraphs[2].controls.pop();
        d
    }));
    close(
        (before[0].2, before[0].3),
        (10.0, 10.0),
        "P19 before the change",
    );
}

// ---- Rule B23 (#633 part 2, `design-150.md`): text boxes, shapes, equations and tables take
// ---- the same frames, alignment and offsets. On main every one of them sat at its raw
// ---- offsets read as PAPER LEFT/TOP (tables in the flow), so each position test fails there.

/// The object-common attribute word (HWP 5.0 §4.3.9.1 table 70): vertical relation bits 3-4,
/// vertical alignment 5-7, horizontal relation 8-9, horizontal alignment 10-12, wrap 21-23.
fn common_attr(vert: (u8, u8), horz: (u8, u8), wrap: u32) -> u32 {
    (u32::from(vert.0) << 3)
        | (u32::from(vert.1) << 5)
        | (u32::from(horz.0) << 8)
        | (u32::from(horz.1) << 10)
        | (wrap << 21)
}

/// HWP5 wrap codes (bits 21-23).
const W_SQUARE: u32 = 0;
const W_BEHIND: u32 = 2;
const W_FRONT: u32 = 3;

/// The 24-byte object-common prefix: attr, vertical/horizontal offset 10 pt, the size, z-order.
fn common_data(vert: (u8, u8), horz: (u8, u8), wrap: u32, w: i32, h: i32) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&common_attr(vert, horz, wrap).to_le_bytes());
    d.extend_from_slice(&1000i32.to_le_bytes());
    d.extend_from_slice(&1000i32.to_le_bytes());
    d.extend_from_slice(&w.to_le_bytes());
    d.extend_from_slice(&h.to_le_bytes());
    d.extend_from_slice(&0i32.to_le_bytes());
    d.extend_from_slice(&[0u8; 16]);
    d
}

/// A native rectangle component (SHAPE_COMPONENT 0x4C with an identity matrix and a stroke,
/// child SC_RECTANGLE 0x4F at 0,0 .. w,h), so its path starts at the object origin.
fn native_rect(w: i32, h: i32) -> hwp_model::OpaqueRecord {
    let mut style = vec![0u8; 140];
    style[0..4].copy_from_slice(b"cer$");
    style[4..8].copy_from_slice(b"cer$");
    style[52..60].copy_from_slice(&1.0f64.to_le_bytes()); // a
    style[84..92].copy_from_slice(&1.0f64.to_le_bytes()); // e
    style[104..108].copy_from_slice(&100i32.to_le_bytes()); // border width
    style[108..112].copy_from_slice(&1u32.to_le_bytes()); // solid line
    let mut rect = vec![0u8];
    for (x, y) in [(0, 0), (w, 0), (w, h), (0, h)] {
        rect.extend_from_slice(&i32::to_le_bytes(x));
        rect.extend_from_slice(&i32::to_le_bytes(y));
    }
    hwp_model::OpaqueRecord {
        tag: 0x4C,
        data: style,
        children: vec![hwp_model::OpaqueRecord {
            tag: 0x4F,
            data: rect,
            children: Vec::new(),
        }],
    }
}

/// An HWP5 drawing object: a text box when `text`, else a text-free shape.
fn hwp5_gso(vert: (u8, u8), horz: (u8, u8), wrap: u32, text: bool) -> GenericControl {
    let mut g = list_control(*b"gso ", vec![Paragraph::default()]);
    if !text {
        g.paragraph_lists.clear();
    }
    g.data = common_data(vert, horz, wrap, SIZE, SIZE);
    g.raw_children = vec![native_rect(SIZE, SIZE)];
    g
}

/// An HWPX shape (text box when `text`) with its own `hp:pos`, offsets 10 pt.
fn hwpx_shape(vert: (u8, u8), horz: (u8, u8), wrap: TextWrap, text: bool) -> GenericControl {
    let mut g = list_control(*b"rect", vec![Paragraph::default()]);
    if !text {
        g.paragraph_lists.clear();
    }
    g.data = Vec::new();
    g.gso_shapes = vec![hwp_model::ShapeGeom {
        placement: Some(placement(vert, horz, wrap)),
        kind: hwp_model::ShapeKind::Rect,
        x: 1000,
        y: 1000,
        w: SIZE,
        h: SIZE,
        points: Vec::new(),
        fill: 0x00CC_CCCC,
        fill_gradient: None,
        border_color: 0,
        border_width: 100,
        round_ratio: 0,
        border_style: 0,
        arrow_start: 0,
        arrow_end: 0,
        anchored: false,
        description: None,
        image_fill_dropped: false,
        text_margins: None,
        text_vert_align: None,
    }];
    g
}

/// The first path's start point on page 0: a rectangle's origin.
fn first_path_start(doc: &Document) -> (f32, f32) {
    layout(doc).pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            Item::Path { commands, .. } => match commands.first() {
                Some(hwp_render::display::PathCmd::MoveTo(x, y)) => Some((*x, *y)),
                _ => None,
            },
            _ => None,
        })
        .expect("the object draws a path")
}

fn with_control(paras: usize, control: Control) -> Document {
    let mut doc = document(paras);
    doc.sections[0].paragraphs[0].controls.push(control);
    doc
}

/// Every drawing-object kind with a rectangle outline, built for one placement.
fn shape_kinds(vert: (u8, u8), horz: (u8, u8), front: bool) -> Vec<(&'static str, Control)> {
    let (code, wrap) = if front {
        (W_FRONT, TextWrap::InFrontOfText)
    } else {
        (W_BEHIND, TextWrap::BehindText)
    };
    vec![
        (
            "HWP5 text box",
            Control::Generic(hwp5_gso(vert, horz, code, true)),
        ),
        (
            "HWP5 shape",
            Control::Generic(hwp5_gso(vert, horz, code, false)),
        ),
        (
            "HWPX text box",
            Control::Generic(hwpx_shape(vert, horz, wrap, true)),
        ),
        (
            "HWPX shape",
            Control::Generic(hwpx_shape(vert, horz, wrap, false)),
        ),
    ]
}

#[test]
fn b23_shapes_and_text_boxes_resolve_paper_and_para_frames() {
    // Round 4 (Q1, Q2) and round 5 T2a/T2b: a text box and a shape at the same position and
    // flow as a picture. PAPER R/B against the sheet; PARA R / PARA T against the anchor.
    for front in [true, false] {
        for (kind, control) in shape_kinds((PAPER, END), (PAPER, END), front) {
            let doc = with_control(1, control);
            let f = frames(&doc);
            close(
                first_path_start(&doc),
                (f.paper_w - 10.0 - S, f.paper_h - 10.0 - S),
                &format!("B23 {kind} PAPER R/B"),
            );
        }
        for (kind, control) in shape_kinds((PARA_V, START), (PARA_H, END), front) {
            let doc = with_control(1, control);
            let f = frames(&doc);
            close(
                first_path_start(&doc),
                (f.left + f.width - 10.0 - S, f.top + 10.0),
                &format!("B23 {kind} PARA R / PARA T"),
            );
        }
    }
}

#[test]
fn b23_para_center_and_bottom_resolve_as_top_for_every_kind() {
    for align in [CENTER, END] {
        for (kind, control) in shape_kinds((PARA_V, align), (PAGE, START), true) {
            let doc = with_control(1, control);
            let f = frames(&doc);
            close(
                first_path_start(&doc),
                (f.left + 10.0, f.top + 10.0),
                &format!("B23 {kind} PARA vert {align}"),
            );
        }
    }
}

#[test]
fn b23_a_text_box_bottom_caption_joins_the_aligned_extent() {
    // Round 5 R5-2 (T3a/T3b): PAGE BOTTOM 10 ends the caption, not the box, at the aligned edge.
    for text_box in [
        hwp5_gso((PAGE, END), (PAGE, START), W_FRONT, true),
        hwpx_shape((PAGE, END), (PAGE, START), TextWrap::InFrontOfText, true),
    ] {
        let bare = first_path_start(&with_control(1, Control::Generic(text_box.clone())));
        let mut captioned = text_box;
        captioned.caption = Some(caption(CaptionSide::Bottom, 850));
        let doc = with_control(1, Control::Generic(captioned));
        let f = frames(&doc);
        let (x, y) = first_path_start(&doc);
        assert!(
            (bare.1 - (f.bottom - 10.0 - S)).abs() < 0.02,
            "R5-2 bare {bare:?}"
        );
        assert!((x - (f.left + 10.0)).abs() < 0.02, "R5-2 caption x {x}");
        assert!(
            y <= bare.1 - 8.5 + 0.02,
            "R5-2 box top {y} must rise at least the 8.5 pt gap above {}",
            bare.1
        );
    }
}

/// The captured HWPX `hp:pos` element for these codes.
fn pos_xml(vert: (u8, u8), horz: (u8, u8)) -> String {
    let vrel = ["PAPER", "PAGE", "PARA"][usize::from(vert.0)];
    let hrel = ["PAPER", "PAGE", "COLUMN", "PARA"][usize::from(horz.0)];
    let valign = ["TOP", "CENTER", "BOTTOM"][usize::from(vert.1)];
    let halign = ["LEFT", "CENTER", "RIGHT"][usize::from(horz.1)];
    format!(
        "<hp:pos treatAsChar=\"0\" vertRelTo=\"{vrel}\" horzRelTo=\"{hrel}\" vertAlign=\"{valign}\" horzAlign=\"{halign}\" vertOffset=\"1000\" horzOffset=\"1000\"/>"
    )
}

/// A floating equation with its source wrap in the HWP5 attribute word or the HWPX start tag.
fn equation(vert: (u8, u8), horz: (u8, u8), hwpx: bool) -> Control {
    let mut g = list_control(*b"eqed", Vec::new());
    g.paragraph_lists.clear();
    let p = placement(vert, horz, TextWrap::Square);
    g.data = if hwpx {
        Vec::new()
    } else {
        common_data(vert, horz, W_FRONT, 4000, 2000)
    };
    g.equation = Some(Box::new(hwp_model::Equation {
        script: "a over b".to_string(),
        width: 4000,
        height: 2000,
        inline: false,
        x: 1000,
        y: 1000,
        placement: Some(p),
        raw_attrs: hwpx.then(|| "zOrder=\"0\" textWrap=\"IN_FRONT_OF_TEXT\"".to_string()),
        raw_props: if hwpx {
            vec![pos_xml(vert, horz)]
        } else {
            Vec::new()
        },
        ..hwp_model::Equation::default()
    }));
    Control::Generic(g)
}

/// The equation's drawn extent: the smallest x and y over its items on page 0.
fn ink_origin(doc: &Document) -> (f32, f32) {
    let mut min = (f32::MAX, f32::MAX);
    for item in &layout(doc).pages[0].items {
        let point = match item {
            Item::Path { commands, .. } => commands.iter().find_map(|c| match c {
                hwp_render::display::PathCmd::MoveTo(x, y) => Some((*x, *y)),
                _ => None,
            }),
            Item::Rect { x, y, .. } => Some((*x, *y)),
            Item::Glyphs { x, y, .. } => Some((*x, *y)),
            _ => None,
        };
        if let Some((x, y)) = point {
            min = (min.0.min(x), min.1.min(y));
        }
    }
    assert!(min.0 < f32::MAX, "the equation draws");
    min
}

#[test]
fn b23_equations_resolve_their_frames() {
    // The same equation at PAPER L/T and at PAGE L/T moves by exactly the body origin; at PARA
    // R it moves by the anchor's right edge. On main all three drew at the raw offsets.
    for hwpx in [false, true] {
        let paper = ink_origin(&with_control(
            1,
            equation((PAPER, START), (PAPER, START), hwpx),
        ));
        let doc = with_control(1, equation((PAGE, START), (PAGE, START), hwpx));
        let f = frames(&doc);
        let page = ink_origin(&doc);
        close(
            (page.0 - paper.0, page.1 - paper.1),
            (f.left, f.top),
            &format!("B23 equation PAGE vs PAPER (hwpx {hwpx})"),
        );
        let para = ink_origin(&with_control(
            1,
            equation((PARA_V, END), (PARA_H, END), hwpx),
        ));
        close(
            (para.0 - paper.0, para.1 - paper.1),
            (f.left + f.width - 20.0 - 40.0, f.top),
            &format!("B23 equation PARA R, PARA BOTTOM as TOP (hwpx {hwpx})"),
        );
    }
}

/// A one-cell floating HWP5 table (100 x 80 pt, taller than its 56.7 pt marker picture so the
/// measured row keeps the stored height) holding a main-placed marker picture.
fn float_table(vert: (u8, u8), horz: (u8, u8), wrap: u32) -> Table {
    float_table_h(vert, horz, wrap, 8000)
}

fn float_table_h(vert: (u8, u8), horz: (u8, u8), wrap: u32, height: i32) -> Table {
    let mut t = table(height);
    // As the HWP5 reader builds it: a placement with the relations and alignment, the wrap left
    // at its default, and the object-common header that holds the wrap.
    t.placement = Some(GsoPlacement {
        vert_rel_to: vert.0,
        vert_align: vert.1,
        horz_rel_to: horz.0,
        horz_align: horz.1,
        vert_offset: 1000,
        horz_offset: 1000,
        ..Default::default()
    });
    t.attr = 0;
    t.common_data = common_data(vert, horz, wrap, 10000, height);
    t.common_data.truncate(24);
    t.common_data.extend_from_slice(&[0u8; 16]); // zero outer margins and the rest
    t.cells[0].paragraphs[0]
        .controls
        .push(Control::Picture(picture(placement(
            (PARA_V, START),
            (PARA_H, START),
            TextWrap::Square,
        ))));
    t
}

fn marker(doc: &Document) -> (f32, f32) {
    origin(doc)
}

#[test]
fn b23_floating_tables_resolve_their_frames_and_take_no_flow() {
    // Round 4 Q4 (BEHIND) and round 5 R5-1 (IN_FRONT): a floating table outside B14/B16 sits
    // at its resolved origin and the following lines are not pushed.
    for wrap in [W_FRONT, W_BEHIND] {
        let top_left = marker(&with_control(
            2,
            Control::Table(float_table((PAGE, START), (PAGE, START), wrap)),
        ));
        let doc = with_control(
            2,
            Control::Table(float_table((PAGE, END), (PAGE, END), wrap)),
        );
        let f = frames(&doc);
        let bottom_right = marker(&doc);
        close(
            (bottom_right.0 - top_left.0, bottom_right.1 - top_left.1),
            (f.width - 20.0 - 100.0, f.bottom - f.top - 20.0 - 80.0),
            &format!("B23 table PAGE R/B vs PAGE L/T (wrap {wrap})"),
        );
        // The reference is the document without the table: the host paragraph's synthesized
        // line is the same either way, and on main the table pushed the next paragraph by its
        // height.
        let reference = probe_para_top(document(2), 1);
        let with = probe_para_top(doc, 1);
        assert!(
            (with - reference).abs() < 0.02,
            "B23 table (wrap {wrap}): next paragraph at {with}, without the table {reference}"
        );
    }
}

#[test]
fn main_b23_square_wrap_keeps_raw_offsets() {
    // Q3: other wraps place the same in Hancom, but their text flow is not modelled.
    for (kind, control) in [
        (
            "HWP5 shape",
            Control::Generic(hwp5_gso((PAGE, END), (PAGE, END), W_SQUARE, false)),
        ),
        (
            "HWPX shape",
            Control::Generic(hwpx_shape(
                (PAGE, END),
                (PAGE, END),
                TextWrap::Square,
                false,
            )),
        ),
    ] {
        close(
            first_path_start(&with_control(1, control)),
            (10.0, 10.0),
            &format!("main {kind} SQUARE"),
        );
    }
}

#[test]
fn main_b23_a_captioned_shape_aligned_to_the_bottom() {
    // Section 6: only pictures (P7) and text boxes (R5-2) measured a caption in the extent.
    let mut g = hwp5_gso((PAGE, END), (PAGE, START), W_FRONT, false);
    g.caption = Some(caption(CaptionSide::Bottom, 850));
    close(
        first_path_start(&with_control(1, Control::Generic(g))),
        (10.0, 10.0),
        "main captioned shape PAGE BOTTOM",
    );
}

#[test]
fn main_b23_a_table_crossing_the_body_bottom_or_owned_by_b14() {
    // Q9: a grid past the body bottom keeps main (in the flow, below the anchor line).
    let mut t = float_table((PAGE, END), (PAGE, START), W_FRONT);
    t.common_data[4..8].copy_from_slice(&(-2000i32).to_le_bytes());
    let doc = with_control(1, Control::Table(t));
    let f = frames(&doc);
    let (x, y) = marker(&doc);
    assert!(
        x < f.left + 10.0 && y < f.top + 30.0,
        "Q9 main: marker at ({x}, {y})"
    );
    // B14: PARA TOP with a COLUMN LEFT relation is rule B14's, untouched by B23: it still
    // clears the grid in the flow, so the next paragraph moves down with it.
    let doc = with_control(
        2,
        Control::Table(float_table((PARA_V, START), (COLUMN, START), W_FRONT)),
    );
    let next = probe_para_top(doc, 1);
    let without = probe_para_top(document(2), 1);
    assert!(
        next > without + 40.0,
        "B14 table must keep its flow: next paragraph {next}, without the table {without}"
    );
}

#[test]
fn main_b23_a_nested_shape_and_an_object_after_a_b23_object() {
    // Phase B (row Q7, round 3 N1): a shape in a body table cell resolves against the sheet like
    // a top-level one (this replaces phase A's nested main row).
    let mut t = table(8000);
    t.cells[0].paragraphs[0]
        .controls
        .push(Control::Generic(hwp5_gso(
            (PAPER, END),
            (PAPER, END),
            W_FRONT,
            false,
        )));
    let doc = with_control(1, Control::Table(t));
    let f = frames(&doc);
    assert!(
        path_starts(&doc)
            .iter()
            .any(|p| close_to(*p, (f.paper_w - 10.0 - S, f.paper_h - 10.0 - S))),
        "Q7 nested shape PAPER R/B: {:?}",
        path_starts(&doc)
    );
    // F2: an inline table after a B23 shape keeps the whole paragraph at main.
    let mut doc = with_control(
        1,
        Control::Generic(hwp5_gso((PAPER, END), (PAPER, END), W_FRONT, false)),
    );
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table(3000)));
    close(
        first_path_start(&doc),
        (10.0, 10.0),
        "F2 shape before a table",
    );
}

#[test]
fn main_b23_a_native_group_keeps_main() {
    // A floating HWP5 group (SC_CONTAINER) is a container: design-150 keeps it at main.
    let mut g = hwp5_gso((PAPER, END), (PAPER, END), W_FRONT, false);
    g.raw_children = vec![hwp_model::OpaqueRecord {
        tag: 0x56,
        data: Vec::new(),
        children: vec![native_rect(SIZE, SIZE)],
    }];
    close(
        first_path_start(&with_control(1, Control::Generic(g))),
        (10.0, 10.0),
        "main native group",
    );
}

#[test]
fn main_f2_a_linked_text_box_after_a_b20_picture() {
    // A linked text box (its text restarts its vertical position) keeps main, so F2 treats it as
    // an object that is not B20-capable: the picture before it keeps main too.
    let mut linked = hwp5_gso((PAPER, END), (PAPER, END), W_FRONT, true);
    let first = Paragraph {
        line_segs: vec![cached_line(2000)],
        ..Default::default()
    };
    let second = Paragraph {
        line_segs: vec![cached_line(0)],
        ..Default::default()
    };
    linked.paragraph_lists[0].paragraphs = vec![first, second];
    let mut doc = with_pictures(1, 0, vec![front((PAGE, START), (PAGE, START))]);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(linked));
    let f = frames(&doc);
    let (x, y) = origin(&doc);
    assert_main(x, y, &f, "F2 picture before a linked text box");
}

#[test]
fn main_b23_an_hwpx_equation_with_an_unnamed_position() {
    // vertAlign="RIGHT" is not a vertical name; the reader maps it to a code, B23 must not use it.
    let paper = ink_origin(&with_control(
        1,
        equation((PAPER, START), (PAPER, START), true),
    ));
    let Control::Generic(mut g) = equation((PAGE, END), (PAGE, START), true) else {
        unreachable!()
    };
    let eq = g.equation.as_mut().expect("equation");
    eq.raw_props = vec![pos_xml((PAGE, END), (PAGE, START)).replace("BOTTOM", "RIGHT")];
    close(
        ink_origin(&with_control(1, Control::Generic(g))),
        paper,
        "main HWPX equation vertAlign=RIGHT",
    );
}

// ---- Phase B (`design-150.md` section 4): nested objects (B1, row Q7), the one-to-two column
// ---- switch (B2, row Q8) and the three nits left open on #724 (B3).

fn close_to(got: (f32, f32), want: (f32, f32)) -> bool {
    (got.0 - want.0).abs() < 0.02 && (got.1 - want.1).abs() < 0.02
}

/// Every path's start point, on every page.
fn path_starts(doc: &Document) -> Vec<(f32, f32)> {
    layout(doc)
        .pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter_map(|item| match item {
            Item::Path { commands, .. } => match commands.first() {
                Some(hwp_render::display::PathCmd::MoveTo(x, y)) => Some((*x, *y)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// The nested kinds round 3/4 measured (Q7), each at PARA L/T 10,10.
fn nested_kinds() -> Vec<(&'static str, Control)> {
    let v = (PARA_V, START);
    let h = (PARA_H, START);
    vec![
        ("picture", Control::Picture(front(v, h))),
        (
            "HWP5 text box",
            Control::Generic(hwp5_gso(v, h, W_FRONT, true)),
        ),
        (
            "HWP5 shape",
            Control::Generic(hwp5_gso(v, h, W_FRONT, false)),
        ),
        (
            "HWPX text box",
            Control::Generic(hwpx_shape(v, h, TextWrap::InFrontOfText, true)),
        ),
        (
            "HWPX shape",
            Control::Generic(hwpx_shape(v, h, TextWrap::InFrontOfText, false)),
        ),
    ]
}

/// The object's resolved origin: the image for a picture, else a path that starts there.
fn nested_at(doc: &Document, kind: &str, want: (f32, f32)) -> bool {
    if kind == "picture" {
        images(&layout(doc))
            .iter()
            .any(|i| close_to((i.2, i.3), want))
    } else {
        path_starts(doc).iter().any(|p| close_to(*p, want))
    }
}

/// A floating text box (PAGE CENTER) whose own paragraph holds `inner`.
fn text_box_holding(inner: Control) -> Control {
    let mut outer = hwp5_gso((PAGE, CENTER), (PAGE, CENTER), W_FRONT, true);
    outer.paragraph_lists[0].paragraphs[0].controls.push(inner);
    Control::Generic(outer)
}

/// An inline table whose cell holds `inner`.
fn cell_holding(inner: Control) -> Control {
    let mut t = table(8000);
    t.cells[0].paragraphs[0].controls.push(inner);
    Control::Table(t)
}

#[test]
fn q7_nested_objects_resolve_para_against_the_outer_body_paragraph() {
    // Round 4 G14 and S4, round 3 N1 and N2, round 1 p12-13: an object in a table cell or a
    // text box of a top-level body paragraph sits at the body anchor paragraph plus its offsets
    // (95.04, 239.52 on the probes: body left + 10, anchor top + 10), not the cell or the box.
    for (holder, wrap) in [
        ("cell", cell_holding as fn(Control) -> Control),
        ("text box", text_box_holding),
    ] {
        for (kind, inner) in nested_kinds() {
            let doc = with_control(1, wrap(inner));
            let f = frames(&doc);
            assert!(
                nested_at(&doc, kind, (f.left + 10.0, f.top + 10.0)),
                "Q7 {kind} in a {holder}: not at the body anchor + 10"
            );
        }
    }
}

#[test]
fn q7_a_nested_floating_table_resolves_like_a_top_level_one() {
    // Round 4 S5/S6: a floating table in a cell or a text box sits at the body anchor paragraph
    // plus its offsets. Its marker picture sits inside the grid, just right of and below the
    // grid origin (body left + 10, anchor top + 10); in the flow it would start at the body left.
    for (holder, wrap) in [
        ("cell", cell_holding as fn(Control) -> Control),
        ("text box", text_box_holding),
    ] {
        let inner = Control::Table(float_table((PARA_V, START), (PARA_H, START), W_FRONT));
        let doc = with_control(1, wrap(inner));
        let f = frames(&doc);
        let img = images(&layout(&doc));
        assert!(
            img.iter().any(|i| {
                (f.left + 10.0..f.left + 20.0).contains(&i.2)
                    && (f.top + 10.0..f.top + 25.0).contains(&i.3)
            }),
            "Q7 table in a {holder}: marker {img:?} not inside a grid at the body anchor + 10"
        );
    }
}

#[test]
fn main_q7_nested_equations_headers_and_split_tables() {
    // A nested equation keeps main (round 4 G13: its ink was not isolated).
    let inner = equation((PAGE, START), (PAGE, START), false);
    let doc = with_control(1, cell_holding(inner));
    let nested = ink_origin(&doc);
    let paper = ink_origin(&with_control(
        1,
        cell_holding(equation((PAPER, START), (PAPER, START), false)),
    ));
    close(
        nested,
        paper,
        "main nested equation (raw offsets either way)",
    );
    // A table that splits across pages passes no anchor to its cells: the cell picture keeps
    // main in both the measure and the draw pass.
    let mut doc = document(1);
    let mut t = table(70000);
    t.cells[0].paragraphs[0]
        .controls
        .push(Control::Picture(front((PARA_V, START), (PARA_H, START))));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(t));
    let f = frames(&doc);
    let (x, y) = origin(&doc);
    assert!(
        !close_to((x, y), (f.left + 10.0, f.top + 10.0)),
        "main: a split table's cell picture must keep main: ({x}, {y})"
    );
}

/// Paragraphs `paras` after a measured one-to-two switch at paragraph 1, each holding `object`.
fn switched(paras: usize, object: impl Fn() -> Control) -> Document {
    let mut doc = document(paras);
    doc.sections[0].paragraphs[0].controls.push(column_def(1));
    doc.sections[0].paragraphs[1].controls.push(column_def(2));
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    for para in &mut doc.sections[0].paragraphs[2..] {
        para.controls.push(object());
    }
    doc
}

/// The right column's left edge after the switch: body left + column width + gap.
fn right_column_left(doc: &Document) -> f32 {
    let f = frames(doc);
    let gap = 2268.0 / 100.0;
    f.left + (f.width - gap) / 2.0 + gap
}

#[test]
fn q8_column_resolves_against_the_active_right_column_after_the_switch() {
    // Round 1 p14, round 3 N4 (pictures): after #713's measured one-to-two switch, COLUMN L
    // resolves against the active right column (309.0 + 10 on the probes). The left column has
    // no measurement and keeps main.
    let doc = switched(120, || {
        Control::Picture(front((PAGE, START), (COLUMN, START)))
    });
    let f = frames(&doc);
    let right = right_column_left(&doc);
    let img = images(&layout(&doc));
    assert!(
        img.iter()
            .any(|i| close_to((i.2, i.3), (right + 10.0, f.top + 10.0))),
        "Q8: no picture at the right column + 10: {:?}",
        &img[..img.len().min(6)]
    );
    assert!(
        !img.iter()
            .any(|i| close_to((i.2, i.3), (f.left + 10.0, f.top + 10.0))),
        "Q8: a left-column picture must keep main"
    );
}

/// #777 follow-up: a divider on the switched two-column definition is flow-neutral, so B22 still
/// applies (the COLUMN anchor resolves against the right column, as without a divider). #780
/// measured the divider in a text-only switched body; a body holding objects is unmeasured, so
/// the line stays unpainted there.
#[test]
fn b22_switch_with_a_divider_keeps_its_flow_and_paints_no_divider() {
    let picture = || Control::Picture(front((PAGE, START), (COLUMN, START)));
    let mut doc = switched(120, picture);
    let column = doc.sections[0].paragraphs[1]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Generic(g) => g.column_def.as_mut().filter(|c| c.count == 2),
            _ => None,
        })
        .expect("setup: the switched paragraph holds the two-column ColumnDef");
    column.divider = Some(hwp_model::BorderLine {
        line_type: 1,
        width: 1,
        color: 0,
    });
    let f = frames(&doc);
    let right = right_column_left(&doc);
    let img = images(&layout(&doc));
    assert!(
        img.iter()
            .any(|i| close_to((i.2, i.3), (right + 10.0, f.top + 10.0))),
        "B22 with a divider: no picture at the right column + 10: {:?}",
        &img[..img.len().min(6)]
    );
    let gap = 2268.0 / 100.0;
    let divider_x = f.left + (f.width - gap) / 2.0 + gap / 2.0;
    let painted = layout(&doc).pages.iter().any(|page| {
        page.items.iter().any(|item| match item {
            Item::Path { commands, .. } => matches!(commands.as_slice(),
                [hwp_render::display::PathCmd::MoveTo(x1, _), hwp_render::display::PathCmd::LineTo(x2, _)]
                if (x1 - x2).abs() < 0.01 && (x1 - divider_x).abs() < 0.1),
            _ => false,
        })
    });
    assert!(!painted, "no divider is painted inside the switched body");
}

/// Every drawn item's origin on every page: images, path starts, rectangles and glyph runs.
fn item_origins(doc: &Document) -> Vec<(f32, f32)> {
    layout(doc)
        .pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter_map(|item| match item {
            Item::Image { x, y, .. } | Item::Rect { x, y, .. } | Item::Glyphs { x, y, .. } => {
                Some((*x, *y))
            }
            Item::Path { commands, .. } => commands.iter().find_map(|c| match c {
                hwp_render::display::PathCmd::MoveTo(x, y) => Some((*x, *y)),
                _ => None,
            }),
            _ => None,
        })
        .collect()
}

/// Round 6 R6-1/R6-2 (#726), round 4 G16/G18: a floating text box, shape or equation after
/// #713's measured one-to-two switch takes no flow room, so the switch stays measured, and
/// COLUMN L resolves against the active right column (309.0 + 10 on the probe). On the fallback
/// path these objects drew at their raw offsets instead. Every paragraph after the switch holds
/// `object` at PAGE T / COLUMN L 10,10.
fn assert_q8_right_column(kind: &str, object: fn() -> Control) {
    let doc = switched(120, object);
    let f = frames(&doc);
    let want = (right_column_left(&doc) + 10.0, f.top + 10.0);
    let origins = item_origins(&doc);
    assert!(
        origins
            .iter()
            .any(|&(x, y)| (want.0 - 0.02..want.0 + 15.0).contains(&x)
                && (want.1 - 0.02..want.1 + 25.0).contains(&y)),
        "Q8 {kind}: nothing drawn at the right column + 10 ({want:?})"
    );
}

/// #730 probe L2: in a left-column paragraph after the switch, COLUMN L resolves against the
/// left column's left edge (85.0 + 10 on the probe), with PARA T (the relations L2 measured).
/// The vertical origin follows the anchor paragraph, so only the horizontal one is asserted;
/// main drew these objects at their raw offsets from the sheet (text boxes, shapes, equations)
/// or in the flow at the body left (tables).
fn assert_q8_left_column(kind: &str, object: fn() -> Control) {
    let doc = switched(60, object);
    let f = frames(&doc);
    let right = right_column_left(&doc);
    let origins = item_origins(&doc);
    assert!(
        origins
            .iter()
            .any(|&(x, _)| (f.left + 10.0 - 0.02..f.left + 25.0).contains(&x)),
        "L2 {kind}: nothing drawn at the left column + 10"
    );
    assert!(
        origins.iter().any(|&(x, _)| x >= right - 0.02),
        "L2 {kind}: the switched section must stay measured"
    );
}

/// PARA T, as the #730 probe measured in the left column.
const PV: (u8, u8) = (PARA_V, START);

/// A floating table at PARA T / COLUMN L 10 pt across and 100 pt above its anchor paragraph,
/// so its grid never reaches the body bottom (a crossing one keeps the section on the
/// fallback, Q9-2C), with or without its cell's marker picture.
fn lifted_table(wrap: u32, marker: bool) -> Control {
    let mut t = float_table(PV, SH, wrap);
    if let Some(p) = t.placement.as_mut() {
        p.vert_offset = -10000;
    }
    t.common_data[4..8].copy_from_slice(&(-10000i32).to_le_bytes());
    if !marker {
        t.cells[0].paragraphs[0].controls.clear();
    }
    Control::Table(t)
}

#[test]
fn l2_left_column_objects_resolve_against_the_left_column_after_the_switch() {
    for (kind, object) in [
        (
            "HWP5 text box",
            (|| Control::Generic(hwp5_gso(PV, SH, W_FRONT, true))) as fn() -> Control,
        ),
        ("HWP5 shape", || {
            Control::Generic(hwp5_gso(PV, SH, W_BEHIND, false))
        }),
        ("HWPX text box", || {
            Control::Generic(hwpx_shape(PV, SH, TextWrap::InFrontOfText, true))
        }),
        ("HWP5 equation", || equation(PV, SH, false)),
        ("floating table IN_FRONT", || lifted_table(W_FRONT, true)),
        ("floating table BEHIND", || lifted_table(W_BEHIND, true)),
        ("PARA L picture", || {
            Control::Picture(front(PV, (PARA_H, START)))
        }),
    ] {
        assert_q8_left_column(kind, object);
    }
}

#[test]
fn main_l2_a_left_column_page_relative_object_keeps_main() {
    // Ruling 2026-12-03: L2 measured COLUMN and PARA only, so a left-column text box at
    // PAGE T / COLUMN L keeps main (its raw offsets), not the left column + 10, page top + 10.
    // The right-column ones still resolve (round 6), so the section stays measured.
    let doc = switched(120, || {
        Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true))
    });
    let f = frames(&doc);
    let origins = item_origins(&doc);
    assert!(
        !origins
            .iter()
            .any(|&(x, y)| close_to((x, y), (f.left + 10.0, f.top + 10.0))),
        "main: a left-column PAGE-relative text box must keep main"
    );
    assert!(
        origins
            .iter()
            .any(|&(x, _)| x >= right_column_left(&doc) - 0.02),
        "the section stays measured"
    );
}

#[test]
fn main_l2_a_page_relative_floating_table_keeps_the_fallback() {
    // A floating table that keeps main flows, and in a left-column paragraph a PAGE-relative
    // one would (ruling 2026-12-03), so the switch admits only COLUMN/PARA tables.
    assert_switch_keeps_the_fallback(
        "a PAGE-relative floating table",
        Control::Table(float_table((PAGE, START), (COLUMN, START), W_FRONT)),
    );
}

#[test]
fn main_q9_a_switched_table_crossing_the_body_bottom_keeps_the_fallback() {
    // #730 Q9-2C-2/3: Hancom splits or moves a switched-body table that crosses the body
    // bottom, which is not modelled, so the whole section keeps the fallback (ruling
    // 2026-12-03). Paragraph 50 holds a 600 pt table at PARA/COLUMN L/T 10,10 (probe 2's
    // setup); the other paragraphs after
    // the switch hold picture probes. The reference is the same section forced onto the
    // fallback by a SQUARE shape in its last paragraph: every probe must match it. Laid out on
    // the measured path, the probes before the table would run in two columns.
    let build = |forced: bool| {
        let mut doc = switched(60, || Control::Picture(front(PV, (PARA_H, START))));
        let mut tall = float_table_h(PV, SH, W_FRONT, 60000);
        tall.cells[0].paragraphs[0].controls.clear();
        doc.sections[0].paragraphs[50].controls = vec![Control::Table(tall)];
        if forced {
            doc.sections[0].paragraphs[59].controls = vec![Control::Generic(hwp5_gso(
                (PAGE, START),
                (COLUMN, START),
                W_SQUARE,
                false,
            ))];
        }
        doc
    };
    let probes = |doc: &Document| {
        images(&layout(doc))
            .iter()
            .map(|i| (i.0, i.2, i.3))
            .collect::<Vec<_>>()
    };
    let mut want = probes(&build(true));
    let mut got = probes(&build(false));
    // The last paragraph's probe exists only in `got`.
    got.pop();
    want.truncate(got.len());
    let moved: Vec<_> = want
        .iter()
        .zip(&got)
        .filter(|(w, g)| w.0 != g.0 || !close_to((w.1, w.2), (g.1, g.2)))
        .take(3)
        .collect();
    assert!(
        moved.is_empty() && !got.is_empty(),
        "main: a section whose switched-body table crosses the body bottom keeps the fallback \
         (first probes off the fallback: {moved:?})"
    );
}

/// An image's (page, x, y).
type Probe = (usize, f32, f32);

#[test]
fn l1_measured_b16_configuration_tables_take_no_flow_room_after_the_switch() {
    // Ruling 2026-12-03 (second), #730 L1/L2 and round 6 R6-1: after the switch an IN_FRONT or
    // BEHIND table at PARA/COLUMN L/T 10,10, the B14/B16 configuration, takes B23 in either
    // column: no flow room, grid at the column edge + 10. Odd paragraphs hold picture probes;
    // such a table sits in paragraph 4 (left column) and in the last paragraph (right column),
    // well above the body bottom. Every probe matches the table-free section, and each table's
    // cell marker sits inside its grid at the column edge + 10. B16 flowed these tables.
    for wrap in [W_FRONT, W_BEHIND] {
        let build = |tables: bool| {
            let mut doc = switched(50, || Control::Picture(front(PV, (PARA_H, START))));
            for (index, para) in doc.sections[0].paragraphs.iter_mut().enumerate().skip(2) {
                if index % 2 == 0 {
                    para.controls.clear();
                }
            }
            if tables {
                for index in [4, 48] {
                    doc.sections[0].paragraphs[index].controls =
                        vec![Control::Table(float_table(PV, SH, wrap))];
                }
            }
            doc
        };
        let bare = build(false);
        let f = frames(&bare);
        let right = right_column_left(&bare);
        let want: Vec<_> = images(&layout(&bare))
            .iter()
            .map(|i| (i.0, i.2, i.3))
            .collect();
        let got: Vec<_> = images(&layout(&build(true)))
            .iter()
            .map(|i| (i.0, i.2, i.3))
            .collect();
        let (markers, probes): (Vec<Probe>, Vec<Probe>) = got.iter().partition(|i| {
            [f.left, right]
                .iter()
                .any(|&x| (x + 10.0 + 0.5..x + 20.0).contains(&i.1))
        });
        assert_eq!(
            probes.len(),
            want.len(),
            "L1 wrap {wrap:#x}: probes {probes:?} vs {want:?}"
        );
        assert!(
            probes
                .iter()
                .zip(&want)
                .all(|(g, w)| g.0 == w.0 && close_to((g.1, g.2), (w.1, w.2))),
            "L1 wrap {wrap:#x}: the tables took flow room"
        );
        for (side, x) in [("left", f.left), ("right", right)] {
            assert!(
                markers.iter().any(|m| (x + 10.0..x + 20.0).contains(&m.1)),
                "L2 wrap {wrap:#x}: no table grid at the {side} column + 10: {markers:?}"
            );
        }
    }
}

#[test]
fn main_b16_a_one_column_in_front_table_in_the_same_configuration_still_flows() {
    // Ruling 2026-12-03 (second): only a switched body skips B14/B16. In one column an
    // IN_FRONT/BEHIND table at PARA/COLUMN L/T 10,10 keeps B14/B16, which lays it out in the
    // flow, so the next paragraph starts below its 80 pt grid.
    for wrap in [W_FRONT, W_BEHIND] {
        let mut doc = document(3);
        let bare = probe_para_top(doc.clone(), 1);
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Table(float_table(PV, SH, wrap)));
        let pushed = probe_para_top(doc, 1);
        assert!(
            pushed > bare + 60.0,
            "B16 wrap {wrap:#x}: the next paragraph must start below the grid ({bare} -> {pushed})"
        );
    }
}

#[test]
fn l1_a_floating_table_in_every_paragraph_keeps_both_columns() {
    // #730 probe L1: floating tables take no flow room in either column, so a switched section
    // with one in every paragraph stays measured: tables are placed in both columns, at each
    // column's left edge + 10. The section fills both columns of one page: a paragraph moved to
    // a new page loses its anchor (P16) and keeps the section on the fallback.
    let doc = switched(60, || lifted_table(W_FRONT, true));
    let f = frames(&doc);
    let origins = item_origins(&doc);
    for (side, x) in [("left", f.left), ("right", right_column_left(&doc))] {
        assert!(
            origins
                .iter()
                .any(|&(px, _)| (x + 10.0 - 0.02..x + 25.0).contains(&px)),
            "L1: no floating table at the {side} column + 10"
        );
    }
}

const SV: (u8, u8) = (PAGE, START);
const SH: (u8, u8) = (COLUMN, START);

#[test]
fn q8_hwp5_text_box_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWP5 text box", || {
        Control::Generic(hwp5_gso(SV, SH, W_FRONT, true))
    });
}

#[test]
fn q8_hwp5_shape_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWP5 shape", || {
        Control::Generic(hwp5_gso(SV, SH, W_BEHIND, false))
    });
}

#[test]
fn q8_hwpx_text_box_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWPX text box", || {
        Control::Generic(hwpx_shape(SV, SH, TextWrap::InFrontOfText, true))
    });
}

#[test]
fn q8_hwpx_shape_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWPX shape", || {
        Control::Generic(hwpx_shape(SV, SH, TextWrap::BehindText, false))
    });
}

#[test]
fn q8_hwp5_equation_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWP5 equation", || equation(SV, SH, false));
}

#[test]
fn q8_hwpx_equation_resolves_against_the_right_column_after_the_switch() {
    assert_q8_right_column("HWPX equation", || equation(SV, SH, true));
}

/// A switched section whose paragraphs hold eligible text boxes at PAGE T / COLUMN L 10,10,
/// except paragraph 2, which holds `other` alone (so design row F2 is not what decides). On the
/// measured path the text boxes in the right column draw at right column + 10; on the fallback
/// nothing is drawn in the right column. Asserts the fallback.
fn assert_switch_keeps_the_fallback(what: &str, other: Control) {
    let mut doc = switched(120, || {
        Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true))
    });
    doc.sections[0].paragraphs[2].controls = vec![other];
    let right = right_column_left(&doc);
    let origins = item_origins(&doc);
    assert!(
        !origins.iter().any(|&(x, _)| x >= right - 0.02),
        "main: a section with {what} after the switch keeps the one-column fallback"
    );
}

#[test]
fn main_q8_ineligible_controls_keep_the_fallback() {
    // A SQUARE shape does not take the B20/B23 placement, so it keeps the section on the
    // fallback.
    assert_switch_keeps_the_fallback(
        "a SQUARE shape",
        Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_SQUARE, false)),
    );
}

#[test]
fn main_q8_a_captioned_floating_table_after_the_switch_keeps_the_fallback() {
    // A captioned floating table does not take the B23 placement (`gso::object_candidate`), so
    // it would flow and keeps the section on the fallback (#730 admits only B23 tables).
    let mut t = float_table((PAGE, START), (COLUMN, START), W_FRONT);
    t.caption = Some(caption(CaptionSide::Bottom, 850));
    assert_switch_keeps_the_fallback("a captioned floating table", Control::Table(t));
}

#[test]
fn main_q8_a_text_box_with_an_unsized_inline_equation_keeps_the_fallback() {
    // A switched section lays out without inline equation measurement, so an unsized inline
    // equation in a text box's cacheless text would get no width and draw over the text. Such
    // a box keeps the section on the fallback, where it is measured.
    let mut g = hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true);
    let para = &mut g.paragraph_lists[0].paragraphs[0];
    let Control::Generic(mut eq) = equation((PAGE, START), (PAGE, START), false) else {
        unreachable!("equation builds a generic control")
    };
    let e = eq.equation.as_mut().expect("an equation");
    e.inline = true;
    e.width = 0;
    e.height = 0;
    para.controls.push(Control::Generic(eq));
    para.chars = vec![
        hwp_model::HwpChar::Text('x'),
        hwp_model::HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"eqed",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        },
        hwp_model::HwpChar::Text('y'),
    ];
    para.line_segs.clear();
    assert_switch_keeps_the_fallback(
        "a text box holding an unsized inline equation",
        Control::Generic(g),
    );
}

/// A switched section like `assert_switch_keeps_the_fallback`, with paragraph 2 holding
/// `controls`. Whether anything is drawn in the right column, which tells the measured path
/// from the fallback.
fn switch_draws_in_the_right_column(controls: Vec<Control>) -> bool {
    let mut doc = switched(120, || {
        Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true))
    });
    doc.sections[0].paragraphs[2].controls = controls;
    let right = right_column_left(&doc);
    item_origins(&doc).iter().any(|&(x, _)| x >= right - 0.02)
}

#[test]
fn main_q8_f2_alone_keeps_the_fallback() {
    // #734: design row F2 is the only refusal here. Paragraph 2 holds an eligible text box and,
    // after it, a SQUARE picture. Pictures pass the per-control check, and the text box passes
    // `b20_switch_object`, but a laid object after a B20 object keeps the whole paragraph at
    // main (F2), so the section keeps the fallback.
    let text_box = || Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true));
    let square = || {
        Control::Picture(picture(placement(
            (PAGE, START),
            (PAGE, START),
            TextWrap::Square,
        )))
    };
    assert!(
        !switch_draws_in_the_right_column(vec![text_box(), square()]),
        "main: a text box followed by a SQUARE picture in one paragraph (F2) keeps the fallback"
    );
    // The same two objects in the other order are not mixed after B20, so the switch stays
    // measured: F2, not either control alone, is what decides above.
    assert!(
        switch_draws_in_the_right_column(vec![square(), text_box()]),
        "Q8: a SQUARE picture before a text box is not F2 and keeps the measured switch"
    );
}

/// A switched section whose odd paragraphs after the switch hold a front picture probe at
/// PARA T / PARA L 10,10 (a B20 picture: it takes no flow room, and it marks where its
/// paragraph starts) and whose even ones hold `object`, or nothing when `None`. The probes'
/// boxes (page, x, y), in order.
fn probe_boxes(object: Option<fn() -> Control>) -> Vec<(usize, f32, f32)> {
    let mut doc = switched(120, || {
        Control::Picture(front((PARA_V, START), (PARA_H, START)))
    });
    for (index, para) in doc.sections[0].paragraphs.iter_mut().enumerate().skip(2) {
        if index % 2 == 0 {
            para.controls = object.map(|o| vec![o()]).unwrap_or_default();
        }
    }
    images(&layout(&doc))
        .iter()
        .map(|i| (i.0, i.2, i.3))
        .collect()
}

#[test]
fn q8_switch_objects_take_no_flow_room() {
    // #734, round 6 R6-1: a floating shape or text box after the switch takes no room in the
    // two-column flow, so every paragraph (both columns, every page) starts where it does with
    // no objects at all. The probes are pictures and the objects draw no image, so every image
    // is a probe.
    let want = probe_boxes(None);
    assert!(
        want.len() > 50,
        "the bare section draws its probes: {}",
        want.len()
    );
    for (kind, object) in [
        (
            "HWP5 shape",
            (|| Control::Generic(hwp5_gso(SV, SH, W_BEHIND, false))) as fn() -> Control,
        ),
        ("HWPX shape", || {
            Control::Generic(hwpx_shape(SV, SH, TextWrap::InFrontOfText, false))
        }),
        ("HWP5 text box", || {
            Control::Generic(hwp5_gso(SV, SH, W_FRONT, true))
        }),
        ("floating table IN_FRONT", || lifted_table(W_FRONT, false)),
        ("floating table BEHIND", || lifted_table(W_BEHIND, false)),
    ] {
        let got = probe_boxes(Some(object));
        let moved: Vec<_> = want
            .iter()
            .zip(&got)
            .filter(|(w, g)| w.0 != g.0 || !close_to((w.1, w.2), (g.1, g.2)))
            .take(3)
            .collect();
        assert!(
            got.len() == want.len() && moved.is_empty(),
            "Q8 {kind}: the objects took flow room ({} vs {} probes, first moved {moved:?})",
            got.len(),
            want.len()
        );
    }
}

#[test]
fn q8_switch_object_origin_is_the_right_column_plus_its_offset() {
    // #734, round 6 R6-2: a shape in the right column draws its rectangle at the right
    // column's left edge (309.0 on the probe) plus its 10 pt offset, at the page top plus 10,
    // for COLUMN L and for PARA L (the paragraph starts at the column edge).
    for (rel, horz) in [("COLUMN", (COLUMN, START)), ("PARA", (PARA_H, START))] {
        let doc = switched(120, || {
            Control::Generic(hwp5_gso(SV, horz, W_BEHIND, false))
        });
        let f = frames(&doc);
        let want = (right_column_left(&doc) + 10.0, f.top + 10.0);
        let starts = path_starts(&doc);
        assert!(
            starts.iter().any(|&p| close_to(p, want)),
            "Q8 {rel}: no rectangle at the right column + 10 ({want:?}): {:?}",
            &starts[..starts.len().min(6)]
        );
    }
}

#[test]
fn b3_q9_uses_the_measured_grid() {
    // A 30 pt stored row that grows to hold its 56.7 pt marker: the stored height would fit
    // above the body bottom, the measured one does not, so the table keeps main (in the flow).
    let mut doc = document(1);
    let f = frames(&doc);
    let mut t = float_table_h((PAGE, START), (PAGE, START), W_FRONT, 3000);
    let offset = ((f.bottom - f.top - 40.0) * 100.0) as i32;
    t.common_data[4..8].copy_from_slice(&offset.to_le_bytes());
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(t));
    let (_, y) = marker(&doc);
    assert!(
        y < f.top + 80.0,
        "Q9 measured: the table must flow at the anchor, marker y {y}"
    );
}

#[test]
fn b3_f2_counts_a_table_that_fails_q9_as_not_capable() {
    // A B20 picture before a table that falls back to the flow (Q9) keeps main with it.
    let mut doc = document(1);
    let f = frames(&doc);
    let mut t = float_table_h((PAGE, START), (PAGE, START), W_FRONT, 3000);
    let offset = ((f.bottom - f.top - 40.0) * 100.0) as i32;
    t.common_data[4..8].copy_from_slice(&offset.to_le_bytes());
    let para = &mut doc.sections[0].paragraphs[0];
    para.controls
        .push(Control::Picture(front((PAGE, START), (PAGE, START))));
    para.controls.push(Control::Table(t));
    let first = images(&layout(&doc))[0];
    assert_main(first.2, first.3, &f, "F2 picture before a Q9 table");
}

#[test]
fn b3_an_hwpx_equation_reads_any_xml_attribute_form() {
    // Single quotes and line breaks are the same hp:pos as the double-quoted form.
    let plain = ink_origin(&with_control(1, equation((PAGE, END), (PAGE, END), true)));
    let Control::Generic(mut g) = equation((PAGE, END), (PAGE, END), true) else {
        unreachable!()
    };
    let eq = g.equation.as_mut().expect("equation");
    eq.raw_props = vec![
        "<hp:pos\n treatAsChar='0'\n\tvertRelTo = 'PAGE' horzRelTo='PAGE'\n vertAlign='BOTTOM' horzAlign='RIGHT' vertOffset='1000' horzOffset='1000'/>"
            .to_string(),
    ];
    close(
        ink_origin(&with_control(1, Control::Generic(g))),
        plain,
        "equation hp:pos with single quotes and line breaks",
    );
}

#[test]
fn main_q7_cells_of_an_inline_table_in_mixed_text() {
    // A treat-as-char table that shares its line with text (rule B18) gives its cells no anchor:
    // no Q7 probe covered that case, so a cell picture keeps main.
    let mut doc = document(1);
    let mut t = table(8000);
    t.placement = Some(GsoPlacement {
        treat_as_char: true,
        ..Default::default()
    });
    t.cells[0].paragraphs[0]
        .controls
        .push(Control::Picture(front((PARA_V, START), (PARA_H, START))));
    let para = &mut doc.sections[0].paragraphs[0];
    push_ctrl(para, 11, *b"tbl ", Control::Table(t));
    para.chars.push(HwpChar::Text('x'));
    let f = frames(&doc);
    let img = images(&layout(&doc));
    assert!(
        !img.iter()
            .any(|i| close_to((i.2, i.3), (f.left + 10.0, f.top + 10.0))),
        "main: a cell picture of an inline table in mixed text: {img:?}"
    );
}

#[test]
fn segments_c_a_captioned_wmf_keeps_its_stroke_with_one_item_left() {
    // #716 regression guard: as a raster picture does, a captioned WMF picture keeps its drawing
    // and drops the caption when one display item is left, for a top-aligned picture and for a
    // PAGE BOTTOM one, whose caption is measured first. #711 already draws the WMF before the
    // caption; this pins it with the budget one item short.
    for (vert, label) in [((PAGE, START), "top"), ((PAGE, END), "bottom")] {
        let mut bare = with_pictures(1, 0, vec![front(vert, (PAGE, START))]);
        for stream in &mut bare.bin_streams {
            if stream.name == "float-image" {
                stream.data = stroke_wmf();
            }
        }
        let before_picture = {
            let mut d = bare.clone();
            d.sections[0].paragraphs[0].controls.pop();
            layout(&d)
                .pages
                .iter()
                .map(|p| p.items.len())
                .sum::<usize>()
        };
        bare.header.border_fills.push(hwp_model::BorderFill {
            bg_color: Some(0x00ff_0000),
            ..Default::default()
        });
        let fill = BorderFillId(bare.header.border_fills.len() as u16);
        let mut cap = caption(CaptionSide::Bottom, 850);
        let mut t = table(2000);
        t.border_fill = fill;
        t.cells[0].border_fill = fill;
        cap.paragraphs[0].controls.push(Control::Table(t));
        let Control::Picture(pic) = bare.sections[0].paragraphs[0].controls.last_mut().unwrap()
        else {
            unreachable!("with_pictures pushes the picture last")
        };
        pic.caption = Some(cap);
        let mut store = FontStore::new_isolated();
        let mut warns = RenderIssueAccumulator::new();
        warns.set_display_item_limit(before_picture + 1);
        let list = hwp_render::layout::layout_document(&bare, &mut store, &mut warns);
        let strokes = list
            .pages
            .iter()
            .flat_map(|p| &p.items)
            .filter(|i| matches!(i, Item::Path { .. }))
            .count();
        assert_eq!(strokes, 1, "{label}: the WMF stroke keeps the last item");
        assert!(
            warns.display_item_budget_exceeded(),
            "{label}: the caption runs out"
        );
    }
}

/// #730 review: whether the switched section built by `build(false)` lays its picture probes
/// out exactly as the same section forced onto the fallback by a SQUARE shape in its last
/// paragraph (`build(true)`), so a switched-body table that lost its B23 placement never
/// flows through the measured two-column body. Returns the first probes that differ.
fn switched_keeps_the_fallback(build: impl Fn(bool) -> Document) -> Vec<(Probe, Probe)> {
    let force = |forced: bool| {
        let mut doc = build(forced);
        if forced {
            let last = doc.sections[0].paragraphs.len() - 1;
            doc.sections[0].paragraphs[last].controls = vec![Control::Generic(hwp5_gso(
                (PAGE, START),
                (COLUMN, START),
                W_SQUARE,
                false,
            ))];
        }
        doc
    };
    let probes = |doc: &Document| -> Vec<Probe> {
        images(&layout(doc))
            .iter()
            .map(|i| (i.0, i.2, i.3))
            .collect()
    };
    let want = probes(&force(true));
    let mut got = probes(&force(false));
    // The last paragraph's probe exists only in `got`.
    got.truncate(want.len().min(got.len()));
    assert!(!got.is_empty(), "no probes drawn");
    want.iter()
        .zip(&got)
        .filter(|(w, g)| w.0 != g.0 || !close_to((w.1, w.2), (g.1, g.2)))
        .take(3)
        .map(|(w, g)| (*w, *g))
        .collect()
}

fn picture_probe() -> Control {
    Control::Picture(front(PV, (PARA_H, START)))
}

#[test]
fn main_f2_a_left_column_table_before_a_page_relative_object_keeps_the_fallback() {
    // #730 review (f2-left-column-table-flow): in a left-column paragraph, a fitting PARA/COLUMN
    // table followed by a PAGE-relative text box passes the switch admission, but the left-column
    // scope refuses the text box, F2 then drops the paragraph's anchor and the table would flow
    // through the measured body. The section keeps the fallback instead.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = switched(60, picture_probe);
        doc.sections[0].paragraphs[5].controls = vec![
            lifted_table(W_FRONT, false),
            Control::Generic(hwp5_gso((PAGE, START), (COLUMN, START), W_FRONT, true)),
        ];
        doc
    });
    assert!(
        moved.is_empty(),
        "main: F2 must not send an admitted switched-body table into the flow ({moved:?})"
    );
}

#[test]
fn main_p16_a_switched_table_whose_paragraph_moves_to_a_new_page_keeps_the_fallback() {
    // #730 review (boundary-drops-switched-table-anchor), cacheless path: a paragraph that moves
    // to a new page loses its anchor (P16), so its table would flow. The tables from
    // paragraph 55 on reach the next page.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = switched(80, picture_probe);
        for para in &mut doc.sections[0].paragraphs[55..75] {
            para.controls = vec![lifted_table(W_FRONT, false)];
        }
        doc
    });
    assert!(
        moved.is_empty(),
        "main: a switched-body table without an anchor keeps the fallback ({moved:?})"
    );
}

#[test]
fn main_p17_a_switched_table_after_a_saved_column_reset_keeps_the_fallback() {
    // #730 review (boundary-drops-switched-table-anchor), saved path: a cached paragraph whose
    // first line carries a column-boundary flag loses its anchor (P17), so its table would flow.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = switched(30, picture_probe);
        let para = &mut doc.sections[0].paragraphs[10];
        let mut first = cached_line(0);
        first.flags = 0x2;
        para.line_segs = vec![first];
        para.controls = vec![lifted_table(W_FRONT, false)];
        doc
    });
    assert!(
        moved.is_empty(),
        "main: a saved column reset must not send a switched-body table into the flow ({moved:?})"
    );
}

#[test]
fn main_q9_the_scratch_pass_is_bounded_by_the_callers_budget() {
    // #730 review (scratch-layout-bypasses-budget): the Q9 fit check lays the document out in
    // a scratch pass first. That pass takes the caller's page and display-item limits, and when
    // it runs out the exhaustion reaches the caller at once: no final pass allocates after it.
    let mut doc = switched(60, picture_probe);
    let mut tall = float_table_h(PV, SH, W_FRONT, 60000);
    tall.cells[0].paragraphs[0].controls.clear();
    doc.sections[0].paragraphs[50].controls = vec![Control::Table(tall)];
    for (pages, items) in [(1, usize::MAX), (usize::MAX, 3)] {
        let mut store = FontStore::new_isolated();
        let mut warns = RenderIssueAccumulator::new();
        warns.set_page_limit(pages);
        warns.set_display_item_limit(items);
        let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
        assert!(
            warns.page_budget_exceeded() || warns.display_item_budget_exceeded(),
            "budget ({pages}, {items}) must be exhausted"
        );
        assert!(
            list.pages.is_empty(),
            "main: an exhausted scratch pass must stop the layout before the final pass \
             ({pages}, {items}: {} pages laid out)",
            list.pages.len()
        );
    }
}

/// The #738 crossing anchor: paragraph 10 of a switched section. The other paragraphs after
/// the switch hold picture probes.
const CROSS_AT: usize = 10;
/// The crossing table's cell fill, whose extents stand in for the probe's colour boxes.
const CROSS_FILL: u32 = 0x0000_00ff;

/// A switched section of `paras` paragraphs whose paragraph `CROSS_AT` holds a filled 1x1
/// CELL-policy floating table at PARA T / COLUMN L 10 pt across, `height` pt tall, its top
/// `room` pt above the body bottom, with a one-line cell cache as Hancom saves it. The anchor
/// top comes from the picture probe that paragraph holds in a reference layout (PARA T 10 pt).
/// `extra` lists more paragraphs that get the same table.
fn crossing_doc(paras: usize, room: f32, height: f32, wrap: u32, extra: &[usize]) -> Document {
    let reference = switched(paras, picture_probe);
    let anchor_top = images(&layout(&reference))[CROSS_AT - 2].3 - 10.0;
    let f = frames(&reference);
    let offset = ((f.bottom - room - anchor_top) * 100.0).round() as i32;
    let mut doc = reference;
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(CROSS_FILL),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    for &at in std::iter::once(&CROSS_AT).chain(extra) {
        let mut t = float_table_h(PV, SH, wrap, (height * 100.0) as i32);
        t.attr = 2; // CELL
        t.border_fill = fill;
        t.cells[0].border_fill = fill;
        if let Some(p) = t.placement.as_mut() {
            p.vert_offset = offset;
        }
        t.common_data[4..8].copy_from_slice(&offset.to_le_bytes());
        let mut text = hwp_convert::from_markdown("TBL").sections[0].paragraphs[0].clone();
        text.controls.clear();
        text.line_segs = vec![hwp_model::LineSeg {
            text_start: 0,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: 10000,
            flags: 0x0006_0000,
        }];
        t.cells[0].paragraphs = vec![text];
        doc.sections[0].paragraphs[at].controls = vec![Control::Table(t)];
    }
    doc
}

/// The crossing table's fill boxes: (page, x0, y0, x1, y1).
fn cross_boxes(doc: &Document) -> Vec<(usize, f32, f32, f32, f32)> {
    let mut out = Vec::new();
    for (page, p) in layout(doc).pages.iter().enumerate() {
        for item in &p.items {
            if let Item::Rect { x, y, w, h, fill } = item
                && *fill == CROSS_FILL
            {
                out.push((page, *x, *y, x + w, y + h));
            }
        }
    }
    out
}

fn box_close(a: (usize, f32, f32, f32, f32), b: (usize, f32, f32, f32, f32)) -> bool {
    a.0 == b.0
        && (a.1 - b.1).abs() < 0.5
        && (a.2 - b.2).abs() < 0.5
        && (a.3 - b.3).abs() < 0.5
        && (a.4 - b.4).abs() < 0.5
}

/// The anchor page of `crossing_doc` (the switch opens page 1).
const CROSS_PAGE: usize = 1;

#[test]
fn x1_a_crossing_table_with_little_room_moves_whole_to_the_next_right_column() {
    // #738 D1/D2 (probe X1, X3, X6): with room at most 10.4 pt the whole table goes to the next
    // page's right column at the body top, keeping its 10 pt offset from the column edge (X1:
    // 319.0 99.0 .. 431.0 212.5 against the right column's 309.0), and the section
    // stays measured.
    for wrap in [W_FRONT, W_BEHIND] {
        let doc = crossing_doc(400, 5.0, 100.0, wrap, &[]);
        let f = frames(&doc);
        let right = right_column_left(&doc);
        let want = (
            CROSS_PAGE + 1,
            right + 10.0,
            f.top,
            right + 110.0,
            f.top + 100.0,
        );
        let got = cross_boxes(&doc);
        assert!(
            got.len() == 1 && box_close(got[0], want),
            "X1 wrap {wrap}: want {want:?}, got {got:?}"
        );
        assert!(
            !switched_keeps_the_fallback(|_| crossing_doc(400, 5.0, 100.0, wrap, &[])).is_empty(),
            "X1 wrap {wrap}: the section must stay measured"
        );
    }
}

#[test]
fn x2_a_crossing_table_with_room_splits_at_the_body_bottom() {
    // #738 D1/D2 (probe X2, X4, X7, X8): with room at least 20.5 pt the first piece ends at the
    // body bottom and the rest starts at the next page's right column, body top (X2: 95.0 735.5
    // .. 208.0 755.5, then 319.0 99.0 .. 431.0 192.0).
    for wrap in [W_FRONT, W_BEHIND] {
        let doc = crossing_doc(400, 30.0, 100.0, wrap, &[]);
        let f = frames(&doc);
        let right = right_column_left(&doc);
        let first = (
            CROSS_PAGE,
            f.left + 10.0,
            f.bottom - 30.0,
            f.left + 110.0,
            f.bottom,
        );
        let rest = (
            CROSS_PAGE + 1,
            right + 10.0,
            f.top,
            right + 110.0,
            f.top + 70.0,
        );
        let got = cross_boxes(&doc);
        assert!(
            got.len() == 2 && box_close(got[0], first) && box_close(got[1], rest),
            "X2 wrap {wrap}: want {first:?} and {rest:?}, got {got:?}"
        );
        assert!(
            !switched_keeps_the_fallback(|_| crossing_doc(400, 30.0, 100.0, wrap, &[])).is_empty(),
            "X2 wrap {wrap}: the section must stay measured"
        );
    }
}

#[test]
fn x3_a_continuation_that_no_text_reaches_gets_a_page_of_its_own() {
    // #738 D1 (probe X3, X4, X6, X7, X8): when no text reaches the next page, Hancom adds a page
    // that holds only the piece.
    let short = crossing_doc(40, 5.0, 100.0, W_FRONT, &[]);
    let pages = |doc: &Document| layout(doc).pages.len();
    let added = pages(&short);
    assert_eq!(
        added,
        pages(&switched(40, picture_probe)) + 1,
        "X3: one added page"
    );
    let right = right_column_left(&short);
    let f = frames(&short);
    let got = cross_boxes(&short);
    let want = (added - 1, right + 10.0, f.top, right + 110.0, f.top + 100.0);
    assert!(
        got.len() == 1 && box_close(got[0], want),
        "X3: want {want:?}, got {got:?}"
    );
    assert!(
        images(&layout(&short)).iter().all(|i| i.0 < added - 1),
        "X3: the added page holds only the table"
    );
}

#[test]
fn main_738_unmeasured_crossings_keep_the_fallback() {
    // #738 D2: a room between 10.4 and 20.5 pt is not measured. D3: a rest taller than one
    // column is not measured. D4: a second continuation for the same next page is not
    // measured. Each keeps the section on the fallback.
    for (what, room, height, extra) in [
        ("D2 band", 15.0, 100.0, &[][..]),
        ("D3 tall rest", 30.0, 700.0, &[][..]),
        ("D4 two continuations", 30.0, 100.0, &[CROSS_AT + 1][..]),
    ] {
        let moved =
            switched_keeps_the_fallback(|_| crossing_doc(400, room, height, W_FRONT, extra));
        assert!(
            moved.is_empty(),
            "{what}: the section must keep the fallback: {moved:?}"
        );
    }
}

#[test]
fn x2_crossing_pieces_keep_cell_and_paragraph_provenance() {
    // #738 review: the cell and its paragraph keep segment rows on both pages, the anchor page
    // piece and the continuation, in both branches.
    for (room, pages) in [
        (30.0, &[CROSS_PAGE, CROSS_PAGE + 1][..]),
        (5.0, &[CROSS_PAGE + 1][..]),
    ] {
        let doc = crossing_doc(400, room, 100.0, W_FRONT, &[]);
        let (_, map) = segment_rows(&doc);
        for &page in pages {
            let cell = map.rows.iter().any(|r| {
                r.page == page && r.kind == hwp_render::segment_map::kind::CELL && r.bbox.is_some()
            });
            assert!(cell, "room {room}: no cell row with a box on page {page}");
        }
    }
}

#[test]
fn x1_the_continuation_lands_on_an_overflowing_endnote_page() {
    // #738 review: when section endnotes overflow the last body page, the continuation goes
    // to the immediate next page, the first endnote overflow page, not a page added after
    // them.
    let mut doc = crossing_doc(40, 5.0, 100.0, W_FRONT, &[]);
    add_endnotes(&mut doc, 200, 1);
    let pages = layout(&doc).pages.len();
    assert!(
        pages > CROSS_PAGE + 2,
        "the endnotes must overflow: {pages} pages"
    );
    let got = cross_boxes(&doc);
    assert!(
        got.len() == 1 && got[0].0 == CROSS_PAGE + 1,
        "the continuation must land on the page right after the anchor page: {got:?}"
    );
}

/// Adds `count` endnotes of `lines` paragraphs each, anchored in paragraph 0, before the
/// switch: a note control after it would keep the section on the fallback.
fn add_endnotes(doc: &mut Document, count: u32, lines: usize) {
    let anchor = &mut doc.sections[0].paragraphs[0];
    for number in 0..count {
        let control_index = anchor.controls.len() as u32;
        anchor.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
            ctrl_id: *b"en  ",
            payload: vec![0; 12],
            ctrl_index: Some(control_index),
        });
        let para = Paragraph {
            chars: format!("ENDNOTE-{number:03}")
                .chars()
                .map(hwp_model::HwpChar::Text)
                .collect(),
            ..Paragraph::default()
        };
        anchor.controls.push(Control::Generic(GenericControl {
            ctrl_id: *b"en  ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![para; lines],
            }],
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
    }
}

#[test]
fn main_738_a_crossing_table_with_a_footnote_keeps_the_fallback() {
    // #738 review: notes inside a crossing table are not measured (which piece's page carries
    // and reserves them), so the section keeps the fallback.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = crossing_doc(400, 30.0, 100.0, W_FRONT, &[]);
        // The anchor text names the table, so its notes are collected as the table's.
        doc.sections[0].paragraphs[CROSS_AT]
            .chars
            .push(hwp_model::HwpChar::ExtCtrl {
                code: 11,
                ctrl_id: *b"tbl ",
                payload: vec![0; 12],
                ctrl_index: Some(0),
            });
        let Control::Table(t) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
            unreachable!()
        };
        let para = &mut t.cells[0].paragraphs[0];
        para.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
            ctrl_id: *b"fn  ",
            payload: vec![0; 12],
            ctrl_index: Some(para.controls.len() as u32),
        });
        para.controls.push(Control::Generic(GenericControl {
            ctrl_id: *b"fn  ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![Paragraph {
                    chars: "NOTE".chars().map(hwp_model::HwpChar::Text).collect(),
                    ..Paragraph::default()
                }],
            }],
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
        doc
    });
    assert!(
        moved.is_empty(),
        "a crossing table with a footnote must keep the fallback: {moved:?}"
    );
}

#[test]
fn x2_a_multi_line_cell_still_cuts_the_first_piece_at_the_body_bottom() {
    // #738 review (D2): the CELL planner cuts content at whole cached lines, so the last line
    // that fits ends above the body bottom (16 pt lines in 30 pt of room). The probe measured
    // the piece itself cut at the body bottom (X2 735.5 to 755.5), and the first piece's box
    // must reach it, or the section keeps the fallback (`place_b23_crossing`).
    let mut doc = crossing_doc(400, 30.0, 100.0, W_FRONT, &[]);
    let Control::Table(t) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
        unreachable!()
    };
    let para = &mut t.cells[0].paragraphs[0];
    para.chars = "AAAA BBBB CCCC DDDD"
        .chars()
        .map(hwp_model::HwpChar::Text)
        .collect();
    let line = para.line_segs[0];
    para.line_segs = (0..4)
        .map(|i| LineSeg {
            text_start: i * 5,
            v_pos: i as i32 * 1600,
            ..line
        })
        .collect();
    let f = frames(&doc);
    let right = right_column_left(&doc);
    let first = (
        CROSS_PAGE,
        f.left + 10.0,
        f.bottom - 30.0,
        f.left + 110.0,
        f.bottom,
    );
    let rest = (
        CROSS_PAGE + 1,
        right + 10.0,
        f.top,
        right + 110.0,
        f.top + 70.0,
    );
    let got = cross_boxes(&doc);
    assert!(
        got.len() == 2 && box_close(got[0], first) && box_close(got[1], rest),
        "D2: want {first:?} and {rest:?}, got {got:?}"
    );
}

#[test]
fn x1_the_continuation_lands_on_the_next_page_when_no_endnote_fits() {
    // #738 review: the first endnote is taller than what is left of the last body page, so the
    // endnote loop opens a page before drawing any note; the continuation still lands there.
    let mut doc = crossing_doc(40, 5.0, 100.0, W_FRONT, &[]);
    add_endnotes(&mut doc, 1, 40);
    let pages = layout(&doc).pages.len();
    assert!(
        pages > CROSS_PAGE + 1,
        "an endnote page follows: {pages} pages"
    );
    let got = cross_boxes(&doc);
    assert!(
        got.len() == 1 && got[0].0 == CROSS_PAGE + 1,
        "the continuation must land on the page right after the anchor page: {got:?}"
    );
}

#[test]
fn main_738_a_crossing_table_with_an_endnote_keeps_the_fallback() {
    // #738 review: an endnote inside a crossing table is not measured either.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = crossing_doc(400, 30.0, 100.0, W_FRONT, &[]);
        doc.sections[0].paragraphs[CROSS_AT]
            .chars
            .push(hwp_model::HwpChar::ExtCtrl {
                code: 11,
                ctrl_id: *b"tbl ",
                payload: vec![0; 12],
                ctrl_index: Some(0),
            });
        let Control::Table(t) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
            unreachable!()
        };
        let para = &mut t.cells[0].paragraphs[0];
        para.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
            ctrl_id: *b"en  ",
            payload: vec![0; 12],
            ctrl_index: Some(para.controls.len() as u32),
        });
        para.controls.push(Control::Generic(GenericControl {
            ctrl_id: *b"en  ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![Paragraph {
                    chars: "NOTE".chars().map(hwp_model::HwpChar::Text).collect(),
                    ..Paragraph::default()
                }],
            }],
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
        doc
    });
    assert!(
        moved.is_empty(),
        "a crossing table with an endnote must keep the fallback: {moved:?}"
    );
}

#[test]
fn x2_an_undecorated_crossing_table_still_takes_the_continuation() {
    // #738 review (D2): the first piece's cut comes from the fragment planner, not from the
    // table's fill or border, so a table that draws neither still splits.
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = crossing_doc(400, 30.0, 100.0, W_FRONT, &[]);
        let Control::Table(t) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
            unreachable!()
        };
        t.border_fill = BorderFillId(1);
        t.cells[0].border_fill = BorderFillId(1);
        doc
    });
    assert!(
        !moved.is_empty(),
        "an undecorated crossing table must keep the section measured"
    );
}

#[test]
fn main_738_a_whole_crossing_that_grows_without_its_anchor_keeps_the_fallback() {
    let moved = switched_keeps_the_fallback(|_| {
        let mut doc = crossing_doc(400, 5.0, 600.0, W_FRONT, &[]);
        let Control::Table(table) = &mut doc.sections[0].paragraphs[CROSS_AT].controls[0] else {
            unreachable!()
        };
        let mut text = table.cells[0].paragraphs[0].clone();
        text.line_segs.clear();
        table.cells[0].paragraphs = vec![text; 32];
        let host = &mut table.cells[0].paragraphs[0];
        host.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        });
        // The nested B23 table takes no flow room in the anchored preflight.
        // Detached drawing has no anchor, so its 200 pt can extend the row.
        host.controls.push(Control::Table(float_table_h(
            PV,
            (PARA_H, START),
            W_FRONT,
            20000,
        )));
        doc
    });
    assert!(
        moved.is_empty(),
        "a detached table taller than the body must keep the fallback: {moved:?}"
    );
}

/// Every vertical path at x within 0.5 pt of `x`: (page, top, bottom).
fn vertical_lines_at(list: &DisplayList, x: f32) -> Vec<(usize, f32, f32)> {
    use hwp_render::display::PathCmd;
    let mut out = Vec::new();
    for (page, p) in list.pages.iter().enumerate() {
        for item in &p.items {
            if let Item::Path {
                commands,
                stroke: Some(_),
                ..
            } = item
                && let [PathCmd::MoveTo(x1, y1), PathCmd::LineTo(x2, y2)] = commands.as_slice()
                && (x1 - x).abs() < 0.5
                && (x2 - x).abs() < 0.5
            {
                out.push((page, y1.min(*y2), y1.max(*y2)));
            }
        }
    }
    out
}

/// A text-only page-break switch whose two-column definition carries a solid divider.
fn switched_with_divider(paras: usize) -> Document {
    let mut doc = document(paras);
    doc.sections[0].paragraphs[0].controls.push(column_def(1));
    let mut cold = column_def(2);
    if let Control::Generic(g) = &mut cold {
        g.column_def
            .as_mut()
            .expect("column_def builds one")
            .divider = Some(hwp_model::BorderLine {
            line_type: 1,
            width: 1,
            color: 0,
        });
    }
    doc.sections[0].paragraphs[1].controls.push(cold);
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc
}

/// The divider x: the gap midpoint of the switched pair (Hancom 297.60 on the #780 probes).
fn switched_divider_x(doc: &Document) -> f32 {
    let f = frames(doc);
    let gap = 2268.0 / 100.0;
    f.left + (f.width - gap) / 2.0 + gap / 2.0
}

/// #780 probe a (B22): with a short switched body the divider runs on the switched page only,
/// from the body top to the bottom of the lowest saved line in either column, not to the body
/// bottom. Hancom: 297.60, 107.76 to 209.16, the last line's v_pos + line height.
#[test]
fn b22_divider_spans_the_switched_page_to_its_lowest_line() {
    let mut doc = switched_with_divider(4);
    let lines = [(0, 1000), (1600, 1000), (3200, 1000)];
    for (para, (v_pos, line_height)) in doc.sections[0].paragraphs[1..].iter_mut().zip(lines) {
        para.line_segs = vec![LineSeg {
            text_start: 0,
            v_pos,
            line_height,
            text_height: line_height,
            baseline_gap: line_height * 85 / 100,
            line_spacing: 600,
            col_start: 0,
            seg_width: 20000,
            flags: 0,
        }];
    }
    let f = frames(&doc);
    let x = switched_divider_x(&doc);
    let found = vertical_lines_at(&layout(&doc), x);
    assert_eq!(
        found.len(),
        1,
        "one divider, on the switched page: {found:?}"
    );
    let (page, top, bottom) = found[0];
    assert_eq!(page, 1, "the switch opens page 2");
    assert!(
        (top - f.top).abs() < 0.05,
        "top {top} vs body top {}",
        f.top
    );
    let want = f.top + (3200.0 + 1000.0) / 100.0;
    assert!((bottom - want).abs() < 0.05, "bottom {bottom} vs {want}");
}

/// #780 probe b (B22): a switched body that runs on draws the divider on every switched page,
/// each from the body top to that page's lowest line, never on the one-column page before.
#[test]
fn b22_divider_repeats_on_every_switched_page_within_the_body() {
    let doc = switched_with_divider(85);
    let f = frames(&doc);
    let x = switched_divider_x(&doc);
    let list = layout(&doc);
    let found = vertical_lines_at(&list, x);
    let switched_pages = list.pages.len() - 1;
    assert!(switched_pages >= 2, "the body must span two switched pages");
    assert_eq!(
        found.iter().map(|l| l.0).collect::<Vec<_>>(),
        (1..list.pages.len()).collect::<Vec<_>>(),
        "one divider per switched page: {found:?}"
    );
    for &(_, top, bottom) in &found {
        assert!(
            (top - f.top).abs() < 0.05,
            "top {top} vs body top {}",
            f.top
        );
        assert!(
            bottom > f.top && bottom <= f.bottom + 0.05,
            "bottom {bottom} in the body"
        );
    }
    let last = found.last().expect("checked above");
    assert!(
        last.2 < found[0].2 - 1.0,
        "the last page's divider stops at its own lowest line: {found:?}"
    );
}

/// #780 (B22): an empty paragraph is a line, so trailing empty paragraphs in the switched body
/// lower the divider to their own bottom.
#[test]
fn b22_divider_reaches_trailing_empty_lines() {
    let text_only = switched_with_divider(6);
    let mut trailing = switched_with_divider(12);
    for para in &mut trailing.sections[0].paragraphs[6..] {
        para.chars.clear();
        para.char_shape_runs.truncate(1);
    }
    let x = switched_divider_x(&text_only);
    let bottom = |doc: &Document| {
        let found = vertical_lines_at(&layout(doc), x);
        assert_eq!(found.len(), 1, "one divider: {found:?}");
        found[0].2
    };
    let (short, long) = (bottom(&text_only), bottom(&trailing));
    assert!(
        long > short + 20.0,
        "six empty lines lower the divider: {short} -> {long}"
    );
}

/// #780 (B22): a saved empty paragraph (one zero-length line seg) is a line too, so trailing
/// saved blank lines lower the divider to the last one's v_pos + line height.
#[test]
fn b22_divider_reaches_trailing_saved_blank_lines() {
    let mut doc = switched_with_divider(6);
    let seg = |v_pos| LineSeg {
        text_start: 0,
        v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: 0,
        seg_width: 20000,
        flags: 0,
    };
    for (n, para) in doc.sections[0].paragraphs[1..].iter_mut().enumerate() {
        if n >= 2 {
            para.chars.clear();
            para.char_shape_runs.truncate(1);
        }
        para.line_segs = vec![seg(n as i32 * 1600)];
    }
    let f = frames(&doc);
    let found = vertical_lines_at(&layout(&doc), switched_divider_x(&doc));
    assert_eq!(found.len(), 1, "one divider: {found:?}");
    let want = f.top + (4.0 * 1600.0 + 1000.0) / 100.0;
    assert!(
        (found[0].2 - want).abs() < 0.05,
        "bottom {} vs the last saved blank line {want}",
        found[0].2
    );
}

#[test]
fn b22_divider_stops_at_the_body_bottom_after_a_trailing_blank() {
    let mut doc = switched_with_divider(3);
    let f = frames(&doc);
    let paras = &mut doc.sections[0].paragraphs;
    paras[1].line_segs = vec![LineSeg {
        text_start: 0,
        v_pos: ((f.bottom - f.top) * 100.0).round() as i32 - 1100,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 0,
        col_start: 0,
        seg_width: 20000,
        flags: 0,
    }];
    paras[2].chars.clear();
    paras[2].char_shape_runs.truncate(1);

    let found = vertical_lines_at(&layout(&doc), switched_divider_x(&doc));
    assert_eq!(found.len(), 1, "one switched divider: {found:?}");
    let bottom = found[0].2;
    assert!(
        (bottom - f.bottom).abs() < 0.05,
        "divider ends at the body bottom: {bottom} vs {}",
        f.bottom
    );
}

/// #787: a text-only mid-page switch. Paragraphs 0..3 are one column (v_pos 0, 1600, 3200 from
/// the body top); paragraph 3 switches to two columns with a divider and no page break. The
/// switched paragraphs carry Hancom's region-relative saved v_pos (`switched`, one line each);
/// a v_pos reset is a column top, so the body fills left, then right, then the next page.
fn mid_page_switch(switched: &[i32]) -> Document {
    let mut doc = switched_with_divider(3 + switched.len());
    doc.sections[0].paragraphs[1].controls.clear();
    doc.sections[0].paragraphs[1].header.break_type &= !0x04;
    let mut cold = column_def(2);
    if let Control::Generic(g) = &mut cold {
        g.column_def
            .as_mut()
            .expect("column_def builds one")
            .divider = Some(hwp_model::BorderLine {
            line_type: 1,
            width: 1,
            color: 0,
        });
    }
    doc.sections[0].paragraphs[3].controls.push(cold);
    for (n, para) in doc.sections[0].paragraphs[..3].iter_mut().enumerate() {
        para.line_segs = vec![saved_line(n as i32 * 1600, 40000)];
    }
    for (&v_pos, para) in switched.iter().zip(&mut doc.sections[0].paragraphs[3..]) {
        para.line_segs = vec![saved_line(v_pos, 20000)];
    }
    doc
}

/// A saved one-line cache: `v_pos` and a 1000-unit line, 600 spacing.
fn saved_line(v_pos: i32, seg_width: i32) -> LineSeg {
    LineSeg {
        text_start: 0,
        v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: 0,
        seg_width,
        flags: 0,
    }
}

/// The bottom of the one-column flow above the switch: the third line's v_pos + its height.
fn one_column_bottom(doc: &Document) -> f32 {
    frames(doc).top + (3200.0 + 1000.0) / 100.0
}

/// #787 probes d and f-j (B22): a text-only mid-page switch opens both columns on the same
/// page, 1136 HWPUNIT below the bottom of the last one-column line, and the switched lines
/// count from that region top. The right
/// column (four lines) is taller than the left (three), so the divider, which runs from the
/// region top to the lowest line in either column, is exactly the right column's extent; a
/// right column counted from the body top would end higher. Main fell back to one column and
/// opened a page at every v_pos reset.
#[test]
fn b22_mid_page_switch_opens_both_columns_at_the_region_top() {
    let doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let list = layout(&doc);
    assert_eq!(
        list.pages.len(),
        1,
        "the switched body stays on the switch page"
    );
    let found = vertical_lines_at(&list, switched_divider_x(&doc));
    assert_eq!(found.len(), 1, "one divider, on the switch page: {found:?}");
    let (page, top, bottom) = found[0];
    assert_eq!(page, 0);
    let region_top = one_column_bottom(&doc) + 11.36;
    assert!(
        (top - region_top).abs() < 0.05,
        "the region opens 1136 below the last one-column line: {found:?} vs {region_top}"
    );
    let want = region_top + (4800.0 + 1000.0) / 100.0;
    assert!(
        (bottom - want).abs() < 0.05,
        "the right column counts from the region top: bottom {bottom} vs {want}"
    );
}

/// #787 probes d and g (B22): a switched body that runs on continues both columns from the body
/// top on the next page, where the divider starts at the body top again.
#[test]
fn b22_mid_page_switch_continues_at_the_body_top() {
    let mut lines: Vec<i32> = (0..6).map(|n| n * 1600).collect();
    lines.extend((0..6).map(|n| n * 1600));
    lines.extend((0..2).map(|n| n * 1600));
    let doc = mid_page_switch(&lines);
    let f = frames(&doc);
    let list = layout(&doc);
    assert_eq!(list.pages.len(), 2, "the third column top is a page top");
    let found = vertical_lines_at(&list, switched_divider_x(&doc));
    assert_eq!(
        found.iter().map(|l| l.0).collect::<Vec<_>>(),
        vec![0, 1],
        "one divider per switched page: {found:?}"
    );
    assert!(found[0].1 >= one_column_bottom(&doc) - 0.05, "{found:?}");
    let (_, top, bottom) = found[1];
    assert!(
        (top - f.top).abs() < 0.05,
        "page 2 starts at the body top: {found:?}"
    );
    let want = f.top + (1600.0 + 1000.0) / 100.0;
    assert!((bottom - want).abs() < 0.05, "bottom {bottom} vs {want}");
}

/// #787 and #789: a mid-page switch whose body holds a page-relative picture keeps the fallback,
/// which paints no divider and pages at the v_pos resets: #789 measured pictures that are
/// treat-as-char or placed from their paragraph only.
#[test]
fn b22_mid_page_switch_with_an_object_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[4]
        .controls
        .push(Control::Picture(front((PAGE, START), (COLUMN, START))));
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider on the fallback"
    );
    assert!(
        list.pages.len() > 1,
        "the fallback pages at the v_pos resets"
    );
}

/// #787 probe g (B22): near the page bottom each column holds one paragraph whose line is saved
/// at v_pos 150 (its space-before); the right column's line repeats the left one's v_pos, which
/// opens the right column, and the next reset opens the next page. The divider on the switch
/// page ends at that one line's bottom.
#[test]
fn b22_mid_page_switch_opens_a_column_at_a_repeated_v_pos() {
    let doc = mid_page_switch(&[150, 150, 0, 1600]);
    let list = layout(&doc);
    assert_eq!(list.pages.len(), 2, "the third column top is a page top");
    let found = vertical_lines_at(&list, switched_divider_x(&doc));
    assert_eq!(found.len(), 2, "{found:?}");
    let region_top = one_column_bottom(&doc) + 11.36;
    let want = region_top + (150.0 + 1000.0) / 100.0;
    assert!(
        (found[0].2 - want).abs() < 0.05,
        "one line per column on the switch page: bottom {} vs {want}",
        found[0].2
    );
}

/// #787 (B22): the region top is measured only below a saved line. A mid-page switch after a
/// cacheless paragraph keeps the prior behavior: no divider, and a page at every v_pos reset.
#[test]
fn b22_mid_page_switch_after_a_cacheless_paragraph_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[2].line_segs.clear();
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider after a cacheless paragraph"
    );
    assert!(
        list.pages.len() > 1,
        "the fallback pages at the v_pos resets"
    );
}

/// #787 (B22, #789): an object drawn in the one-column part may end below its host line, which
/// no probe measured, so a mid-page switch below one keeps the prior behavior.
#[test]
fn b22_mid_page_switch_below_a_one_column_object_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[1]
        .controls
        .push(Control::Picture(front((PAGE, START), (COLUMN, START))));
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider below a one-column object"
    );
    assert!(
        list.pages.len() > 1,
        "the fallback pages at the v_pos resets"
    );
}

/// #787 (B22, probes d and f-j): both columns open at the region top, so a cacheless switched
/// body (a `paper build` preview) starts its left column there, as it starts at the body top
/// after a page-break switch: the left column's extent below the divider top is the same in
/// both. A left column that flowed from the one-column flow position, above the region top,
/// would end higher.
#[test]
fn b22_mid_page_switch_cacheless_body_starts_at_the_region_top() {
    let cacheless = |mut doc: Document| {
        for para in &mut doc.sections[0].paragraphs[3..] {
            para.line_segs.clear();
        }
        let found = vertical_lines_at(&layout(&doc), switched_divider_x(&doc));
        assert_eq!(found.len(), 1, "one divider: {found:?}");
        found[0]
    };
    let region_top = one_column_bottom(&mid_page_switch(&[0])) + 11.36;
    let mid = cacheless(mid_page_switch(&[0, 1600, 3200]));
    let mut at_break = mid_page_switch(&[0, 1600, 3200]);
    at_break.sections[0].paragraphs[3].header.break_type |= 0x04;
    let page = cacheless(at_break);
    assert!(
        (mid.1 - region_top).abs() < 0.05,
        "divider at the region top: {mid:?}"
    );
    assert!(
        ((mid.2 - mid.1) - (page.2 - page.1)).abs() < 0.05,
        "the cacheless left column flows from the region top: {mid:?} vs page-break {page:?}"
    );
}

/// #789: the mid-page switch of `b22_mid_page_switch_opens_both_columns_at_the_region_top` with
/// `control` anchored on paragraph `at` (index 4 is the left column's second line, index 7 the
/// right column's first). Whether the measured switch took it: one page and one divider from
/// the region top, where the fallback pages at the v_pos resets and paints no divider.
fn mid_page_switch_takes(at: usize, code: u16, ctrl_id: [u8; 4], control: Control) -> bool {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    push_ctrl(&mut doc.sections[0].paragraphs[at], code, ctrl_id, control);
    let list = layout(&doc);
    let found = vertical_lines_at(&list, switched_divider_x(&doc));
    let region_top = one_column_bottom(&doc) + 11.36;
    list.pages.len() == 1 && found.len() == 1 && (found[0].1 - region_top).abs() < 0.05
}

/// An inline (treat-as-char) equation, sized, in the HWPX form (no object-common header).
fn inline_equation() -> Control {
    let Control::Generic(mut g) = equation((PARA_V, START), (PARA_H, START), true) else {
        unreachable!("equation builds a generic control")
    };
    let e = g.equation.as_mut().expect("an equation");
    e.inline = true;
    e.placement = Some(GsoPlacement {
        treat_as_char: true,
        ..Default::default()
    });
    Control::Generic(g)
}

/// A footnote holding one line of text.
fn footnote() -> Control {
    Control::Generic(list_control(
        *b"fn  ",
        vec![Paragraph {
            chars: "NOTE".chars().map(HwpChar::Text).collect(),
            ..Paragraph::default()
        }],
    ))
}

/// #789 probes T1, E1 and P1 (B22): a treat-as-char table, equation or picture in a mid-page
/// switched body rides its saved line in the column order (Hancom drew each in the left column
/// at the line's left edge, and the text after it moved down by the line's growth only), so the
/// measured switch takes the body. Main fell back to one column.
#[test]
fn b22_mid_page_switch_takes_inline_objects() {
    let mut pic = picture(GsoPlacement {
        treat_as_char: true,
        ..Default::default()
    });
    pic.treat_as_char = true;
    for (what, ctrl_id, control) in [
        ("table", *b"tbl ", Control::Table(table(2000))),
        ("equation", *b"eqed", inline_equation()),
        ("picture", *b"gso ", Control::Picture(pic)),
    ] {
        assert!(
            mid_page_switch_takes(4, 11, ctrl_id, control),
            "an inline {what} keeps the measured mid-page switch"
        );
    }
}

/// #789 probes T3 and P3 (B22): an in-front table or picture placed from its paragraph takes no
/// flow room in a mid-page switched body (every line matched the text-only control C0), as
/// after a page-break switch (#730 L1).
#[test]
fn b22_mid_page_switch_takes_b20_objects() {
    let pic = front((PARA_V, START), (COLUMN, START));
    assert!(mid_page_switch_takes(
        4,
        11,
        *b"gso ",
        Control::Picture(pic)
    ));
    let mut t = table(2000);
    t.placement = Some(placement(
        (PARA_V, START),
        (COLUMN, START),
        TextWrap::InFrontOfText,
    ));
    assert!(mid_page_switch_takes(4, 11, *b"tbl ", Control::Table(t)));
}

/// #789 probes T2, E2 and P2 (B22): a top-and-bottom float moves the switched text below its
/// box, which the switched layout does not model, so it keeps the fallback.
#[test]
fn b22_mid_page_switch_with_a_top_and_bottom_float_keeps_the_fallback() {
    let wrap = |p: GsoPlacement| GsoPlacement {
        text_wrap: TextWrap::TopAndBottom,
        ..p
    };
    let p = wrap(placement(
        (PARA_V, START),
        (COLUMN, START),
        TextWrap::Square,
    ));
    let mut t = table(2000);
    t.placement = Some(p.clone());
    let Control::Generic(mut eq) = equation((PARA_V, START), (COLUMN, START), true) else {
        unreachable!("equation builds a generic control")
    };
    let e = eq.equation.as_mut().expect("an equation");
    e.placement = Some(p.clone());
    e.raw_attrs = Some("zOrder=\"0\" textWrap=\"TOP_AND_BOTTOM\"".to_string());
    for (what, ctrl_id, control) in [
        ("table", *b"tbl ", Control::Table(t)),
        ("equation", *b"eqed", Control::Generic(eq)),
        ("picture", *b"gso ", Control::Picture(picture(p.clone()))),
    ] {
        assert!(
            !mid_page_switch_takes(4, 11, ctrl_id, control),
            "a top-and-bottom {what} keeps the fallback"
        );
    }
}

/// #789 (B22, AC3): the inline objects are measured in a mid-page switched body only. A
/// page-break switch whose body holds an inline table keeps the prior behavior, the one-column
/// fallback that pages at the v_pos resets.
#[test]
fn b22_page_break_switch_with_an_inline_table_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[3].header.break_type |= 0x04;
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        11,
        *b"tbl ",
        Control::Table(table(2000)),
    );
    let list = layout(&doc);
    assert!(
        list.pages.len() > 2,
        "the fallback pages at the v_pos resets: {} pages",
        list.pages.len()
    );
}

/// #789 journal template probes v0-v3 (B22): Hancom sets a footnote's note under its anchor's
/// column (footnote placement EACH_COLUMN), and on a page holding a note the switched divider
/// runs to the body bottom (v0 and v2: 762.72, the body bottom; v1 without the note: the lowest
/// line, 711.12). The body renderer sets notes from the body left, so a left-column anchor takes
/// the switch with the divider to the body bottom, and a right-column anchor keeps the fallback.
#[test]
fn b22_mid_page_switch_with_a_footnote_follows_its_column() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        footnote(),
    );
    let f = frames(&doc);
    let list = layout(&doc);
    let found = vertical_lines_at(&list, switched_divider_x(&doc));
    assert_eq!(list.pages.len(), 1, "a left-column note takes the switch");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        (found[0].2 - f.bottom).abs() < 0.05,
        "the divider runs to the body bottom on a page with a note: {found:?} vs {}",
        f.bottom
    );
    assert!(
        !mid_page_switch_takes(7, code, *b"fn  ", footnote()),
        "a right-column note keeps the fallback"
    );
}

/// The committed journal template (#789 AC2), read from `fixtures/samples`.
fn journal_template() -> Document {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/journal-template.hwp");
    hwp5::read_document(&path)
        .expect("the committed journal template reads")
        .document
}

/// #1038: a bookmark in any paragraph of the switched body, which holds a footnote, an inline table,
/// a picture and an equation, leaves the switch, the divider and the text as they are.
#[test]
fn b22_journal_template_keeps_its_switch_with_a_bookmark() {
    let drawn = |doc: &Document| {
        let list = layout(doc);
        let lines = vertical_lines_at(&list, 297.64);
        let pages = list.pages.iter().enumerate();
        let glyphs = pages.flat_map(|(page, drawn)| {
            drawn.items.iter().filter_map(move |item| match item {
                Item::Glyphs { x, y, run } => Some((page, *x, *y, run.text.clone())),
                _ => None,
            })
        });
        (format!("{lines:?}"), glyphs.collect::<Vec<_>>())
    };
    let plain = drawn(&journal_template());
    for at in 1..journal_template().sections[0].paragraphs.len() {
        let mut doc = journal_template();
        let para = &mut doc.sections[0].paragraphs[at];
        let end = para.chars.pop();
        let mark = Control::Generic(list_control(*b"bokm", vec![]));
        push_ctrl(para, 22, *b"bokm", mark);
        para.chars.extend(end);
        assert!(drawn(&doc) == plain, "paragraph {at}");
    }
}

/// #789 AC2 (B22): the journal template's mid-page switched body holds an inline captioned
/// table, an inline equation, an inline picture and a left-column footnote, all measured, so the
/// measured switch takes it and the divider starts at the region top (Hancom 487.56): the last
/// one-column line's saved v_pos + height + 1136 HWPUNIT, which no host font moves.
#[test]
fn b22_journal_template_takes_the_mid_page_switch() {
    let doc = journal_template();
    let list = layout(&doc);
    let found = vertical_lines_at(&list, 297.64);
    assert!(
        found
            .first()
            .is_some_and(|&(page, top, _)| page == 0 && (top - 487.52).abs() < 0.05),
        "the divider opens at the region top: {found:?}"
    );
}

/// #789 AC2 under `HWP_GOLDEN=1` (page counts may depend on host fonts, REVIEW.md): Hancom lays
/// the journal template out on 2 pages, the divider from 487.56 to the body bottom 762.72 on
/// page 1 (it holds the footnote) and from the body top 107.76 to the lowest line 504.60 on page
/// 2 (Hancom PDF vector paths; each end sits within one PDF grid step plus half the stroke).
#[test]
fn b22_journal_template_matches_hancom_pages_and_divider() {
    if std::env::var_os("HWP_GOLDEN").is_none() {
        return;
    }
    let doc = journal_template();
    let list = layout(&doc);
    assert_eq!(list.pages.len(), 2, "Hancom: 2 pages");
    let found = vertical_lines_at(&list, 297.64);
    let want = [(0, 487.56, 762.72), (1, 107.76, 504.60)];
    assert_eq!(found.len(), want.len(), "{found:?}");
    for (got, want) in found.iter().zip(want) {
        assert_eq!(got.0, want.0, "{found:?}");
        assert!(
            (got.1 - want.1).abs() < 0.3 && (got.2 - want.2).abs() < 0.3,
            "{got:?} vs Hancom {want:?}"
        );
    }
}

/// #789 review: the probes measured inline objects on Hancom's saved lines only, so a cacheless
/// paragraph holding an inline table (a `paper build` preview) keeps the fallback.
#[test]
fn b22_mid_page_switch_with_a_cacheless_inline_table_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let para = &mut doc.sections[0].paragraphs[4];
    para.line_segs.clear();
    push_ctrl(para, 11, *b"tbl ", Control::Table(table(2000)));
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider on the fallback"
    );
}

/// #789 review: cell text is laid out without equation measurement in a switched section, so an
/// inline table whose cell holds an unsized inline equation keeps the fallback, as a B20
/// object's text does.
#[test]
fn b22_mid_page_switch_with_an_unsized_equation_in_a_cell_keeps_the_fallback() {
    let Control::Generic(mut eq) = equation((PAGE, START), (PAGE, START), false) else {
        unreachable!("equation builds a generic control")
    };
    let e = eq.equation.as_mut().expect("an equation");
    e.inline = true;
    e.width = 0;
    e.height = 0;
    let mut t = table(2000);
    let cell = &mut t.cells[0].paragraphs[0];
    push_ctrl(cell, 11, *b"eqed", Control::Generic(eq));
    assert!(!mid_page_switch_takes(4, 11, *b"tbl ", Control::Table(t)));
}

/// #789 review: a footnote inside a B20 object is not placed by its anchor's column, so an
/// in-front table holding one keeps the fallback.
#[test]
fn b22_mid_page_switch_with_a_note_inside_a_b20_table_keeps_the_fallback() {
    let mut t = table(2000);
    t.placement = Some(placement(
        (PARA_V, START),
        (COLUMN, START),
        TextWrap::InFrontOfText,
    ));
    push_ctrl(
        &mut t.cells[0].paragraphs[0],
        hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        *b"fn  ",
        footnote(),
    );
    assert!(!mid_page_switch_takes(7, 11, *b"tbl ", Control::Table(t)));
}

/// #789 probe v3 and review: a switched body's note sits under its column (EACH_COLUMN), so a
/// long left-column note wraps within the left column and never crosses the divider. Glyph
/// widths come from host fonts, so this runs under `HWP_GOLDEN=1` only (REVIEW.md).
#[test]
fn b22_mid_page_switch_note_wraps_within_its_column() {
    if std::env::var_os("HWP_GOLDEN").is_none() {
        return;
    }
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let Control::Generic(mut note) = footnote() else {
        unreachable!("footnote builds a generic control")
    };
    note.paragraph_lists[0].paragraphs[0].chars =
        "note text ".repeat(40).chars().map(HwpChar::Text).collect();
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        Control::Generic(note),
    );
    let f = frames(&doc);
    let divider = switched_divider_x(&doc);
    let mut store = FontStore::new();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert_eq!(list.pages.len(), 1, "a left-column note takes the switch");
    let region_bottom = one_column_bottom(&doc) + 11.36 + (4800.0 + 1000.0) / 100.0;
    let note_runs: Vec<(f32, f32)> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { x, y, run } if *y > region_bottom && *y <= f.bottom => {
                Some((*x, *x + run.width_pt))
            }
            _ => None,
        })
        .collect();
    assert!(!note_runs.is_empty(), "the note is drawn");
    assert!(
        note_runs.iter().all(|&(_, right)| right <= divider),
        "the note stays in the left column: {note_runs:?} vs divider {divider}"
    );
}

/// #789 review (design row F2): a paragraph that mixes a B20 picture with an inline table keeps
/// main's placement for both, which the switch does not measure, so it keeps the fallback.
#[test]
fn b22_mid_page_switch_with_a_b20_and_an_inline_object_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let para = &mut doc.sections[0].paragraphs[4];
    push_ctrl(
        para,
        11,
        *b"gso ",
        Control::Picture(front((PARA_V, START), (COLUMN, START))),
    );
    push_ctrl(para, 11, *b"tbl ", Control::Table(table(2000)));
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider on the fallback"
    );
}

/// #789 review: the footnote column follows the body layout's saved boundary flags first. A
/// line flagged as a column start (bit 1) opens the right column even at a higher v_pos, so a
/// footnote on it keeps the fallback.
#[test]
fn b22_mid_page_switch_note_on_a_flagged_column_start_keeps_the_fallback() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 4800, 6400]);
    doc.sections[0].paragraphs[6].line_segs[0].flags = 0x2;
    push_ctrl(
        &mut doc.sections[0].paragraphs[6],
        code,
        *b"fn  ",
        footnote(),
    );
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "a right-column note keeps the fallback"
    );
}

/// #789 review: a note anchored in the one-column part keeps the body width while a switched
/// note takes the column width, a pair no probe measured, so it keeps the fallback.
#[test]
fn b22_mid_page_switch_with_notes_on_both_sides_keeps_the_fallback() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    push_ctrl(
        &mut doc.sections[0].paragraphs[1],
        code,
        *b"fn  ",
        footnote(),
    );
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        footnote(),
    );
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider on the fallback"
    );
}

/// #789 review (AC3): only a switched body's own footnote was measured to lengthen the divider.
/// A text-only #787 switch whose footnote is anchored in the one-column part keeps the divider
/// at its lowest line.
#[test]
fn b22_mid_page_switch_with_a_prefix_note_keeps_the_line_extent() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    push_ctrl(
        &mut doc.sections[0].paragraphs[1],
        code,
        *b"fn  ",
        footnote(),
    );
    let found = vertical_lines_at(&layout(&doc), switched_divider_x(&doc));
    assert_eq!(found.len(), 1, "{found:?}");
    let want = one_column_bottom(&doc) + 11.36 + (4800.0 + 1000.0) / 100.0;
    assert!(
        (found[0].2 - want).abs() < 0.05,
        "the divider ends at the lowest line: {found:?} vs {want}"
    );
}

/// #789 review: the body lays out a paragraph's objects from its first line's top, so an inline
/// table anchored on a later saved line of the paragraph keeps the fallback.
#[test]
fn b22_mid_page_switch_with_an_inline_table_on_a_later_line_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let para = &mut doc.sections[0].paragraphs[4];
    para.chars = "first line".chars().map(HwpChar::Text).collect();
    let mut second = saved_line(2400, 20000);
    second.text_start = 10;
    para.line_segs.push(second);
    push_ctrl(para, 11, *b"tbl ", Control::Table(table(2000)));
    let list = layout(&doc);
    assert!(
        vertical_lines_at(&list, switched_divider_x(&doc)).is_empty(),
        "no divider on the fallback"
    );
}

/// Paragraph 4 of the mid-page switch with a second saved line after it: `v_pos` 0 (a reset,
/// the right column top) or `flags` set on a higher v_pos.
fn with_boundary_line(doc: &mut Document, v_pos: i32, flags: u32) {
    let para = &mut doc.sections[0].paragraphs[4];
    para.chars = "first line".chars().map(HwpChar::Text).collect();
    let mut second = saved_line(v_pos, 20000);
    second.text_start = 10;
    second.flags = flags;
    para.line_segs.push(second);
}

/// Whether a mid-page switch lays out on the fallback: no switched divider.
fn mid_page_switch_falls_back(doc: &Document) -> bool {
    vertical_lines_at(&layout(doc), switched_divider_x(doc)).is_empty()
}

/// #789 narrow ruling (follow-up): a B20 object in a paragraph that crosses a saved column
/// boundary keeps the fallback.
#[test]
fn b22_mid_page_switch_b20_in_a_boundary_crossing_paragraph_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    with_boundary_line(&mut doc, 0, 0);
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        11,
        *b"gso ",
        Control::Picture(front((PARA_V, START), (COLUMN, START))),
    );
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 narrow ruling (follow-up): footnote columns are tracked on saved lines only, so a
/// switched body with a footnote and a cacheless paragraph keeps the fallback.
#[test]
fn b22_mid_page_switch_note_with_a_cacheless_paragraph_keeps_the_fallback() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[5].line_segs.clear();
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        footnote(),
    );
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 narrow ruling (follow-up): a footnote in a paragraph whose saved lines cross a page
/// start keeps the fallback (its note could belong to the later page).
#[test]
fn b22_mid_page_switch_note_in_a_page_crossing_paragraph_keeps_the_fallback() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    with_boundary_line(&mut doc, 2400, 0x1);
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        footnote(),
    );
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 review: an inline object rides its paragraph's first line only while the paragraph's
/// saved lines stay in one column; one whose later line starts a page keeps the fallback.
#[test]
fn b22_mid_page_switch_inline_table_in_a_page_crossing_paragraph_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    with_boundary_line(&mut doc, 2400, 0x1);
    let para = &mut doc.sections[0].paragraphs[4];
    para.chars.insert(
        0,
        HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        },
    );
    para.controls.push(Control::Table(table(2000)));
    para.line_segs[1].text_start += 8;
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 review: the probes held one inline object per paragraph; two inline tables on one line
/// keep the fallback.
#[test]
fn b22_mid_page_switch_with_two_inline_objects_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    let para = &mut doc.sections[0].paragraphs[4];
    push_ctrl(para, 11, *b"tbl ", Control::Table(table(2000)));
    push_ctrl(para, 11, *b"tbl ", Control::Table(table(2000)));
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 review: a B20 object whose paragraph's first saved line starts a page keeps the
/// fallback; the object would be queued before the body opens the new page.
#[test]
fn b22_mid_page_switch_b20_on_a_page_start_first_line_keeps_the_fallback() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[4].line_segs[0].flags = 0x1;
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        11,
        *b"gso ",
        Control::Picture(front((PARA_V, START), (COLUMN, START))),
    );
    assert!(mid_page_switch_falls_back(&doc));
}

/// #789 review: a footnote whose single-line paragraph starts a page keeps the fallback; the
/// column tracker would otherwise class its anchor as left-column on the previous page.
#[test]
fn b22_mid_page_switch_note_on_a_page_start_first_line_keeps_the_fallback() {
    let code = hwp_model::ctrl_char::FOOTNOTE_ENDNOTE;
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[4].line_segs[0].flags = 0x1;
    push_ctrl(
        &mut doc.sections[0].paragraphs[4],
        code,
        *b"fn  ",
        footnote(),
    );
    assert!(mid_page_switch_falls_back(&doc));
}

/// #881: bit 1 describes a COLDEF, including in a foreign document. It is
/// not evidence that the prefix or a switched object has measured geometry.
#[test]
fn foreign_coldef_bit_preserves_b22_fallback() {
    let mut failures = Vec::new();
    for cacheless in [false, true] {
        let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
        doc.meta.source_format = "hwp5".into();
        doc.sections[0].paragraphs[3].header.break_type = 2;
        if cacheless {
            doc.sections[0].paragraphs[2].line_segs.clear();
        } else {
            doc.sections[0].paragraphs[4]
                .controls
                .push(Control::Picture(front((PAGE, START), (COLUMN, START))));
        }
        let list = layout(&doc);
        if !vertical_lines_at(&list, switched_divider_x(&doc)).is_empty() || list.pages.len() <= 1 {
            failures.push(if cacheless {
                "cacheless prefix"
            } else {
                "unmeasured object"
            });
        }
    }
    assert!(failures.is_empty(), "lost B22 fallback for {failures:?}");
}

#[test]
fn region_origin_matches_b22_before_a_return_to_full_width() {
    // The flowing save for #881 has no explicit breaks. The later return
    // must not change the origin of the first, plain-text switch.
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800, 0]);
    let tail = doc.sections[0].paragraphs.last_mut().unwrap();
    tail.controls.push(column_def(1));
    tail.line_segs[0].seg_width = 40000;
    let list = layout(&doc);
    let lines = vertical_lines_at(&list, switched_divider_x(&doc));
    let expected = one_column_bottom(&doc) + 11.36;
    assert!(
        lines
            .first()
            .is_some_and(|&(_, y, _)| (y - expected).abs() < 0.01),
        "expected the native region origin {expected}, got {lines:?}"
    );
}

#[test]
fn region_admission_does_not_depend_on_source_format() {
    let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
    doc.sections[0].paragraphs[4]
        .controls
        .push(Control::Picture(front((PAGE, START), (COLUMN, START))));
    for source in ["hwp5", "hwpx", "document-spec-v1", "document-spec-v2"] {
        doc.meta.source_format = source.into();
        assert!(mid_page_switch_falls_back(&doc), "{source} bypassed B22");
    }
}

/// #881 G, H and J. A second multi-column region must start below
/// whichever column ended lower, not below the last paragraph in the file.
#[test]
fn region_origin_uses_the_lowest_line_across_column_counts() {
    for (from, to) in [(1, 3), (1, 4), (2, 3)] {
        for right_taller in [false, true] {
            let mut doc = mid_page_switch(&[0, 1600, 3200, 0, 1600, 3200, 4800]);
            let set_count = |ctrl: &mut Control, count| {
                let Control::Generic(g) = ctrl else {
                    unreachable!()
                };
                g.column_def.as_mut().unwrap().count = count;
            };
            let paras = &mut doc.sections[0].paragraphs;
            let mut next = paras[3].controls[0].clone();
            set_count(&mut next, to);
            let expected = if from == 1 {
                paras[3].controls[0] = next;
                53.36
            } else {
                paras[6].header.break_type = 8;
                paras[7].line_segs[0].v_pos = if right_taller { 4800 } else { 1600 };
                paras[8].controls.push(next);
                paras[8].line_segs[0].v_pos = 0;
                53.36 + if right_taller { 58. } else { 42. } + 11.36
            };
            let f = frames(&doc);
            let x = f.left + (f.width + 22.68) / f32::from(to) - 11.34;
            let lines = vertical_lines_at(&layout(&doc), x);
            assert!(
                lines
                    .iter()
                    .any(|&(_, y, _)| (y - f.top - expected).abs() < 0.02),
                "{from} to {to}, right taller={right_taller}, expected {expected} below body top, got {lines:?}"
            );
        }
    }
}

/// #1022: the rows of an inline table are measured with the table's vertical margins when a cell's
/// own-margin flag is clear, for a fully cached column change too. The saved line of the anchor is
/// 1700 high and so is the row, so the next region starts below 1700, not below the 2400 that the
/// 700 + 700 stored in the cell would give.
#[test]
fn region_origin_ignores_cell_margins_that_are_not_applied() {
    let mut doc = mid_page_switch(&[0, 1600, 0, 0, 1600]);
    let paras = &mut doc.sections[0].paragraphs;
    let mut inline = table(1700);
    inline.inner_margins = [0; 4];
    inline.cells[0].margins = [0, 0, 700, 700];
    inline.cells[0].paragraphs[0].line_segs = vec![saved_line(0, 10000)];
    paras[4].chars.clear();
    paras[4].char_shape_runs.truncate(1);
    push_ctrl(&mut paras[4], 11, *b"tbl ", Control::Table(inline));
    paras[4].line_segs[0].line_height = 1700;
    paras[4].line_segs[0].text_height = 1700;
    paras[5].header.break_type = 8;
    let mut next = paras[3].controls[0].clone();
    let Control::Generic(g) = &mut next else {
        unreachable!()
    };
    g.column_def.as_mut().unwrap().count = 3;
    paras[6].controls.push(next);

    let f = frames(&doc);
    let x = f.left + (f.width + 22.68) / 3. - 11.34;
    let lines = vertical_lines_at(&layout(&doc), x);
    let expected = 53.36 + 16. + 17. + 11.36;
    assert!(
        lines
            .iter()
            .any(|&(_, y, _)| (y - f.top - expected).abs() < 0.02),
        "the third region starts {expected} below the body top, got {lines:?} from {}",
        f.top
    );
}

/// #881 H: only the first two columns have lines before the return to
/// full width. F: a final page with content on the left still has a divider.
#[test]
fn region_dividers_follow_the_last_used_column_on_each_page() {
    let mut spill = mid_page_switch(&[0, 1600, 0, 1600, 0, 1600]);
    spill.sections[0].paragraphs[5].header.break_type = 8;
    let pages = layout(&spill);
    let lines = vertical_lines_at(&pages, switched_divider_x(&spill));
    assert_eq!(
        lines.iter().map(|line| line.0).collect::<Vec<_>>(),
        [0, 1],
        "F: one divider on each page, including the left-only page"
    );

    let mut four = mid_page_switch(&[0, 1600, 0, 1600, 0]);
    let paras = &mut four.sections[0].paragraphs;
    let Control::Generic(g) = &mut paras[3].controls[0] else {
        unreachable!()
    };
    g.column_def.as_mut().unwrap().count = 4;
    paras[5].header.break_type = 8;
    paras[7].controls.push(column_def(1));
    let f = frames(&four);
    let list = layout(&four);
    let counts = [1., 2., 3.].map(|i| {
        let x = f.left + i * (f.width + 22.68) / 4. - 11.34;
        vertical_lines_at(&list, x).len()
    });
    assert_eq!(counts, [1, 1, 0], "H: no divider after empty column three");
}

#[test]
fn equal_zero_positions_after_a_return_open_a_new_page() {
    let mut doc = mid_page_switch(&[0, 1600, 0, 0, 0]);
    let paras = &mut doc.sections[0].paragraphs;
    paras[5].controls.push(column_def(1));
    for p in &mut paras[5..7] {
        p.line_segs[0].seg_width = 40000;
        p.line_segs[0].flags = 0x60000;
    }
    paras[6].line_segs[0].line_height = 60000;
    let next = paras[3].controls[0].clone();
    paras[7].controls.push(next);
    let lines = vertical_lines_at(&layout(&doc), switched_divider_x(&doc));
    assert!(
        lines.iter().any(|&(page, _, _)| page == 1),
        "next divider on the new page: {lines:?}"
    );
}
