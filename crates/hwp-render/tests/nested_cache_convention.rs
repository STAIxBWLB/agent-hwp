//! Pin the prior nested-cache convention without claiming new Hangul geometry evidence.

use hwp_model::{
    BinRef, BorderFillId, Caption, CaptionDirection, CaptionSide, Cell, Control, Document,
    GenericControl, GsoPlacement, HwpUnit, Paragraph, ParagraphList, Picture, ShapeGeom, ShapeKind,
    Table,
};
use hwp_render::{FontStore, RenderIssueAccumulator};

const CAPTION_WIDTH: i32 = 15000;
const CELL_WIDTH: i32 = 20000;
const TEXT_BOX_WIDTH: i32 = 12000;
const ADVANCE: i32 = 1200;

fn document() -> Document {
    let mut doc = hwp_convert::from_markdown("Nested cache host\n");
    for shape in &mut doc.header.char_shapes {
        shape.base_size = 1000;
    }
    for shape in &mut doc.header.para_shapes {
        shape.margin_left = 2000;
        shape.margin_right = 4000;
        shape.spacing_top = 1000;
        shape.spacing_bottom = 1400;
        shape.line_spacing_type = 0;
        shape.line_spacing = 120;
        shape.line_spacing_old = 120;
    }
    doc
}

fn paragraphs(doc: &Document) -> Vec<Paragraph> {
    let mut first = doc.sections[0].paragraphs[0].clone();
    first.controls.clear();
    first.line_segs.clear();
    vec![first.clone(), first]
}

fn caption(paragraphs: Vec<Paragraph>) -> Caption {
    Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 200,
        width: Some(CAPTION_WIDTH as u32),
        last_width: CAPTION_WIDTH as u32,
        paragraphs,
    }
}

fn table(paragraphs: Vec<Paragraph>) -> Table {
    Table {
        instance_id: None,
        common_data: Vec::new(),
        // Keep the test on nested synthesis, without the floating-body measurement pass.
        placement: Some(GsoPlacement {
            treat_as_char: true,
            ..Default::default()
        }),
        attr: 0,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [100; 4],
        row_cell_counts: vec![1],
        border_fill: BorderFillId(0),
        table_tail: Vec::new(),
        cells: vec![Cell {
            origin: Default::default(),
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(CELL_WIDTH),
            height: HwpUnit(1000),
            margins: [100; 4],
            border_fill: BorderFillId(0),
            header_tail: Vec::new(),
            paragraphs,
        }],
        caption: None,
        extras: Vec::new(),
    }
}

fn picture(paragraphs: Vec<Paragraph>) -> Picture {
    Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: HwpUnit(5000),
        height: HwpUnit(2000),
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
        caption: Some(caption(paragraphs)),
        // No picture is rendered or written; only its caption cache is synthesized.
        bin_ref: BinRef::ItemRef("synthetic-unrendered-picture".to_string()),
        extras: Vec::new(),
    }
}

fn text_box(paragraphs: Vec<Paragraph>) -> GenericControl {
    GenericControl {
        ctrl_id: *b"gso ",
        data: Vec::new(),
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs,
        }],
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: vec![ShapeGeom {
            placement: None,
            kind: ShapeKind::Rect,
            x: 0,
            y: 0,
            w: TEXT_BOX_WIDTH,
            h: 5000,
            points: Vec::new(),
            fill: 0xFFFF_FFFF,
            fill_gradient: None,
            border_color: 0,
            border_width: 10,
            round_ratio: 0,
            border_style: 0,
            arrow_start: 0,
            arrow_end: 0,
            anchored: true,
            description: None,
            image_fill_dropped: false,
            text_margins: None,
            text_vert_align: None,
        }],
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

fn synthesize(doc: &mut Document) {
    let mut store = FontStore::new_isolated();
    let mut warnings = RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(doc, &mut store, &mut warnings);
}

fn assert_prior_convention(paras: &[Paragraph], width: i32, context: &str) {
    assert_eq!(paras.len(), 2, "{context}: visit both authored paragraphs");
    for (index, para) in paras.iter().enumerate() {
        assert_eq!(
            para.line_segs.len(),
            1,
            "{context}: isolated one-line cache"
        );
        let seg = &para.line_segs[0];
        assert_eq!(
            seg.v_pos,
            index as i32 * ADVANCE,
            "{context}: prior convention starts at zero and advances only by line metrics"
        );
        assert_eq!(
            seg.seg_width, width,
            "{context}: retain the full supplied width rather than subtracting paragraph margins"
        );
        assert_eq!(
            seg.col_start, 1000,
            "{context}: preserve legacy margin_left/2"
        );
        assert_eq!(seg.line_height, 1000, "{context}: preserve base height");
        assert_eq!(
            seg.line_spacing, 200,
            "{context}: preserve declared 120% advance"
        );
    }
}

