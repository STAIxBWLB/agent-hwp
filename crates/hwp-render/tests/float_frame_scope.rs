//! Rule B20 (#633), scope of the anchor frames: only a top-level body paragraph's objects (and
//! the cells and text boxes inside them) resolve against the body anchor frames. Header and
//! footer furniture, notes and caption content keep main's placement, even when they are laid
//! out from inside a body paragraph's object layout (a table that splits across pages draws
//! the page's notes, header and footer there; a caption is laid out at the origin and moved).
//! Every comparison is between two layouts of the same content, so nothing depends on a font.

use hwp_model::{
    BinRef, BinStream, BorderFillId, Caption, CaptionDirection, CaptionSide, Cell, Chart,
    ChartData, ChartKind, ChartLegend, ChartSeries, Control, Document, GenericControl,
    GsoPlacement, HwpChar, HwpUnit, Paragraph, ParagraphList, Picture, Table, TextWrap,
};
use hwp_render::display::{DisplayList, Item};
use hwp_render::{FontStore, RenderIssueAccumulator};

const SIZE: i32 = 2000;

fn front(vert_rel_to: u8, horz_rel_to: u8) -> GsoPlacement {
    GsoPlacement {
        vert_rel_to,
        horz_rel_to,
        vert_offset: 700,
        horz_offset: 900,
        text_wrap: TextWrap::InFrontOfText,
        ..Default::default()
    }
}

/// A floating IN_FRONT_OF_TEXT picture whose image stream is `name`, so each site's picture is
/// found by its bytes.
fn picture(name: &str, p: GsoPlacement) -> Picture {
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
        bin_ref: BinRef::ItemRef(name.to_string()),
        extras: Vec::new(),
    }
}

