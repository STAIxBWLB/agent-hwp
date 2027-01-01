//! Rule B19 (#672): Hancom lays a footnote's text out from the column left with the full column
//! width (every Save As cache stores seg_width = column width) and draws no fixed marker of its
//! own. The number is the note's own autoNum, shaped inline. Probe: a filled table in the note
//! text, whose cell rect sits at the line start, compared with the same table in the body, so no
//! assertion depends on a host font.

use hwp_model::{
    BorderFillId, Cell, Control, GenericControl, GsoPlacement, HwpChar, HwpUnit, Paragraph,
    ParagraphList, Table,
};
use hwp_render::display::{Item, PathCmd};
use hwp_render::{FontStore, RenderIssueAccumulator};

#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

const RED: u32 = 0x0000_00ff;
const BLUE: u32 = 0x00ff_0000;

/// A 1x1 table `width` HU wide. Wider than the column it is made floating, because only floating
/// tables are clamped to the line width (rule B18), so its drawn width measures the line box.
fn marker_table(fill: BorderFillId, width: i32) -> Table {
    Table {
        instance_id: None,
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

fn attach_note(anchor: &mut Paragraph, body: Paragraph) {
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
            paragraphs: vec![body],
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

/// (x, width) of the body marker (blue) and the footnote marker (red).
fn markers(marker_w: i32) -> ((f32, f32), (f32, f32)) {
    let mut doc = hwp_convert::from_markdown("x\n");
    let red = add_fill(&mut doc, RED);
    let blue = add_fill(&mut doc, BLUE);
    let body = table_para(blue, marker_w);
    let anchor = &mut doc.sections[0].paragraphs[0];
    anchor.line_segs.clear();
    attach_note(anchor, table_para(red, marker_w));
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

/// Cell and body notes share a numbering sequence in anchor order (#677).
#[test]
fn cell_and_body_notes_share_anchor_order_and_marker_numbers() {
    let doc = hwp_convert::from_markdown(
        "| h |\n|---|\n| D[^1] |\n\nA[^2].\n\n[^1]: Cell.\n[^2]: Body.\n",
    );
    let texts = page_texts(&doc);
    let cell_note = texts
        .iter()
        .position(|text| text.contains("Cell"))
        .unwrap_or_else(|| panic!("the cell note must be drawn: {texts:?}"));
    assert!(cell_note > 0);
    assert_eq!(texts[cell_note - 1], "1)", "cell note number");
    let cell_marker = texts
        .iter()
        .position(|text| text == "D")
        .and_then(|index| texts.get(index + 1))
        .expect("cell marker after D");
    assert_eq!(cell_marker, "1");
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
    assert_eq!(marker, "2");
    assert_eq!(
        number,
        format!("{marker})"),
        "note number must match body marker: {texts:?}"
    );
}

/// Colored cell geometry identifies the note body without relying on glyph metrics.
fn tall_table_note(
    cached: bool,
    multirow: bool,
    row_height: i32,
    note_height: i32,
    lead_in: bool,
    earlier_note_height: Option<i32>,
) -> (Vec<usize>, Vec<usize>, bool) {
    let mut doc = hwp_convert::from_markdown(if lead_in {
        "Before\n\nAnchor\n"
    } else {
        "Anchor\n"
    });
    if let Some(height) = earlier_note_height {
        let mut marker = marker_table(BorderFillId(0), 5000);
        marker.cells[0].height = HwpUnit(height);
        let mut note = Paragraph::default();
        note.controls.push(Control::Table(marker));
        attach_note(&mut doc.sections[0].paragraphs[0], note);
    }
    let red = add_fill(&mut doc, RED);
    let blue = add_fill(&mut doc, BLUE);
    let mut table = marker_table(blue, 20000);
    table.attr = 2; // CELL.
    table.cells[0].height = HwpUnit(row_height);
    let mut note_anchor = Paragraph {
        chars: vec![HwpChar::Text('X')],
        ..Default::default()
    };
    let mut note_body = table_para(red, 5000);
    if let Control::Table(marker) = &mut note_body.controls[0] {
        marker.cells[0].height = HwpUnit(note_height);
    }
    attach_note(&mut note_anchor, note_body);
    if cached {
        note_anchor.line_segs.push(hwp_model::LineSeg {
            text_start: 0,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 800,
            line_spacing: 200,
            col_start: 0,
            seg_width: 20000,
            flags: 0,
        });
    } else {
        // The anchor is beyond the viewport of the clipped cacheless row.
        table.cells[0].paragraphs = vec![Paragraph::default(); 100];
    }
    table.cells[0].paragraphs.push(note_anchor);
    if multirow {
        table.rows = 2;
        table.row_cell_counts.push(1);
        let mut next = marker_table(BorderFillId(0), 20000).cells.remove(0);
        next.row = 1;
        table.cells.push(next);
    }
    let para = doc.sections[0].paragraphs.last_mut().unwrap();
    para.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"tbl ",
        payload: vec![0; 12],
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(Control::Table(table));

    let mut store = FontStore::new_isolated();
    let mut warns = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    if multirow || cached {
        assert_fragment_clears_note(&list, !multirow);
    }
    let pages_with = |color| {
        list.pages
            .iter()
            .enumerate()
            .flat_map(|(index, page)| {
                page.items.iter().filter_map(move |item| {
                    matches!(item, Item::Rect { fill, .. } if *fill == color).then_some(index)
                })
            })
            .collect()
    };
    let clipped = warns
        .finish()
        .issues
        .iter()
        .any(|issue| issue.code == hwp_render::RenderIssueCode::TableRowTooTallClipped);
    (pages_with(BLUE), pages_with(RED), clipped)
}

#[test]
fn footnote_of_a_split_single_cell_row_lands_on_the_final_fragment() {
    let (row, note, clipped) = tall_table_note(true, false, 130000, 2000, false, None);
    assert!(
        !clipped && row.len() > 1,
        "a cached row must split: {row:?}"
    );
    assert_eq!(note, [*row.last().unwrap()]);
}

#[test]
fn a_cell_row_that_reaches_the_note_band_splits_on_the_current_page() {
    let (row, note, clipped) = tall_table_note(true, false, 62000, 2000, true, None);
    assert!(!clipped);
    assert!(
        row.len() > 1 && row[0] == 0,
        "the row must start on the current page and split at its own notes: {row:?}"
    );
    assert_eq!(note, [*row.last().unwrap()]);
}

#[test]
fn deferred_cell_row_with_earlier_notes_splits_on_current_page() {
    let (row, note, clipped) = tall_table_note(true, false, 60000, 2000, true, Some(3500));
    assert!(!clipped);
    assert!(
        row.len() > 1 && row[0] == 0,
        "the earlier page note must leave a split row on the current page: {row:?}"
    );
    assert_eq!(note, [*row.last().unwrap()]);
}

#[test]
fn an_unsplit_cell_row_keeps_its_deferred_note_on_the_same_page() {
    let (row, note, clipped) = tall_table_note(true, false, 60000, 2000, true, None);
    assert!(!clipped);
    assert_eq!(row, [0]);
    assert_eq!(note, row);
}

#[test]
fn unmeasured_multirow_tables_emit_the_note_once_on_the_first_fragment() {
    let (row, note, clipped) = tall_table_note(true, true, 90000, 1000, false, None);
    assert!(
        !clipped && row.len() > 1,
        "a cached row must split: {row:?}"
    );
    assert_eq!(note, [row[0]]);
}

#[test]
fn a_clipped_cacheless_row_retains_its_footnote_text() {
    let (row, note, clipped) = tall_table_note(false, false, 90000, 1000, false, None);
    assert!(clipped, "fixture must exercise cacheless clipping");
    assert_eq!(note, [*row.last().unwrap()]);
}

#[test]
fn both_text_box_representations_draw_markers_and_note_text() {
    for native_hwp in [true, false] {
        text_box_notes_are_drawn(native_hwp);
    }
}

fn text_box_notes_are_drawn(native_hwp: bool) {
    let mut doc = hwp_convert::from_markdown(
        "Body\n\nBox[^1] [^e1]\n\n[^1]: Box footnote.\n[^e1]: Box endnote.\n",
    );
    let control_id = if native_hwp { *b"gso " } else { *b"rect" };
    let section = &mut doc.sections[0];
    let box_para = section.paragraphs.remove(1);
    let body = &mut section.paragraphs[0];
    body.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: control_id,
        payload: vec![0; 12],
        ctrl_index: Some(body.controls.len() as u32),
    });
    body.controls.push(Control::Generic(GenericControl {
        ctrl_id: control_id,
        data: if native_hwp {
            [1i32, 0, 0, 15000, 3000]
                .into_iter()
                .flat_map(i32::to_le_bytes)
                .collect()
        } else {
            Vec::new()
        },
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![box_para],
        }],
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: if native_hwp {
            Vec::new()
        } else {
            vec![hwp_model::ShapeGeom {
                placement: None,
                kind: hwp_model::ShapeKind::Rect,
                x: 0,
                y: 0,
                w: 15000,
                h: 3000,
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
                text_margins: None,
                text_vert_align: None,
            }]
        },
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }));
    let texts = page_texts(&doc);
    let box_label = texts
        .iter()
        .position(|text| text.trim_end() == "Box")
        .unwrap_or_else(|| panic!("text box label (native_hwp={native_hwp}): {texts:?}"));
    assert_eq!(
        texts.get(box_label + 1..box_label + 3),
        Some(["1".to_owned(), "1".to_owned()].as_slice()),
        "both box note markers (native_hwp={native_hwp}): {texts:?}"
    );
    for note in ["Box footnote", "Box endnote"] {
        assert_eq!(
            texts.iter().filter(|text| text.contains(note)).count(),
            1,
            "{note} must be drawn once (native_hwp={native_hwp}): {texts:?}"
        );
    }
}

