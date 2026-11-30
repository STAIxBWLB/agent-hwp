//! Rule B20 (#633): a floating picture or chart resolves its offsets against the frame its
//! relation names (PAPER the sheet, PAGE the body box, COLUMN the column, PARA the anchor
//! paragraph) plus its alignment, as the Hancom probe in `corpus/hancom-repro/issue-633` measured.
//! A picture inside a table cell resolves against the top-level anchor paragraph, not the cell.
//! Every expected number is page geometry or a stored offset, so no assertion depends on a font.

use hwp_model::{
    BinRef, BinStream, BorderFillId, Cell, Chart, ChartData, ChartKind, ChartLegend, ChartSeries,
    Control, Document, GenericControl, GsoPlacement, HwpUnit, PageDef, Paragraph, Picture, Table,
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
