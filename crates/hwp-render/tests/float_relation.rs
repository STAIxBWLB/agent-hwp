//! Rule B20 (#633): a floating picture or chart resolves its offsets against the frame its
//! relation names (PAPER the sheet, PAGE the body box, COLUMN the column, PARA the anchor
//! paragraph) plus its alignment, as the Hancom probe in `corpus/hancom-repro/issue-633` measured.
//! A picture inside a table cell resolves against the top-level anchor paragraph, not the cell.
//! Every expected number is page geometry or a stored offset, so no assertion depends on a font.

use hwp_model::{
    BinRef, BinStream, BorderFillId, Caption, CaptionDirection, CaptionSide, Cell, Chart,
    ChartData, ChartKind, ChartLegend, ChartSeries, Control, Document, GenericControl,
    GsoPlacement, HwpUnit, PageDef, Paragraph, ParagraphList, Picture, ShapeGeom, ShapeKind, Table,
    TextWrap,
};
use hwp_render::display::Item;
use hwp_render::{FontStore, RenderIssueAccumulator};

/// 56.70 pt square, the probe's picture size.
const SIZE: i32 = 5670;

fn placement(vert_rel_to: u8, horz_rel_to: u8, vert_align: u8, horz_align: u8) -> GsoPlacement {
    GsoPlacement {
        vert_rel_to,
        horz_rel_to,
        vert_align,
        horz_align,
        vert_offset: 1000,
        horz_offset: 1000,
        // Every probe picture was IN_FRONT_OF_TEXT.
        text_wrap: TextWrap::InFrontOfText,
        ..Default::default()
    }
}

fn picture(p: GsoPlacement) -> Picture {
    Picture {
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

fn document() -> Document {
    let mut doc = hwp_convert::from_markdown("x\n");
    doc.bin_streams.push(BinStream {
        name: "float-image".to_string(),
        data: vec![0; 16],
    });
    doc.sections[0].paragraphs[0].line_segs.clear();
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

/// (paper w, paper h, body left, body top, body width, body bottom) in pt; the body box includes
/// the header and footer bands, as Hancom measured (B20).
fn frames(doc: &Document) -> [f32; 6] {
    let p = page_def(doc);
    let pt = |h: HwpUnit| h.0 as f32 / 100.0;
    [
        pt(p.width),
        pt(p.height),
        pt(p.margin_left),
        pt(p.margin_top) + pt(p.margin_header),
        pt(p.width) - pt(p.margin_left) - pt(p.margin_right),
        pt(p.height) - pt(p.margin_bottom) - pt(p.margin_footer),
    ]
}

fn image_origin(doc: &Document) -> (f32, f32) {
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
    list.pages
        .iter()
        .flat_map(|p| &p.items)
        .find_map(|item| match item {
            Item::Image { x, y, .. } => Some((*x, *y)),
            _ => None,
        })
        .expect("the picture must draw")
}

fn body_picture(p: GsoPlacement) -> (f32, f32, [f32; 6]) {
    let mut doc = document();
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(picture(p)));
    let (x, y) = image_origin(&doc);
    (x, y, frames(&doc))
}

fn close(got: (f32, f32), want: (f32, f32), what: &str) {
    assert!(
        (got.0 - want.0).abs() < 0.02 && (got.1 - want.1).abs() < 0.02,
        "{what}: picture at {got:?}, expected {want:?}"
    );
}

#[test]
fn para_relative_picture_offsets_from_the_anchor_paragraph() {
    // Probe page 4: PARA/PARA LEFT/TOP 10 pt lands 10 pt right of the paragraph's left edge and
    // 10 pt below its top. The first body paragraph has no left margin and starts at the body top.
    let (x, y, f) = body_picture(placement(2, 3, 0, 0));
    close((x, y), (f[2] + 10.0, f[3] + 10.0), "PARA/PARA");
}

#[test]
fn page_relative_picture_measures_right_and_bottom_from_the_body_box() {
    // Probe page 6: PAGE RIGHT/BOTTOM 10 pt at body right - 10 - width, body bottom - 10 - height.
    let (x, y, f) = body_picture(placement(1, 1, 2, 2));
    let s = SIZE as f32 / 100.0;
    close(
        (x, y),
        (f[2] + f[4] - 10.0 - s, f[5] - 10.0 - s),
        "PAGE RIGHT/BOTTOM",
    );
}

#[test]
fn page_relative_picture_centres_in_the_body_box() {
    // Probe page 5, offsets added after centring.
    let (x, y, f) = body_picture(placement(1, 1, 1, 1));
    let s = SIZE as f32 / 100.0;
    close(
        (x, y),
        (
            f[2] + (f[4] - s) / 2.0 + 10.0,
            f[3] + (f[5] - f[3] - s) / 2.0 + 10.0,
        ),
        "PAGE CENTER",
    );
}

#[test]
fn paper_relative_picture_measures_from_the_sheet() {
    // Probe pages 1 and 7: PAPER LEFT/TOP at the offsets, PAPER RIGHT/BOTTOM in from the edges.
    let (x, y, _) = body_picture(placement(0, 0, 0, 0));
    close((x, y), (10.0, 10.0), "PAPER LEFT/TOP");
    let (x, y, f) = body_picture(placement(0, 0, 2, 2));
    let s = SIZE as f32 / 100.0;
    close(
        (x, y),
        (f[0] - 10.0 - s, f[1] - 10.0 - s),
        "PAPER RIGHT/BOTTOM",
    );
}

#[test]
fn picture_in_a_table_cell_resolves_against_the_body_anchor_paragraph() {
    // Probe page 12: a PARA/PARA picture in a cell with 14.17 pt cell margins lands where it
    // would beside the table's own anchor paragraph, not offset by the cell.
    let mut doc = document();
    let mut cell_para = Paragraph::default();
    cell_para
        .controls
        .push(Control::Picture(picture(placement(2, 3, 0, 0))));
    let table = Table {
        common_data: Vec::new(),
        placement: None,
        attr: 1,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: vec![1],
        border_fill: BorderFillId(1),
        table_tail: Vec::new(),
        cells: vec![Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(20000),
            height: HwpUnit(10000),
            margins: [1417, 1417, 1417, 1417],
            border_fill: BorderFillId(1),
            header_tail: Vec::new(),
            paragraphs: vec![cell_para],
        }],
        caption: None,
        extras: Vec::new(),
    };
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table));
    let (x, y) = image_origin(&doc);
    let f = frames(&doc);
    close((x, y), (f[2] + 10.0, f[3] + 10.0), "cell PARA/PARA");
}