/// A floating 60 x 40 pt chart, found by its background frame.
fn chart(p: GsoPlacement) -> Control {
    let mut p = p;
    p.width = 6000;
    p.height = 4000;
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

fn objects_para(site: &str) -> Paragraph {
    let mut p = Paragraph::default();
    p.controls
        .push(Control::Picture(picture(site, front(1, 1))));
    p.controls.push(chart(front(1, 1)));
    p
}

fn list_control(ctrl_id: [u8; 4], data: Vec<u8>, paragraphs: Vec<Paragraph>) -> GenericControl {
    GenericControl {
        ctrl_id,
        data,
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

fn table(rows: u16, row_h: i32, caption: Option<Caption>) -> Table {
    Table {
        common_data: Vec::new(),
        placement: None,
        attr: 1,
        rows,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: vec![1; rows as usize],
        border_fill: BorderFillId(1),
        table_tail: Vec::new(),
        cells: (0..rows)
            .map(|row| Cell {
                list_attr: 0,
                col: 0,
                row,
                col_span: 1,
                row_span: 1,
                width: HwpUnit(20000),
                height: HwpUnit(row_h),
                margins: [0; 4],
                border_fill: BorderFillId(1),
                header_tail: Vec::new(),
                paragraphs: Vec::new(),
            })
            .collect(),
        caption,
        extras: Vec::new(),
    }
}

fn base() -> Document {
    let mut doc = hwp_convert::from_markdown("x\n");
    for name in ["head", "foot", "note", "body", "cap", "later"] {
        doc.bin_streams.push(BinStream {
            name: name.to_string(),
            data: name.as_bytes().to_vec(),
        });
    }
    for p in &mut doc.sections[0].paragraphs {
        p.line_segs.clear();
    }
    doc
}

/// Header, footer and footnote each holding a floating picture and chart, in the first
/// paragraph. `split`: the same paragraph also holds a table tall enough to split across pages,
/// so the first page's furniture and notes are drawn from inside its object layout.
fn furniture_document(split: bool) -> Document {
    let mut doc = base();
    let page_h = {
        let p = doc.sections[0].section_def().unwrap().page.unwrap();
        p.height.0
    };
    let para = &mut doc.sections[0].paragraphs[0];
    push_ctrl(
        para,
        16,
        *b"head",
        Control::Generic(list_control(
            *b"head",
            vec![0; 8],
            vec![objects_para("head")],
        )),
    );
    push_ctrl(
        para,
        16,
        *b"foot",
        Control::Generic(list_control(
            *b"foot",
            vec![0; 8],
            vec![objects_para("foot")],
        )),
    );
    push_ctrl(
        para,
        hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        *b"fn  ",
        Control::Generic(list_control(
            *b"fn  ",
            Vec::new(),
            vec![objects_para("note")],
        )),
    );
    if split {
        let rows = 3;
        para.controls
            .push(Control::Table(table(rows, page_h / 2, None)));
    }
    doc
}

fn layout(doc: &Document) -> DisplayList {
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    hwp_render::layout::layout_document(doc, &mut store, &mut warns)
}

/// Origin of the picture whose bytes are `name` on `page`.
fn image(list: &DisplayList, page: usize, name: &str) -> Option<(f32, f32)> {
    list.pages[page].items.iter().find_map(|item| match item {
        Item::Image { x, y, data, .. } if data.as_slice() == name.as_bytes() => Some((*x, *y)),
        _ => None,
    })
}

/// Origins of every chart background frame (the chart's first, 60 x 40 pt rect) on `page`, in
/// drawing order.
fn charts(list: &DisplayList, page: usize) -> Vec<(f32, f32)> {
    list.pages[page]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { x, y, w, h, .. }
                if (*w - 60.0).abs() < 0.01 && (*h - 40.0).abs() < 0.01 =>
            {
                Some((*x, *y))
            }
            _ => None,
        })
        .collect()
}

fn close(got: Option<(f32, f32)>, want: Option<(f32, f32)>, what: &str) {
    let (g, w) = (
        got.unwrap_or_else(|| panic!("{what}: not drawn")),
        want.unwrap_or_else(|| panic!("{what}: reference not drawn")),
    );
    assert!(
        (g.0 - w.0).abs() < 0.05 && (g.1 - w.1).abs() < 0.05,
        "{what}: at {g:?}, expected {w:?}"
    );
}

#[test]
fn furniture_and_notes_on_a_split_table_page_keep_their_placement() {
    let plain = layout(&furniture_document(false));
    let split = layout(&furniture_document(true));
    assert!(split.pages.len() >= 2, "the table must split");
    for name in ["head", "foot", "note"] {
        close(
            image(&split, 0, name),
            image(&plain, 0, name),
            &format!("{name} picture"),
        );
    }
    let (p, s) = (charts(&plain, 0), charts(&split, 0));
    assert_eq!(p.len(), 3, "header, footer and note charts: {p:?}");
    assert_eq!(s.len(), p.len(), "{s:?}");
    for (i, (got, want)) in s.iter().zip(&p).enumerate() {
        close(
            Some(*got),
            Some(*want),
            &format!("chart {i} (head, note, foot order)"),
        );
    }
}

/// A document whose first paragraph holds a footnote with one tall IN_FRONT_OF_TEXT picture
/// (`note_h` HU, or no picture) and a table of `rows` rows of `row_h` HU that splits across
/// pages. Returns the document and the body bottom in pt.
fn note_reservation_document(note_h: Option<i32>, rows: u16, row_h: i32) -> (Document, f32) {
    let mut doc = base();
    let p = doc.sections[0].section_def().unwrap().page.unwrap();
    let body_bottom = (p.height.0 - p.margin_bottom.0 - p.margin_footer.0) as f32 / 100.0;
    let mut note_para = Paragraph::default();
    if let Some(h) = note_h {
        let mut pic = picture("note", front(1, 1));
        pic.height = HwpUnit(h);
        note_para.controls.push(Control::Picture(pic));
    }
    let para = &mut doc.sections[0].paragraphs[0];
    push_ctrl(
        para,
        hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        *b"fn  ",
        Control::Generic(list_control(*b"fn  ", Vec::new(), vec![note_para])),
    );
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00C8_C8C8),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    let mut t = table(rows, row_h, None);
    for c in &mut t.cells {
        c.border_fill = fill;
    }
    let para = &mut doc.sections[0].paragraphs[0];
    para.controls.push(Control::Table(t));
    (doc, body_bottom)
}

/// Bottoms of the table rows drawn on page 0 (each row is one filled cell rect, 200 pt wide).
fn row_bottoms(list: &DisplayList) -> Vec<f32> {
    list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { y, w, h, fill, .. }
                if (*w - 200.0).abs() < 0.01 && *fill == 0x00C8_C8C8 =>
            {
                Some(y + h)
            }
            _ => None,
        })
        .collect()
}

