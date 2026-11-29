//! Rule B19 (#672): Hancom lays a footnote's text out from the column left with the full column
//! width (every Save As cache stores seg_width = column width) and draws no fixed marker of its
//! own. The number is the note's own autoNum, shaped inline. Probe: a filled table in the note
//! text, whose cell rect sits at the line start, compared with the same table in the body, so no
//! assertion depends on a host font.

use hwp_model::{
    BorderFillId, Cell, Control, GenericControl, GsoPlacement, HwpChar, HwpUnit, Paragraph,
    ParagraphList, Table,
};
use hwp_render::display::Item;
use hwp_render::{FontStore, RenderIssueAccumulator};

const RED: u32 = 0x0000_00ff;
const BLUE: u32 = 0x00ff_0000;

/// A 1x1 table `width` HU wide. Wider than the column it is made floating, because only floating
/// tables are clamped to the line width (rule B18), so its drawn width measures the line box.
fn marker_table(fill: BorderFillId, width: i32) -> Table {
    Table {
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: width < 10_000,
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

fn table_para(fill: BorderFillId, width: i32) -> Paragraph {
    let mut p = Paragraph::default();
    p.controls.push(Control::Table(marker_table(fill, width)));
    p
}

fn add_fill(doc: &mut hwp_model::Document, color: u32) -> BorderFillId {
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(color),
        ..Default::default()
    });
    BorderFillId(doc.header.border_fills.len() as u16)
}

/// (x, width) of the body marker (blue) and the footnote marker (red).
fn markers(marker_w: i32) -> ((f32, f32), (f32, f32)) {
    let mut doc = hwp_convert::from_markdown("x\n");
    let red = add_fill(&mut doc, RED);
    let blue = add_fill(&mut doc, BLUE);
    let body = table_para(blue, marker_w);
    let anchor = &mut doc.sections[0].paragraphs[0];
    anchor.line_segs.clear();
    let note_index = anchor.controls.len() as u32;
    anchor.chars.push(HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        ctrl_id: *b"fn  ",
        payload: vec![0; 12],
        ctrl_index: Some(note_index),
    });
    anchor.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"fn  ",
        data: Vec::new(),
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![table_para(red, marker_w)],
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
    doc.sections[0].paragraphs.push(body);
    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let find = |color: u32| {
        let rects: Vec<(f32, f32)> = list.pages[0]
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Rect { x, w, fill, .. } if *fill == color => Some((*x, *w)),
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), 1, "one marker cell of {color:#x}: {rects:?}");
        rects[0]
    };
    (find(BLUE), find(RED))
}

#[test]
fn footnote_text_starts_at_the_column_left() {
    let (body, note) = markers(5_000);
    assert!(
        (note.0 - body.0).abs() < 0.01,
        "footnote text start {} must be the column left {}",
        note.0,
        body.0
    );
}

#[test]
fn footnote_line_box_is_the_full_column_width() {
    let (body, note) = markers(100_000);
    assert!(
        (note.1 - body.1).abs() < 0.01,
        "footnote line width {} must be the column width {}",
        note.1,
        body.1
    );
}

/// The drawn run texts of a document's first page, with system fonts (only the run text is
/// asserted, never a glyph or position, so no host font matters).
fn page_texts(doc: &hwp_model::Document) -> Vec<String> {
    let mut store = FontStore::new();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
    list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { run, .. } => Some(run.text.clone()),
            _ => None,
        })
        .collect()
}

/// Rule B19 (#672) on the genuine note structure: a note whose body opens with its own autoNum
/// (the `kt.hwpx` shape, which markdown import now authors) shows that number, `1)`, and a note
/// without an autoNum (probe `notes-a`) shows no number and no fixed marker.
#[test]
fn note_shows_its_own_auto_number_and_none_without_one() {
    let numbered = hwp_convert::from_markdown("Body[^1].\n\n[^1]: Note text.\n");
    let texts = page_texts(&numbered);
    assert!(
        texts.iter().any(|t| t == "1)"),
        "the note's own autoNum is drawn: {texts:?}"
    );

    let mut bare = numbered.clone();
    for control in &mut bare.sections[0].paragraphs[0].controls {
        if let Control::Generic(g) = control
            && g.ctrl_id == *b"fn  "
        {
            let body = &mut g.paragraph_lists[0].paragraphs[0];
            body.chars
                .retain(|c| !matches!(c, HwpChar::ExtCtrl { ctrl_id, .. } if ctrl_id == b"atno"));
            body.controls.clear();
            body.char_shape_runs = vec![(0, body.char_shape_runs[0].1)];
        }
    }
    let texts = page_texts(&bare);
    assert!(
        texts.iter().any(|t| t.contains("Note")),
        "the note text is still drawn: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("1)")),
        "a note without an autoNum draws no number: {texts:?}"
    );
}

/// Rule B19 (#672): the note area prints the same number as the body marker. ahwp's markdown
/// import numbers a table-cell note first, so the body note stores atno 2, while the body
/// marker counts only the notes the layout collects. Both must show one number. (Which number
/// Hancom gives cell notes is #677's open question; this only pins agreement.)
#[test]
fn note_area_number_matches_the_body_marker() {
    let doc = hwp_convert::from_markdown(
        "| h |\n|---|\n| D[^1] |\n\nA[^2].\n\n[^1]: Cell.\n[^2]: Body.\n",
    );
    let texts = page_texts(&doc);
    let marker = texts
        .iter()
        .position(|t| t.starts_with("A"))
        .and_then(|i| texts.get(i + 1))
        .cloned()
        .expect("body marker after A");
    let number = texts
        .iter()
        .position(|t| t.contains("Body"))
        .and_then(|i| i.checked_sub(1).map(|j| texts[j].clone()))
        .expect("note number before the note text");
    assert_eq!(
        number,
        format!("{marker})"),
        "note number must match body marker: {texts:?}"
    );
}