#[test]
fn page_relative_chart_offsets_from_the_body_box() {
    // Probe page 10: a PAGE/PAGE LEFT/TOP chart frame at body left/top plus the offsets. The
    // chart's first drawn item is its background frame.
    let mut doc = document();
    let mut p = placement(1, 1, 0, 0);
    p.width = 20000;
    p.height = 12000;
    let chart = GenericControl {
        ctrl_id: *b"chrt",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        chart: Some(Box::new(Chart {
            placement: p,
            part_id: None,
            data: Some(std::sync::Arc::new(ChartData {
                kind: ChartKind::Bar,
                title: String::new(),
                categories: Vec::new(),
                series: vec![ChartSeries {
                    name: String::new(),
                    values: vec![2.0, 6.0],
                    x_values: Vec::new(),
                    color: Some("#173F73".into()),
                }],
                legend: ChartLegend::None,
                x_label: String::new(),
                y_label: String::new(),
            })),
        })),
        hwpx_raw_xml: None,
        container_box: None,
    };
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(chart));
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let mut min = (f32::INFINITY, f32::INFINITY);
    for item in &list.pages[0].items {
        if let Item::Rect { x, y, .. } = item {
            min = (min.0.min(*x), min.1.min(*y));
        }
    }
    let f = frames(&doc);
    close(min, (f[2] + 10.0, f[3] + 10.0), "chart PAGE/PAGE");
}

fn chart_control(p: GsoPlacement) -> Control {
    Control::Generic(GenericControl {
        ctrl_id: *b"chrt",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        chart: Some(Box::new(Chart {
            placement: p,
            part_id: None,
            data: Some(std::sync::Arc::new(ChartData {
                kind: ChartKind::Bar,
                title: String::new(),
                categories: Vec::new(),
                series: vec![ChartSeries {
                    name: String::new(),
                    values: vec![2.0, 6.0],
                    x_values: Vec::new(),
                    color: Some("#173F73".into()),
                }],
                legend: ChartLegend::None,
                x_label: String::new(),
                y_label: String::new(),
            })),
        })),
        hwpx_raw_xml: None,
        container_box: None,
    })
}