fn last_control(doc: &Document) -> &Control {
    doc.sections[0].paragraphs[0].controls.last().unwrap()
}

#[test]
fn table_cells_follow_the_measured_margin_and_spacing_rule() {
    let mut doc = document();
    let control = Control::Table(table(paragraphs(&doc)));
    doc.sections[0].paragraphs[0].controls.push(control);
    synthesize(&mut doc);
    let Control::Table(table) = last_control(&doc) else {
        panic!("table")
    };
    // #912: the paragraph margins (1000 and 2000) come off the width, and each paragraph,
    // the first one included, starts after its space-before (500). The first
    // paragraph also contributes its space-after (1400 / 2) to the next start (#933).
    let lines: Vec<_> = table.cells[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.line_segs)
        .map(|seg| (seg.v_pos, seg.col_start, seg.seg_width))
        .collect();
    let width = CELL_WIDTH - 200 - 3000;
    assert_eq!(
        lines,
        [(500, 1000, width), (500 + ADVANCE + 700 + 500, 1000, width)]
    );
}

#[test]
fn table_captions_keep_prior_nested_cache_geometry() {
    let mut doc = document();
    let mut control = table(paragraphs(&doc));
    control.caption = Some(caption(paragraphs(&doc)));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(control));
    synthesize(&mut doc);
    let Control::Table(table) = last_control(&doc) else {
        panic!("table")
    };
    assert_prior_convention(
        &table.caption.as_ref().unwrap().paragraphs,
        CAPTION_WIDTH,
        "table caption",
    );
}

#[test]
fn picture_captions_keep_prior_nested_cache_geometry() {
    let mut doc = document();
    let control = Control::Picture(picture(paragraphs(&doc)));
    doc.sections[0].paragraphs[0].controls.push(control);
    synthesize(&mut doc);
    let Control::Picture(picture) = last_control(&doc) else {
        panic!("picture")
    };
    assert_prior_convention(
        &picture.caption.as_ref().unwrap().paragraphs,
        CAPTION_WIDTH,
        "picture caption",
    );
}

#[test]
fn text_box_lists_keep_prior_nested_cache_geometry() {
    let mut doc = document();
    let control = Control::Generic(text_box(paragraphs(&doc)));
    doc.sections[0].paragraphs[0].controls.push(control);
    synthesize(&mut doc);
    let Control::Generic(generic) = last_control(&doc) else {
        panic!("text box")
    };
    assert_prior_convention(
        &generic.paragraph_lists[0].paragraphs,
        TEXT_BOX_WIDTH - 566,
        "text-box list",
    );
}

#[test]
fn generic_captions_keep_prior_nested_cache_geometry() {
    let mut doc = document();
    let mut control = text_box(paragraphs(&doc));
    control.caption = Some(caption(paragraphs(&doc)));
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(control));
    synthesize(&mut doc);
    let Control::Generic(generic) = last_control(&doc) else {
        panic!("generic")
    };
    assert_prior_convention(
        &generic.caption.as_ref().unwrap().paragraphs,
        CAPTION_WIDTH,
        "generic caption",
    );
}

#[test]
fn picture_caption_nested_in_table_caption_keeps_its_own_cursor() {
    let mut doc = document();
    let mut outer_caption = caption(paragraphs(&doc));
    outer_caption.paragraphs[0]
        .controls
        .push(Control::Picture(picture(paragraphs(&doc))));
    let mut control = table(paragraphs(&doc));
    control.caption = Some(outer_caption);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(control));
    synthesize(&mut doc);
    let Control::Table(table) = last_control(&doc) else {
        panic!("table")
    };
    let outer = table.caption.as_ref().unwrap();
    assert_prior_convention(&outer.paragraphs, CAPTION_WIDTH, "outer caption");
    let Control::Picture(picture) = &outer.paragraphs[0].controls[0] else {
        panic!("nested picture")
    };
    assert_prior_convention(
        &picture.caption.as_ref().unwrap().paragraphs,
        CAPTION_WIDTH,
        "nested picture caption",
    );
}