/// A footnote's floating picture keeps main's flow placement inside the note, so the note area
/// reserves its height and fewer table rows fit on the page. With body frames leaking into the
/// note (the split table lays the page's notes out from inside its object layout), the picture
/// would resolve against the body frames and take no room, and one more row would fit above a
/// smaller note area. Row heights are fixed so the row count changes exactly by that reservation.
#[test]
fn a_footnote_picture_still_reserves_its_height_under_a_split_table() {
    let note_pic: i32 = 20_000; // 200 pt
    let row_h: i32 = 10_000; // 100 pt
    let (empty_doc, body_bottom) = note_reservation_document(None, 12, row_h);
    let (doc, _) = note_reservation_document(Some(note_pic), 12, row_h);
    let empty = row_bottoms(&layout(&empty_doc));
    let with_pic = layout(&doc);
    let rows = row_bottoms(&with_pic);
    assert!(with_pic.pages.len() >= 2, "the table must split");
    let note_top = image(&with_pic, 0, "note")
        .expect("the note picture is drawn on page 0")
        .1;
    assert!(
        empty.len() >= rows.len() + 2,
        "a 200 pt note picture reserves room for two 100 pt rows: {} rows with it, {} without",
        rows.len(),
        empty.len()
    );
    let last = *rows.last().expect("rows on page 0");
    assert!(
        last <= note_top + 0.05 && note_top + 200.0 <= body_bottom + 0.05,
        "the last row on page 0 ends at {last}, above the note picture at {note_top}, which fits \
         above the body bottom {body_bottom}"
    );
}

/// A top caption holding a floating picture and a floating chart.
fn caption_with_objects() -> Caption {
    Caption {
        side: CaptionSide::Top,
        direction: CaptionDirection::Horizontal,
        gap: 300,
        width: None,
        last_width: 0,
        paragraphs: vec![objects_para("cap")],
    }
}

/// Fill of the captioned tables' cells, so the host's first row is found without a font.
const HOST: u32 = 0x00C8_C8C8;

/// How the captioned host is laid out.
#[derive(Clone, Copy)]
enum Host {
    /// A floating picture with the caption.
    Picture,
    /// A table of `rows` empty rows of `row_h` HU (row-based split path when it does not fit).
    Rows(u16, i32),
    /// A CELL-policy table whose one cell holds `lines` cached 10 pt lines, so it splits inside
    /// the cell (`layout_table_cell_fragments`).
    CellLines(u32),
}

fn cached_lines_para(lines: u32) -> Paragraph {
    Paragraph {
        chars: (0..lines)
            .map(|i| HwpChar::Text(char::from(b'a' + (i % 26) as u8)))
            .collect(),
        line_segs: (0..lines)
            .map(|index| hwp_model::LineSeg {
                text_start: index,
                v_pos: index as i32 * 1000,
                line_height: 1000,
                text_height: 900,
                baseline_gap: 800,
                line_spacing: 0,
                col_start: 0,
                seg_width: 20000,
                flags: 0x0006_0000,
            })
            .collect(),
        ..Default::default()
    }
}

fn caption_doc(host: Host) -> Document {
    let mut doc = base();
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(HOST),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    // Move the anchor paragraph down so the body frames differ from the page origin.
    let mut lead = Paragraph::default();
    lead.controls.push(Control::Table(table(1, 6000, None)));
    doc.sections[0].paragraphs.insert(1, lead);
    let mut anchor = Paragraph::default();
    match host {
        Host::Picture => {
            let mut pic = picture("body", front(1, 1));
            pic.caption = Some(caption_with_objects());
            anchor.controls.push(Control::Picture(pic));
        }
        Host::Rows(rows, row_h) => {
            let mut t = table(rows, row_h, Some(caption_with_objects()));
            for c in &mut t.cells {
                c.border_fill = fill;
            }
            anchor.controls.push(Control::Table(t));
        }
        Host::CellLines(lines) => {
            let mut t = table(1, 1000, Some(caption_with_objects()));
            t.attr = 2; // CELL page-break policy
            t.cells[0].border_fill = fill;
            t.cells[0].paragraphs.push(cached_lines_para(lines));
            anchor.controls.push(Control::Table(t));
        }
    }
    doc.sections[0].paragraphs.push(anchor);
    doc
}

/// Top of the first host-filled rect on `page`: the captioned table's first row or fragment.
fn host_top(list: &DisplayList, page: usize) -> Option<f32> {
    list.pages[page]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { y, fill, .. } if *fill == HOST => Some(*y),
            _ => None,
        })
        .reduce(f32::min)
}

/// (page, picture origin, chart frame origin) of a caption's objects. The caption chart is the
/// only chart in these documents.
type CaptionObjects = (usize, (f32, f32), (f32, f32));

fn caption_objects(list: &DisplayList) -> Vec<CaptionObjects> {
    (0..list.pages.len())
        .filter_map(|page| {
            let pic = image(list, page, "cap")?;
            let chart = *charts(list, page).first()?;
            Some((page, pic, chart))
        })
        .collect()
}