fn assert_fragment_clears_note(list: &hwp_render::display::DisplayList, final_fragment: bool) {
    let mut fragment_pages = list.pages.iter().filter(|page| {
        page.items
            .iter()
            .any(|item| matches!(item, Item::Rect { fill: BLUE, .. }))
    });
    let page = if final_fragment {
        fragment_pages.next_back()
    } else {
        fragment_pages.next()
    }
    .expect("the table fragment is drawn");
    let last_row_bottom = page
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect {
                y, h, fill: BLUE, ..
            } => Some(y + h),
            _ => None,
        })
        .fold(0.0, f32::max);
    let note_top = page
        .items
        .iter()
        .find_map(|item| match item {
            Item::Rect { y, fill: RED, .. } => Some(*y),
            _ => None,
        })
        .expect("the note is on the selected fragment's page");
    assert!(
        last_row_bottom <= note_top,
        "the table fragment ends at {last_row_bottom:.2} pt and overlaps the note at {note_top:.2} pt"
    );
}

fn first_fragment_note_table(
    rows: u16,
    row_height: i32,
    note_height: i32,
    indivisible: Option<bool>,
) -> (hwp_render::display::DisplayList, bool) {
    let mut doc = hwp_convert::from_markdown("Before\n\nAnchor\n");
    let blue = add_fill(&mut doc, BLUE);
    let red = add_fill(&mut doc, RED);
    let mut note = marker_table(red, 5000);
    note.cells[0].height = HwpUnit(note_height);
    let mut note_para = Paragraph::default();
    note_para.controls.push(Control::Table(note));
    let mut table = marker_table(blue, 20000);
    table.rows = rows;
    table.row_cell_counts = vec![1; usize::from(rows)];
    table.cells[0].height = HwpUnit(row_height);
    if let Some(inline) = indivisible {
        table.attr = 0; // NONE.
        table.placement.as_mut().unwrap().treat_as_char = inline;
    }
    table.cells = (0..table.rows)
        .map(|row| Cell {
            row,
            ..table.cells[0].clone()
        })
        .collect();
    attach_note(&mut table.cells[0].paragraphs[0], note_para);
    let para = doc.sections[0].paragraphs.last_mut().unwrap();
    para.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"tbl ",
        payload: vec![0; 12],
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(Control::Table(table));
    let mut warnings = RenderIssueAccumulator::new();
    let list =
        hwp_render::layout::layout_document(&doc, &mut FontStore::new_isolated(), &mut warnings);
    let clipped = warnings
        .finish()
        .issues
        .iter()
        .any(|issue| issue.code == hwp_render::RenderIssueCode::TableRowTooTallClipped);
    (list, clipped)
}

