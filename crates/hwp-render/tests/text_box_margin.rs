//! Rule B19 (#672): a text box lays its text out inside the box minus its left and right text
//! margins, for the HWPX `hp:drawText/hp:textMargin` and the HWP5 text-box LIST_HEADER
//! (@8/@10 left/right). The probe is a filled inline table in the box text, whose cell rect sits
//! at the line start and spans the line width, so no assertion depends on a host font.

use hwp_model::{
    BorderFillId, Cell, Control, GenericControl, GsoPlacement, HwpUnit, Paragraph, ParagraphList,
    ShapeGeom, ShapeKind, Table,
};
use hwp_render::display::Item;
use hwp_render::{FontStore, RenderIssueAccumulator};

const BOX_W: i32 = 30_000;

/// An inline 1x1 table `width` HU wide filled with `fill`. A table wider than the box is made
/// floating, because only floating tables are clamped to the line width (rule B18), so its
/// drawn width measures the line box.
fn marker_table(fill: BorderFillId, width: i32) -> Table {
    Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: width < BOX_W,
            vert_rel_to: 2,
            horz_rel_to: 3,
            ..Default::default()
        }),
        attr: 1,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: vec![1],
        border_fill: fill,
        table_tail: Vec::new(),
        cells: vec![Cell {
            origin: Default::default(),
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(width),
            height: HwpUnit(1000),
            margins: [0; 4],
            border_fill: fill,
            header_tail: Vec::new(),
            paragraphs: vec![Paragraph::default()],
        }],
        caption: None,
        extras: Vec::new(),
    }
}

fn box_para(fill: BorderFillId, width: i32) -> Paragraph {
    let mut p = Paragraph::default();
    p.controls.push(Control::Table(marker_table(fill, width)));
    p
}

/// Left x, width, top y and height of the only red rect: the marker table's cell.
fn marker(doc: &hwp_model::Document) -> (f32, f32, f32, f32) {
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
    let rects: Vec<_> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { x, y, w, h, fill } if *fill == 0x00ff_0000 => Some((*x, *w, *y, *h)),
            _ => None,
        })
        .collect();
    assert_eq!(rects.len(), 1, "one marker cell: {rects:?}");
    rects[0]
}

fn red_doc() -> (hwp_model::Document, BorderFillId) {
    let mut doc = hwp_convert::from_markdown("x\n");
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00ff_0000),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    doc.sections[0].paragraphs[0].line_segs.clear();
    (doc, fill)
}

/// An HWPX-shaped text box (structured `gso_shapes`) holding a marker table `marker_w` wide.
fn hwpx_box(margins: Option<[u16; 4]>, marker_w: i32) -> (f32, f32, f32, f32) {
    aligned_hwpx_box(margins, marker_w, None)
}

/// [`hwpx_box`] with the vertical alignment the shape states (`hp:subList@vertAlign`).
fn aligned_hwpx_box(
    margins: Option<[u16; 4]>,
    marker_w: i32,
    text_vert_align: Option<u8>,
) -> (f32, f32, f32, f32) {
    let (mut doc, fill) = red_doc();
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists: vec![ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![box_para(fill, marker_w)],
            }],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![ShapeGeom {
                placement: None,
                kind: ShapeKind::Rect,
                x: 0,
                y: 0,
                w: BOX_W,
                h: 5_000,
                points: Vec::new(),
                fill: 0xFFFF_FFFF,
                fill_gradient: None,
                border_color: 0xFFFF_FFFF,
                border_width: 0,
                round_ratio: 0,
                border_style: 0,
                arrow_start: 0,
                arrow_end: 0,
                anchored: true,
                description: None,
                image_fill_dropped: false,
                text_margins: margins,
                text_vert_align,
            }],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
    marker(&doc)
}