/// The cell states its own margins. `container` is the cell width minus those that apply. The sample's paragraph margins
/// take 3000 from it, and a line narrower than 1440 falls back to 1440 (#912).
fn assert_native_cell_width(cell_margins: [u16; 4], table_margins: [u16; 4], container: i32) {
    let width = container / 4 * 4 - 3000;
    let expected = if width < 1440 { 1440 } else { width };
    let mut doc = document();
    let mut object = table(paragraphs(&doc));
    object.inner_margins = table_margins;
    object.cells[0].margins = cell_margins;
    object.cells[0].list_attr = Cell::OWN_MARGIN;
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(object));
    synthesize(&mut doc);
    let Control::Table(object) = last_control(&doc) else {
        panic!("table")
    };
    assert_eq!(
        object.cells[0].margins, cell_margins,
        "preserve raw cell margin bytes"
    );
    assert_eq!(
        object.inner_margins, table_margins,
        "preserve raw table margin bytes"
    );
    assert_eq!(
        object.cells[0].paragraphs[0].line_segs[0].seg_width, expected,
        "native width uses per-side table inheritance only for cell sentinels"
    );
}

#[test]
fn native_all_zero_cell_margins_keep_full_width() {
    assert_native_cell_width([0; 4], [100; 4], CELL_WIDTH);
}

#[test]
fn native_cell_margin_sentinel_inherits_nonzero_table_margins() {
    assert_native_cell_width(
        [u16::MAX, u16::MAX, 100, 100],
        [100, 200, 100, 100],
        CELL_WIDTH - 300,
    );
}

#[test]
fn native_cell_margin_sentinel_inherits_explicit_zero_table_margins() {
    assert_native_cell_width([u16::MAX, u16::MAX, 100, 100], [0; 4], CELL_WIDTH);
}

/// A `0xffff` side of the table itself has the default margin, 510 on the right (#893).
#[test]
fn native_cell_and_table_margin_sentinels_take_the_default_margin() {
    assert_native_cell_width([0, u16::MAX, 100, 100], [u16::MAX; 4], CELL_WIDTH - 510);
}

fn header(paragraphs: Vec<Paragraph>) -> GenericControl {
    GenericControl {
        ctrl_id: *b"head",
        gso_shapes: Vec::new(),
        ..text_box(paragraphs)
    }
}

/// #912 was measured on a portrait single-column section without a gutter. Other page geometries
/// keep the prior header line boxes, in the body width of that page (#881): Hangul stores the
/// rotated body width as the header's `textWidth`, and the header is drawn after the gutter.
#[test]
fn headers_of_unmeasured_page_geometries_keep_prior_nested_cache_geometry() {
    for case in ["portrait", "landscape", "gutter", "columns"] {
        let mut doc = document();
        let mut control = header(paragraphs(&doc));
        let page = doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|p| &mut p.controls)
            .find_map(|c| match c {
                Control::SectionDef(def) => def.page.as_mut(),
                _ => None,
            })
            .expect("page");
        let margins = page.margin_left.0 + page.margin_right.0;
        let mut width = page.width.0 - margins;
        match case {
            "landscape" => {
                page.attr |= 1;
                width = page.height.0 - margins;
            }
            "gutter" => {
                page.gutter = HwpUnit(1000);
                width -= 1000;
            }
            _ => {}
        }
        if case == "columns" {
            let columns = doc.sections[0]
                .paragraphs
                .iter_mut()
                .flat_map(|p| &mut p.controls)
                .find_map(|c| match c {
                    Control::Generic(g) => g.column_def.as_mut(),
                    _ => None,
                });
            match columns {
                Some(columns) => columns.count = 2,
                None => {
                    let mut columns = header(Vec::new());
                    columns.ctrl_id = *b"cold";
                    columns.paragraph_lists.clear();
                    columns.column_def = Some(hwp_model::ColumnDef {
                        count: 2,
                        kind: 0,
                        direction: 0,
                        same_width: true,
                        gap: 0,
                        widths: Vec::new(),
                        gaps: Vec::new(),
                        divider: None,
                    });
                    doc.sections[0].paragraphs[0]
                        .controls
                        .push(Control::Generic(columns));
                }
            }
        }
        control.ctrl_id = *b"head";
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Generic(control));
        synthesize(&mut doc);
        let Control::Generic(generic) = last_control(&doc) else {
            panic!("header")
        };
        let paras = &generic.paragraph_lists[0].paragraphs;
        if case == "portrait" {
            let seg = &paras[0].line_segs[0];
            assert_eq!(
                (seg.v_pos, seg.col_start, seg.seg_width),
                (500, 1000, width / 4 * 4 - 3000)
            );
        } else {
            assert_prior_convention(paras, width, case);
        }
    }
}