#[test]
fn row_boundary_split_reserves_the_tables_own_first_fragment_note() {
    let (list, clipped) = first_fragment_note_table(9, 10000, 15000, None);
    assert!(!clipped);
    assert!(list.pages.len() > 1, "the table must split");
    assert_fragment_clears_note(&list, false);
}

#[test]
fn oversized_table_notes_do_not_clip_the_first_band() {
    let (list, clipped) = first_fragment_note_table(9, 10000, 100000, None);
    assert!(
        !clipped,
        "oversized notes must not clip an ordinary table band"
    );
    assert!(
        list.pages[0]
            .items
            .iter()
            .any(|item| { matches!(item, Item::Rect { fill: BLUE, .. }) }),
        "the first band must stay on its original page"
    );
}

#[test]
fn oversized_first_note_reservation_preserves_the_whole_table_move() {
    for inline in [false, true] {
        let (list, clipped) = first_fragment_note_table(1, 65000, 5000, Some(inline));
        assert!(
            !clipped,
            "the whole table must fit the fresh page, inline={inline}"
        );
        let rows: Vec<_> = list
            .pages
            .iter()
            .enumerate()
            .flat_map(|(page, list)| {
                list.items.iter().filter_map(move |item| match item {
                    Item::Rect { fill: BLUE, h, .. } => Some((page, *h)),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(
            rows,
            [(1, 650.0)],
            "move the whole table once, inline={inline}"
        );
    }
}

#[test]
fn mixed_inline_table_with_cell_notes_keeps_the_note_area() {
    let mut doc = hwp_convert::from_markdown("LeadTail\n");
    let red = add_fill(&mut doc, RED);
    let mut table = marker_table(BorderFillId(0), 5000);
    attach_note(&mut table.cells[0].paragraphs[0], table_para(red, 5000));
    let para = &mut doc.sections[0].paragraphs[0];
    let anchor = para
        .chars
        .iter()
        .enumerate()
        .filter_map(|(i, ch)| matches!(ch, HwpChar::Text(_)).then_some(i))
        .nth(4)
        .expect("trailing text after Lead");
    para.chars.insert(
        anchor,
        HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(para.controls.len() as u32),
        },
    );
    para.controls.push(Control::Table(table));
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut FontStore::new_isolated(),
        &mut RenderIssueAccumulator::new(),
    );
    assert_eq!(
        list.pages
            .iter()
            .flat_map(|page| &page.items)
            .filter(|item| { matches!(item, Item::Rect { fill: RED, .. }) })
            .count(),
        1,
        "the cell note still appears once"
    );
}

/// What stands at the bottom of the page above the notes.
#[derive(Clone, Copy, Debug)]
enum Tail {
    Text,
    TableThenText,
    TextThenTable,
    /// The line below the table carries a second note.
    TableThenNote,
    /// The last line in the table carries a second note.
    NoteInTable,
    /// A paragraph of several lines that carries a second note in its first line.
    LongText,
    /// The same with the second note in its third line.
    LongTextNoteLater,
}

/// `fillers` one-line paragraphs, the first with a footnote, then `tail`. None has saved lines.
/// The table's cell is blue, the cells of the notes are red, and only body text has letters.
fn body_above_a_note(fillers: usize, tail: Tail) -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("A\n");
    let red = add_fill(&mut doc, RED);
    let blue = add_fill(&mut doc, BLUE);
    let mut line = doc.sections[0].paragraphs[0].clone();
    line.line_segs.clear();
    line.controls.clear();
    line.chars.retain(|ch| matches!(ch, HwpChar::Text(_)));
    let mut shape = doc.header.para_shapes[line.para_shape.0 as usize].clone();
    shape.border_fill_id = 0;
    let mut styled = |keep: u32| {
        let mut shape = shape.clone();
        shape.attr1 |= keep;
        doc.header.para_shapes.push(shape);
        hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1)
    };
    let (plain, kept) = (styled(0), styled(1 << 17));
    line.para_shape = plain;

    let note = |height: i32| {
        let mut note = table_para(red, 5_000);
        if let Control::Table(table) = &mut note.controls[0] {
            table.cells[0].height = HwpUnit(height);
        }
        note
    };
    // The stored height holds one line of the three.
    let mut grown = marker_table(blue, 5_000);
    grown.cells[0].paragraphs = vec![line.clone(); 3];
    if let Tail::NoteInTable = tail {
        attach_note(&mut grown.cells[0].paragraphs[2], note(3_000));
    }
    let mut table = Paragraph {
        para_shape: plain,
        ..Paragraph::default()
    };
    table.chars.push(HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::OBJECT,
        ctrl_id: *b"tbl ",
        payload: vec![0; 12],
        ctrl_index: Some(0),
    });
    table.controls.push(Control::Table(grown));

    let body = &mut doc.sections[0].paragraphs;
    for _ in 0..fillers {
        body.push(line.clone());
    }
    attach_note(&mut body[1], note(6_000));
    match tail {
        Tail::Text => {}
        Tail::TableThenText | Tail::TableThenNote | Tail::NoteInTable => {
            if let Tail::TableThenNote = tail {
                attach_note(&mut line, note(3_000));
            }
            table.para_shape = kept;
            body.extend([table, line]);
        }
        Tail::TextThenTable => {
            line.para_shape = kept;
            body.extend([line, table]);
        }
        Tail::LongText | Tail::LongTextNoteLater => {
            let note_line = if let Tail::LongText = tail { 0 } else { 2 };
            let mut long = line.clone();
            for at in 0..6 {
                if at == note_line {
                    attach_note(&mut long, note(3_000));
                }
                if at == 5 {
                    break;
                }
                long.chars
                    .push(HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK));
                long.chars.push(HwpChar::Text('A'));
            }
            body.push(long);
        }
    }
    doc
}