/// An HWP5-shaped text box (`gso ` with object-common bytes and a LIST_HEADER carrying the text
/// margins at @8..@16, as Hancom saved them for `issue-672/textbox.hwpx`).
fn hwp5_box(margins: [u16; 4], marker_w: i32) -> (f32, f32, f32, f32) {
    let (mut doc, fill) = red_doc();
    // Object common: attr bit 0 treat-as-char, offsets 0, width @12, height @16.
    let mut data = vec![0u8; 36];
    data[0..4].copy_from_slice(&1u32.to_le_bytes());
    data[12..16].copy_from_slice(&BOX_W.to_le_bytes());
    data[16..20].copy_from_slice(&5_000i32.to_le_bytes());
    let mut header = vec![0u8; 33];
    header[0..4].copy_from_slice(&1u32.to_le_bytes());
    for (i, m) in margins.iter().enumerate() {
        header[8 + 2 * i..10 + 2 * i].copy_from_slice(&m.to_le_bytes());
    }
    header[16..20].copy_from_slice(&BOX_W.to_le_bytes());
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"gso ",
            data,
            paragraph_lists: vec![ParagraphList {
                header_data: header,
                paragraphs: vec![box_para(fill, marker_w)],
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
    marker(&doc)
}

#[test]
fn hwpx_text_box_text_starts_one_left_text_margin_in() {
    // Distinct sides so a swapped field fails: left 14.17 pt, right 5.67 pt.
    let margins = [1417, 567, 283, 283];
    let base = hwpx_box(None, 5_000);
    let inset = hwpx_box(Some(margins), 5_000);
    assert!(
        (inset.0 - base.0 - 14.17).abs() < 0.01,
        "HWPX text start {} must be {} + 14.17",
        inset.0,
        base.0
    );
    // A marker as wide as the box is narrowed to the inner width (box - L - R), as Hancom's
    // Save As caches store seg_width = width - L - R.
    let wide = hwpx_box(Some(margins), BOX_W + 5_000);
    assert!(
        (wide.1 - (300.0 - 14.17 - 5.67)).abs() < 0.01,
        "HWPX line width {} must be 300 - 14.17 - 5.67",
        wide.1
    );
}

#[test]
fn hwp5_text_box_text_starts_one_left_text_margin_in() {
    let margins = [1417, 567, 283, 283];
    let base = hwp5_box([0; 4], 5_000);
    let inset = hwp5_box(margins, 5_000);
    assert!(
        (inset.0 - base.0 - 14.17).abs() < 0.01,
        "HWP5 text start {} must be {} + 14.17",
        inset.0,
        base.0
    );
    let wide = hwp5_box(margins, BOX_W + 5_000);
    assert!(
        (wide.1 - (300.0 - 14.17 - 5.67)).abs() < 0.01,
        "HWP5 line width {} must be 300 - 14.17 - 5.67",
        wide.1
    );
}

/// The Hancom PDF of `issue-672/textbox.hwpx` starts the text one top margin below the box top.
#[test]
fn text_starts_one_top_text_margin_down() {
    let margins = [283, 283, 567, 141];
    for (format, base, inset) in [
        (
            "HWPX",
            hwpx_box(Some([283, 283, 0, 0]), 5_000),
            hwpx_box(Some(margins), 5_000),
        ),
        (
            "HWP5",
            hwp5_box([283, 283, 0, 0], 5_000),
            hwp5_box(margins, 5_000),
        ),
    ] {
        assert!(
            (inset.2 - base.2 - 5.67).abs() < 0.01,
            "{format} text top {} must be {} + 5.67",
            inset.2,
            base.2
        );
    }
}

/// Hangul centers the text between the top and bottom margins and ends bottom text one bottom
/// margin above the box edge (#879).
#[test]
fn hwpx_text_box_text_takes_the_stated_vertical_alignment() {
    let margins = Some([283, 283, 1000, 400]);
    let y = |align| aligned_hwpx_box(margins, 5_000, align).2;
    let (top, center, bottom) = (y(Some(0)), y(Some(1)), y(Some(2)));
    assert_eq!(
        y(None),
        top,
        "an unstated alignment keeps the text at the top"
    );
    assert!(top < center && center < bottom, "{top} {center} {bottom}");
    assert!(
        ((center - top) * 2.0 - (bottom - top)).abs() < 0.01,
        "{top} {center} {bottom}"
    );
    // The box grows no text of its own, so a larger bottom margin moves bottom text up by it.
    let higher = aligned_hwpx_box(Some([283, 283, 1000, 900]), 5_000, Some(2)).2;
    assert!((bottom - higher - 5.0).abs() < 0.01, "{bottom} {higher}");
}