#[test]
fn para_relative_chart_below_body_text_follows_its_paragraph() {
    // Probe page 10: a PARA/PARA LEFT/TOP chart (20, 30 pt) anchored below body text frames at
    // its paragraph's origin plus the offsets (104.5, 257.5 = 85.04 + 20, 229.2 + 30 within the
    // raster). The anchor paragraph sits several lines below the body top, so a PAGE or raw
    // reading lands elsewhere. A PARA picture (10, 10 pt) in the same paragraph marks its origin.
    let mut doc = hwp_convert::from_markdown("one\n\ntwo\n\nthree\n\nanchor\n");
    doc.bin_streams.push(BinStream {
        name: "float-image".to_string(),
        data: vec![0; 16],
    });
    for p in &mut doc.sections[0].paragraphs {
        p.line_segs.clear();
    }
    let mut cp = placement(2, 3, 0, 0);
    cp.horz_offset = 2000;
    cp.vert_offset = 3000;
    cp.width = 20000;
    cp.height = 12000;
    let last = doc.sections[0].paragraphs.last_mut().unwrap();
    last.controls
        .push(Control::Picture(picture(placement(2, 3, 0, 0))));
    last.controls.push(chart_control(cp));
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let items = &list.pages[0].items;
    let pic = items
        .iter()
        .find_map(|i| match i {
            Item::Image { x, y, .. } => Some((*x, *y)),
            _ => None,
        })
        .expect("picture");
    let mut chart = (f32::INFINITY, f32::INFINITY);
    for item in items {
        if let Item::Rect { x, y, .. } = item {
            chart = (chart.0.min(*x), chart.1.min(*y));
        }
    }
    let f = frames(&doc);
    assert!(
        pic.1 - 10.0 > f[3] + 1.0,
        "anchor paragraph {pic:?} must sit below the body top {}",
        f[3]
    );
    close(
        chart,
        (pic.0 - 10.0 + 20.0, pic.1 - 10.0 + 30.0),
        "chart PARA/PARA",
    );
}

#[test]
fn picture_in_a_text_box_resolves_against_the_body_anchor_paragraph() {
    // Probe page 13: a PARA/PARA picture in a text box with 14.17 pt text margins lands at the
    // body anchor paragraph's origin plus 10 pt, as in a table cell.
    let mut doc = document();
    let mut inner = Paragraph::default();
    inner
        .controls
        .push(Control::Picture(picture(placement(2, 3, 0, 0))));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists: vec![ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![inner],
            }],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![ShapeGeom {
                kind: ShapeKind::Rect,
                x: 0,
                y: 0,
                w: 30_000,
                h: 15_000,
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
                text_margins: Some([1417, 1417, 1417, 1417]),
            }],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
    let (x, y) = image_origin(&doc);
    let f = frames(&doc);
    close((x, y), (f[2] + 10.0, f[3] + 10.0), "text box PARA/PARA");
}

/// A floating PAGE picture with a BOTTOM caption (gap 8.5 pt, as round-2 probe pages 13-16)
/// holding a filled inline marker table, so the caption box is visible without a font.
/// Returns (picture origin, marker origin, marker bottom, body frames).
fn captioned(vert_align: u8) -> ((f32, f32), (f32, f32), f32, [f32; 6]) {
    let mut doc = document();
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00ff_0000),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    let mut cap_para = Paragraph::default();
    cap_para.controls.push(Control::Table(Table {
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: true,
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
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(2000),
            height: HwpUnit(1000),
            margins: [0; 4],
            border_fill: fill,
            header_tail: Vec::new(),
            paragraphs: vec![Paragraph::default()],
        }],
        caption: None,
        extras: Vec::new(),
    }));
    let mut pic = picture(placement(1, 1, vert_align, 0));
    pic.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 850,
        width: None,
        last_width: 0,
        paragraphs: vec![cap_para],
    });
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(pic));
    let pic_at = image_origin(&doc);
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let (mx, my, mb) = list.pages[0]
        .items
        .iter()
        .find_map(|i| match i {
            Item::Rect { x, y, h, fill, .. } if *fill == 0x00ff_0000 => Some((*x, *y, *y + *h)),
            _ => None,
        })
        .expect("caption marker");
    (pic_at, (mx, my), mb, frames(&doc))
}