/// The one-letter face, and every font of `doc` named after it: a line without glyphs is not
/// laid out. The store reads the file when it first needs the face, so keep the path as long.
fn fixture_fonts(doc: &mut hwp_model::Document) -> (FontStore, temp_path::TempPath) {
    let family = "HWP Layout Fixture";
    let file = temp_path::TempPath::new(
        "note-room",
        &format!("{:?}.ttf", std::thread::current().id()),
    );
    std::fs::write(&file, font::weight_font(family, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    for face in doc.header.fonts.iter_mut().flatten() {
        face.name = family.into();
    }
    (fonts, file)
}

/// The number of text lines on every page.
fn body_lines(doc: &hwp_model::Document, store: &mut FontStore) -> Vec<usize> {
    let mut warnings = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, store, &mut warnings);
    let letter = |item: &&Item| matches!(item, Item::Glyphs { run, .. } if run.text.contains('A'));
    list.pages
        .iter()
        .map(|page| page.items.iter().filter(letter).count())
        .collect()
}

/// Every page as the bottom of its lowest text line or body table, the separator of its notes, and the
/// number of its red cells.
fn body_and_separators(doc: &hwp_model::Document, store: &mut FontStore) -> Vec<(f32, f32, usize)> {
    let mut warnings = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, store, &mut warnings);
    list.pages
        .iter()
        .map(|page| {
            let rects = |color: u32| {
                page.items.iter().filter_map(move |item| match item {
                    Item::Rect { y, h, fill, .. } if *fill == color => Some((*y, y + h)),
                    _ => None,
                })
            };
            let letters = page.items.iter().filter_map(|item| match item {
                // A saved line ends 0.15 em below its baseline.
                Item::Glyphs { y, run, .. } if run.text.contains('A') => {
                    Some(y + 0.15 * run.size_pt)
                }
                _ => None,
            });
            let body = rects(BLUE)
                .map(|(_, bottom)| bottom)
                .chain(letters)
                .fold(0.0, f32::max);
            let note = rects(RED).map(|(top, _)| top).fold(f32::INFINITY, f32::min);
            // The separator is the last rule above the note.
            let separator = page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Path { commands, .. } => match commands.first() {
                        Some(PathCmd::MoveTo(_, y)) => Some(*y),
                        _ => None,
                    },
                    _ => None,
                })
                .filter(|y| *y < note && note.is_finite())
                .fold(f32::NEG_INFINITY, f32::max);
            (body, separator, rects(RED).count())
        })
        .collect()
}