/// In a caption the picture and the chart are laid out at the caption's origin and moved with
/// it once, as in main. The picture keeps its flow position inside the caption and the chart
/// its own 9/7 pt offsets, so both keep the distance they have in the unsplit picture caption,
/// the caption picture starts at its host's left edge, and the top caption ends above its
/// host. With body frames active inside the caption, both would resolve against the body box
/// first and then be moved by the caption origin again: a full host offset to the right and
/// down, below the host's top.
///
/// Cases: a picture caption and an unsplit table caption (`place_caption_items`); a table whose
/// rows split (the row path's top caption); a CELL-policy table that splits inside its cell
/// (`layout_table_cell_fragments`' top caption).
#[test]
fn objects_in_a_caption_are_moved_once() {
    let page_h = base().sections[0]
        .section_def()
        .unwrap()
        .page
        .unwrap()
        .height
        .0;
    let reference = {
        let list = layout(&caption_doc(Host::Picture));
        let (_, pic, chart) = caption_objects(&list)[0];
        (pic.0 - chart.0, pic.1 - chart.1)
    };
    for (what, host) in [
        ("picture caption", Host::Picture),
        ("unsplit table caption", Host::Rows(2, 2000)),
        ("row-split table caption", Host::Rows(3, page_h / 2)),
        ("cell-split table caption", Host::CellLines(120)),
    ] {
        let doc = caption_doc(host);
        let list = layout(&doc);
        let found = caption_objects(&list);
        assert_eq!(
            found.len(),
            1,
            "{what}: the caption's objects are drawn once: {found:?}"
        );
        let (page, pic, chart) = found[0];
        let (host_left, top) = match host {
            Host::Picture => {
                let at = image(&list, page, "body").expect("the captioned picture");
                (at.0, at.1)
            }
            _ => (
                doc.sections[0]
                    .section_def()
                    .unwrap()
                    .page
                    .unwrap()
                    .margin_left
                    .0 as f32
                    / 100.0,
                host_top(&list, page).expect("the captioned table's first row"),
            ),
        };
        assert!(
            (pic.0 - host_left).abs() < 0.05,
            "{what}: caption picture at x {}, expected its host's left {host_left} (moved once)",
            pic.0
        );
        assert!(
            (chart.0 - (host_left + 9.0)).abs() < 0.05,
            "{what}: caption chart at x {}, expected host left + its 9 pt offset",
            chart.0
        );
        assert!(
            ((pic.1 - chart.1) - reference.1).abs() < 0.05,
            "{what}: caption picture y - chart y = {}, expected {} as in the picture caption",
            pic.1 - chart.1,
            reference.1
        );
        // The caption's in-flow picture sits in the caption box, which ends a gap above its
        // host. Moved twice it would land a full host offset lower, below the host's top.
        assert!(
            pic.1 + SIZE as f32 / 100.0 <= top + 0.05,
            "{what}: the top caption's picture (y {}..{}) must end above its host's top {top}",
            pic.1,
            pic.1 + SIZE as f32 / 100.0
        );
    }
}

/// Within one body paragraph, after a captioned picture and after a table that splits across
/// pages (whose caption, notes, header and footer clear the frames for their own layout), a
/// later picture and a later cell picture in the same paragraph still resolve against the body
/// frames, so each clearing guard must restore them.
#[test]
fn later_body_and_cell_pictures_keep_the_body_frames() {
    let page_h = base().sections[0]
        .section_def()
        .unwrap()
        .page
        .unwrap()
        .height
        .0;
    for (what, mut doc) in [
        ("after a captioned picture", caption_doc(Host::Picture)),
        (
            "after a split captioned table",
            caption_doc(Host::Rows(3, page_h / 2)),
        ),
        ("after a split table with notes", furniture_document(true)),
    ] {
        let para = doc.sections[0].paragraphs.last_mut().unwrap();
        para.controls
            .push(Control::Picture(picture("later", front(1, 1))));
        let mut cell_para = Paragraph::default();
        cell_para
            .controls
            .push(Control::Picture(picture("body", front(1, 1))));
        let mut t = table(1, 3000, None);
        t.cells[0].paragraphs.push(cell_para);
        para.controls.push(Control::Table(t));
        let list = layout(&doc);
        let p = doc.sections[0].section_def().unwrap().page.unwrap();
        let frame = (
            p.margin_left.0 as f32 / 100.0 + 9.0,
            (p.margin_top.0 + p.margin_header.0) as f32 / 100.0 + 7.0,
        );
        let later = (0..list.pages.len()).find_map(|page| image(&list, page, "later"));
        close(later, Some(frame), &format!("{what}: later body picture"));
        let cell = (0..list.pages.len())
            .flat_map(|page| {
                list.pages[page].items.iter().filter_map(|item| match item {
                    Item::Image { x, y, data, .. } if data.as_slice() == b"body" => Some((*x, *y)),
                    _ => None,
                })
            })
            .last();
        close(cell, Some(frame), &format!("{what}: later cell picture"));
    }
}