#[test]
fn top_aligned_bottom_caption_sits_gap_below_the_resolved_picture() {
    // Round-2 probe pages 13, 15, 16 (TOP): the picture keeps its captionless position and the
    // caption starts at its left, 8.5 pt below it (page 16: picture 105.0/259.0-316.0,
    // CAP16 glyphs from 325.3).
    let (p, m, _, f) = captioned(0);
    let s = SIZE as f32 / 100.0;
    close(p, (f[2] + 10.0, f[3] + 10.0), "picture");
    assert!(
        (m.0 - p.0).abs() < 0.02 && m.1 >= p.1 + s + 8.5 - 0.02 && m.1 < p.1 + s + 25.0,
        "caption marker {m:?} must start at the picture left, 8.5 pt below {:?}",
        (p.0, p.1 + s)
    );
}

#[test]
fn bottom_aligned_picture_rises_by_its_bottom_caption() {
    // Round-2 probe page 14: PAGE BOTTOM 10 pt with a bottom caption puts the picture at 668.5,
    // not 690.0: the caption ends at the aligned edge (CAP14 glyph bottom 747.6, body bottom
    // 756.82 - 10 = 746.82 within the glyph descent). The caption box must end at the
    // aligned edge and the picture must sit at least gap + marker height above its bare spot.
    let (p, m, mb, f) = captioned(2);
    let s = SIZE as f32 / 100.0;
    let bare = f[5] - 10.0 - s;
    assert!(
        p.1 <= bare - 8.5 - 10.0 + 0.02,
        "picture top {} must rise above the captionless {bare} by gap and caption",
        p.1
    );
    assert!(
        mb <= f[5] - 10.0 + 0.02 && m.1 >= p.1 + s + 8.5 - 0.02,
        "caption marker {m:?}..{mb} must sit below the picture and end by {}",
        f[5] - 10.0
    );
}

#[test]
fn a_wrapping_picture_keeps_the_flow_reservation() {
    // Only IN_FRONT_OF_TEXT was measured. A TOP_AND_BOTTOM picture keeps the previous
    // behaviour: it flows at the anchor and pushes the following content down.
    let mut p = placement(1, 1, 2, 2);
    p.text_wrap = TextWrap::TopAndBottom;
    let (x, y, f) = body_picture(p);
    close(
        (x, y),
        (f[2], f[3]),
        "TOP_AND_BOTTOM keeps the flow position",
    );
}

#[test]
fn the_picture_offsets_are_the_only_offset_source() {
    // A placement offset that disagrees with the Picture's is ignored: the Picture's own
    // offsets (the ones an edit changes) decide the position.
    let mut doc = document();
    let mut pic = picture(placement(1, 1, 0, 0));
    pic.vert_offset = 2500;
    pic.horz_offset = 4000;
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(pic));
    let (x, y) = image_origin(&doc);
    let f = frames(&doc);
    close((x, y), (f[2] + 40.0, f[3] + 25.0), "Picture offsets");
}