/// #987: text without saved lines stops above the notes of its page, and so does a kept pair of
/// a line and a grown table, whichever comes first. The page is still filled to within a line.
#[test]
fn body_without_saved_lines_stops_above_the_notes_of_its_page() {
    for (tail, notes) in [
        (Tail::Text, 1),
        (Tail::TableThenText, 1),
        (Tail::TextThenTable, 1),
        (Tail::TableThenNote, 2),
        (Tail::NoteInTable, 2),
        (Tail::LongText, 2),
    ] {
        let mut slack = f32::INFINITY;
        let mut pages = 0;
        for fillers in 20..60 {
            let mut doc = body_above_a_note(fillers, tail);
            let (mut store, _file) = fixture_fonts(&mut doc);
            let drawn = body_and_separators(&doc, &mut store);
            pages = pages.max(drawn.len());
            assert_eq!(
                drawn.iter().map(|page| page.2).sum::<usize>(),
                notes,
                "{tail:?} {fillers}: every note is drawn once"
            );
            for (at, &(body, separator, red)) in drawn.iter().enumerate() {
                if red == 0 {
                    continue;
                }
                assert!(separator.is_finite(), "{tail:?} {fillers}: a separator");
                assert!(
                    body <= separator + 0.01,
                    "{tail:?} {fillers}: page {at} text ends at {body}, its notes at {separator}"
                );
                slack = slack.min(separator - body);
            }
        }
        assert!(pages > 1, "{tail:?}: the sweep crosses a page");
        assert!(
            slack < 21.5,
            "{tail:?}: {slack} pt stay free above the notes"
        );
    }
}