/// An edited offset renders at the same place before and after a save and reload.
#[test]
fn an_edited_offset_survives_save_and_reload() {
    let dir = std::env::temp_dir().join(format!("float-rel-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = document();
    // A real 1x1 PNG so both writers keep the picture.
    doc.bin_streams[0].data = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0,
        0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 13, 0x49, 0x44, 0x41,
        0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x0B, 0x7C, 0x45,
        0x8F, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let para = &mut doc.sections[0].paragraphs[0];
    para.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"gso ",
        payload: Vec::new(),
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls
        .push(Control::Picture(picture(placement(1, 1, 0, 0))));
    let edit = |d: &mut Document| {
        for c in d.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|p| &mut p.controls)
        {
            if let Control::Picture(pic) = c {
                pic.vert_offset = 3456;
                pic.horz_offset = 2345;
            }
        }
    };
    // Through HWPX once, so the HWP5 leg starts from native common_data bytes too.
    let hwpx_path = dir.join("a.hwpx");
    hwpx::write_document(&doc, &hwpx_path).unwrap();
    let mut from_hwpx = hwpx::read_document(&hwpx_path).unwrap().document;
    let hwp_path = dir.join("a.hwp");
    hwp5::write_document(&from_hwpx, &hwp_path, &hwp5::WriteOptions::default()).unwrap();
    let mut from_hwp = hwp5::read_document(&hwp_path).unwrap().document;
    let f = frames(&doc);
    let want = (f[2] + 23.45, f[3] + 34.56);
    for (name, d) in [("HWPX", &mut from_hwpx), ("HWP5", &mut from_hwp)] {
        for p in &mut d.sections[0].paragraphs {
            p.line_segs.clear();
        }
        edit(d);
        close(image_origin(d), want, &format!("{name} edited"));
        let out = dir.join(format!("b.{}", if name == "HWPX" { "hwpx" } else { "hwp" }));
        let mut back = if name == "HWPX" {
            hwpx::write_document(d, &out).unwrap();
            hwpx::read_document(&out).unwrap().document
        } else {
            hwp5::write_document(d, &out, &hwp5::WriteOptions::default()).unwrap();
            hwp5::read_document(&out).unwrap().document
        };
        for p in &mut back.sections[0].paragraphs {
            p.line_segs.clear();
        }
        close(image_origin(&back), want, &format!("{name} reloaded"));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_wrapping_chart_keeps_its_raw_offsets() {
    // Probe charts were IN_FRONT_OF_TEXT. A TOP_AND_BOTTOM chart keeps the previous behaviour:
    // its offsets are read as page coordinates (10, 10 pt), not resolved against PAGE.
    let mut doc = document();
    let mut p = placement(1, 1, 0, 0);
    p.text_wrap = TextWrap::TopAndBottom;
    p.width = 20000;
    p.height = 12000;
    doc.sections[0].paragraphs[0]
        .controls
        .push(chart_control(p));
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let mut min = (f32::INFINITY, f32::INFINITY);
    for item in &list.pages[0].items {
        if let Item::Rect { x, y, .. } = item {
            min = (min.0.min(*x), min.1.min(*y));
        }
    }
    close(min, (10.0, 10.0), "TOP_AND_BOTTOM chart raw offsets");
}

/// A paragraph holding one inline 20 x 10 pt table filled with `color`, a font-free marker.
fn marker_paragraph(doc: &mut Document, color: u32) -> Paragraph {
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(color),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    let mut para = Paragraph::default();
    para.controls.push(Control::Table(Table {
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: true,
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
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(2000),
            height: HwpUnit(1000),
            margins: [0; 4],
            border_fill: fill,
            header_tail: Vec::new(),
            paragraphs: vec![Paragraph::default()],
        }],
        caption: None,
        extras: Vec::new(),
    }));
    para
}

/// A document whose first paragraph holds a captioned PAGE TOP picture with `wrap`, or no
/// picture, followed by a paragraph with a green marker table.
fn captioned_then_marker(wrap: Option<TextWrap>) -> Document {
    let mut doc = document();
    if let Some(wrap) = wrap {
        let cap_para = marker_paragraph(&mut doc, 0x00ff_0000);
        let mut p = placement(1, 1, 0, 0);
        p.text_wrap = wrap;
        let mut pic = picture(p);
        pic.caption = Some(Caption {
            side: CaptionSide::Bottom,
            direction: CaptionDirection::Horizontal,
            gap: 850,
            width: None,
            last_width: 0,
            paragraphs: vec![cap_para],
        });
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Picture(pic));
    }
    let following = marker_paragraph(&mut doc, 0x0000_ff00);
    doc.sections[0].paragraphs.push(following);
    doc
}