/// #987: the kept pair leaves the page together when the notes take its room.
#[test]
fn a_kept_pair_moves_as_one_when_the_notes_take_its_room() {
    for tail in [
        Tail::TableThenText,
        Tail::TextThenTable,
        Tail::TableThenNote,
        Tail::NoteInTable,
    ] {
        // The pair alone: the page on which its two paragraphs are drawn.
        let pages_of = |fillers: usize| {
            let mut doc = body_above_a_note(fillers, tail);
            let (mut store, _file) = fixture_fonts(&mut doc);
            let mut warnings = RenderIssueAccumulator::new();
            let (_, map) =
                hwp_render::layout::layout_document_with_segments(&doc, &mut store, &mut warnings);
            let last = doc.sections[0].paragraphs.len() - 1;
            [last - 1, last].map(|para| {
                map.rows
                    .iter()
                    .find(|row| {
                        row.kind == "para"
                            && row
                                .id
                                .split_once('.')
                                .is_some_and(|(_, path)| path == format!("0.{para}"))
                    })
                    .map(|row| row.page)
            })
        };
        let mut moved = 0;
        for fillers in 20..60 {
            let [first, second] = pages_of(fillers);
            assert!(first.is_some(), "{tail:?} {fillers}");
            assert_eq!(first, second, "{tail:?} {fillers}");
            moved += usize::from(first != pages_of(20)[0]);
        }
        assert!(moved > 0, "{tail:?}: the sweep moves the pair");
    }
}

/// #987: saved lines synthesized for the same document open their pages at the same lines, so
/// the two readings draw the body at one place each and both clear the notes.
#[test]
fn synthesized_lines_leave_the_room_of_the_notes() {
    for tail in [
        Tail::Text,
        Tail::TableThenText,
        Tail::TextThenTable,
        Tail::TableThenNote,
        Tail::NoteInTable,
        Tail::LongText,
        Tail::LongTextNoteLater,
    ] {
        for fillers in 20..60 {
            let mut doc = body_above_a_note(fillers, tail);
            let (mut store, _file) = fixture_fonts(&mut doc);
            let plain = body_and_separators(&doc, &mut store);
            let plain_lines = body_lines(&doc, &mut store);
            let mut warnings = RenderIssueAccumulator::new();
            hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
            let saved = body_and_separators(&doc, &mut store);
            assert_eq!(saved.len(), plain.len(), "{tail:?} {fillers}: pages");
            assert_eq!(
                body_lines(&doc, &mut store),
                plain_lines,
                "{tail:?} {fillers}: lines on each page"
            );
            let notes = |pages: &[(f32, f32, usize)]| pages.iter().map(|p| p.2).collect::<Vec<_>>();
            assert_eq!(
                notes(&saved),
                notes(&plain),
                "{tail:?} {fillers}: notes on each page"
            );
            for &(body, separator, red) in saved.iter().filter(|page| page.2 > 0) {
                assert!(
                    body <= separator + 0.01,
                    "{tail:?} {fillers}: {red} notes, text ends at {body}, notes at {separator}"
                );
            }
        }
    }
}

/// #987: a note of a paragraph with saved lines belongs to the page of the line that carries it,
/// also when the paragraph opens a page or crosses one.
#[test]
fn a_note_follows_its_saved_line_over_a_page_break() {
    // The first line's note, in a paragraph that crosses the page and in one that opens it.
    for (fillers, notes) in [(25, [2, 0]), (28, [1, 1])] {
        let mut doc = body_above_a_note(fillers, Tail::LongText);
        let (mut store, _file) = fixture_fonts(&mut doc);
        let mut warnings = RenderIssueAccumulator::new();
        hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
        let drawn = body_and_separators(&doc, &mut store);
        assert_eq!(
            drawn.iter().map(|page| page.2).collect::<Vec<_>>(),
            notes,
            "{fillers}"
        );
    }
    // The last line's note, in a paragraph that crosses the page.
    let mut doc = body_above_a_note(28, Tail::Text);
    let red = add_fill(&mut doc, RED);
    let mut long = doc.sections[0].paragraphs[2].clone();
    for _ in 0..5 {
        long.chars
            .push(HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK));
        long.chars.push(HwpChar::Text('A'));
    }
    attach_note(&mut long, table_para(red, 5_000));
    doc.sections[0].paragraphs.push(long);
    let (mut store, _file) = fixture_fonts(&mut doc);
    let mut warnings = RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warnings);
    let lines = &doc.sections[0].paragraphs.last().unwrap().line_segs;
    assert!(
        lines[1..].iter().any(|line| line.v_pos == 0),
        "the paragraph crosses a page"
    );
    let drawn = body_and_separators(&doc, &mut store);
    assert_eq!(
        drawn.iter().map(|page| page.2).collect::<Vec<_>>(),
        [1, 1],
        "the last line"
    );
}