#[test]
fn a_floating_picture_and_its_caption_leave_the_following_content_in_place() {
    // IN_FRONT_OF_TEXT takes no flow room: neither the picture nor its bottom caption moves
    // the content after it. The following marker sits where it sits without the picture.
    let marker_y = |doc: &Document| {
        let mut store = FontStore::new_isolated();
        let mut warns = RenderIssueAccumulator::new();
        let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
        list.pages
            .iter()
            .flat_map(|p| &p.items)
            .find_map(|i| match i {
                Item::Rect { y, fill, .. } if *fill == 0x0000_ff00 => Some(*y),
                _ => None,
            })
            .expect("following marker")
    };
    let without = marker_y(&captioned_then_marker(None));
    let with = marker_y(&captioned_then_marker(Some(TextWrap::InFrontOfText)));
    assert!(
        (with - without).abs() < 0.02,
        "the following marker moved from {without} to {with}"
    );
}

#[test]
fn a_floating_bottom_caption_is_laid_out_once() {
    // The caption height sets a floating picture's extent; laying the caption out a second
    // time to place it would charge its display items twice. The smallest display-item budget
    // the wrapping (flow) picture fits in must also fit the floating one, which draws the same
    // items.
    let fits = |wrap: TextWrap, limit: usize| {
        let mut store = FontStore::new_isolated();
        let mut warns = RenderIssueAccumulator::new();
        warns.set_display_item_limit(limit);
        let _ = hwp_render::layout::layout_document(
            &captioned_then_marker(Some(wrap)),
            &mut store,
            &mut warns,
        );
        !warns.display_item_budget_exceeded()
    };
    let need = (1..10_000)
        .find(|&limit| fits(TextWrap::TopAndBottom, limit))
        .expect("the flow picture fits some budget");
    assert!(
        fits(TextWrap::InFrontOfText, need),
        "the floating picture exceeds the {need}-item budget the flow picture fits"
    );
}

/// A picture read from HWP5 with Hancom's IN_FRONT_OF_TEXT code (3) is placed by rule B20;
/// our placement-less default word (code 5, no measured meaning) keeps main's flow position.
#[test]
fn an_hwp5_front_of_text_picture_is_placed_by_its_frame() {
    let dir = std::env::temp_dir().join(format!("float-rel-hwp5-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0,
        0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 13, 0x49, 0x44, 0x41,
        0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x0B, 0x7C, 0x45,
        0x8F, 0, 0, 0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let written = |pl: Option<GsoPlacement>, name: &str| {
        let mut doc = document();
        doc.bin_streams[0].data = png.clone();
        let para = &mut doc.sections[0].paragraphs[0];
        para.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"gso ",
            payload: Vec::new(),
            ctrl_index: Some(para.controls.len() as u32),
        });
        let mut pic = picture(placement(1, 1, 0, 0));
        pic.placement = pl;
        para.controls.push(Control::Picture(pic));
        let out = dir.join(name);
        hwp5::write_document(&doc, &out, &hwp5::WriteOptions::default()).unwrap();
        let mut back = hwp5::read_document(&out).unwrap().document;
        for p in &mut back.sections[0].paragraphs {
            p.line_segs.clear();
        }
        let attr = back.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|c| match c {
                Control::Picture(p) => Some(u32::from_le_bytes([
                    p.common_data[0],
                    p.common_data[1],
                    p.common_data[2],
                    p.common_data[3],
                ])),
                _ => None,
            })
            .expect("picture");
        (back, attr)
    };
    // PAGE/PAGE LEFT/TOP IN_FRONT_OF_TEXT: written with Hancom's code 3.
    let (front, attr) = written(Some(placement(1, 1, 0, 0)), "front.hwp");
    assert_eq!(
        attr >> 21 & 0x7,
        3,
        "Hancom's IN_FRONT_OF_TEXT code ({attr:#010x})"
    );
    let f = frames(&front);
    close(
        image_origin(&front),
        (f[2] + 10.0, f[3] + 10.0),
        "HWP5 code 3",
    );
    // No placement: the writer's default word 0x04aa4310 (code 5) keeps main's flow position,
    // the same place a placement-less picture takes.
    let (default, attr) = written(None, "default.hwp");
    assert_eq!(attr, hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR);
    let mut flow_doc = document();
    let mut bare = picture(placement(1, 1, 0, 0));
    bare.placement = None;
    flow_doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Picture(bare));
    close(
        image_origin(&default),
        image_origin(&flow_doc),
        "code 5 keeps the flow position",
    );
    let _ = std::fs::remove_dir_all(dir);
}
