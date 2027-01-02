//! #1013: a table cell that starts outside the grid is not drawn, so in a document without saved
//! lines it changes nothing else either.
#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, HwpChar, HwpUnit, Paragraph, Table};
use hwp_render::{FontStore, RenderIssueAccumulator};
use std::sync::atomic::{AtomicUsize, Ordering};

fn each_table(paragraphs: &mut [Paragraph], change: &mut dyn FnMut(&mut Table)) {
    for control in paragraphs.iter_mut().flat_map(|para| &mut para.controls) {
        for list in hwp_model::memo::nested_paragraph_lists_mut(control) {
            each_table(list, change);
        }
        if let Control::Table(table) = control {
            change(table);
        }
    }
}

fn clear_lines(paragraphs: &mut [Paragraph]) {
    for para in paragraphs {
        para.line_segs.clear();
        for ch in &mut para.chars {
            if matches!(ch, HwpChar::Text(c) if *c != ' ' && c.len_utf16() == 1) {
                *ch = HwpChar::Text('A');
            }
        }
        for control in &mut para.controls {
            for list in hwp_model::memo::nested_paragraph_lists_mut(control) {
                clear_lines(list);
            }
        }
    }
}

/// `table` with a wide and high cell right of its columns, or below its rows.
fn omit(table: &mut Table, below: bool) {
    let mut cell = table.cells[0].clone();
    (cell.col, cell.row) = if below {
        (0, table.rows)
    } else {
        (table.cols, 0)
    };
    (cell.col_span, cell.row_span) = (1, 1);
    (cell.width, cell.height) = (HwpUnit(30000), HwpUnit(20000));
    cell.paragraphs = vec![Paragraph::default()];
    table.cells.push(cell);
}

fn drawn(doc: &Document) -> Vec<String> {
    // The tests of this file run at the same time in one process.
    static FILES: AtomicUsize = AtomicUsize::new(0);
    let name = format!("{}.ttf", FILES.fetch_add(1, Ordering::Relaxed));
    let file = temp_path::TempPath::new("cell-outside", &name);
    std::fs::write(&file, font::weight_font(FACE, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    let mut warnings = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut fonts, &mut warnings);
    hwp_render::svg::render_svg(&list)
}

const FACE: &str = "HWP Layout Fixture";

/// Sets `doc` in the fixture face without saved lines, every letter replaced by the one it has.
fn prepare(doc: &mut Document) {
    for face in doc.header.fonts.iter_mut().flatten() {
        face.name = FACE.into();
    }
    for section in &mut doc.sections {
        clear_lines(&mut section.paragraphs);
    }
}

/// The names of the omitted cells that change the drawing of `doc`.
fn changes(doc: &Document) -> Vec<&'static str> {
    let before = drawn(doc);
    let mut wrong = Vec::new();
    for (name, below) in [("right", false), ("below", true)] {
        let mut doc = doc.clone();
        let mut tables = 0;
        for section in &mut doc.sections {
            each_table(&mut section.paragraphs, &mut |table| {
                tables += 1;
                omit(table, below);
            });
        }
        assert!(tables > 0);
        if drawn(&doc) != before {
            wrong.push(name);
        }
    }
    wrong
}

#[test]
fn an_omitted_cell_changes_nothing_in_a_sample_without_saved_lines() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/samples");
    let (mut compared, mut wrong) = (0, Vec::new());
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let mut doc = match path.extension().and_then(|e| e.to_str()) {
            Some("hwp") => hwp5::read_document(&path).unwrap().document,
            Some("hwpx") => hwpx::read_document(&path).unwrap().document,
            _ => continue,
        };
        prepare(&mut doc);
        let mut tables = 0;
        for section in &mut doc.sections {
            each_table(&mut section.paragraphs, &mut |_| tables += 1);
        }
        if tables == 0 {
            continue;
        }
        compared += 1;
        let changed = changes(&doc);
        if !changed.is_empty() {
            wrong.push((path.file_name().unwrap().to_owned(), changed));
        }
    }
    assert!(compared > 1, "{compared}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An inline table of one row, the cells given as (width, text, holds a small table).
fn inline_table(height: i32, cells: &[(i32, &str, bool)]) -> Table {
    let mut doc = hwp_convert::from_markdown(&format!(
        "|{}\n|{}\n",
        " |".repeat(cells.len()),
        "---|".repeat(cells.len())
    ));
    let controls = &mut doc.sections[0].paragraphs;
    let mut controls = controls.iter_mut().flat_map(|para| para.controls.drain(..));
    let table = controls.find_map(|control| match control {
        Control::Table(table) => Some(table),
        _ => None,
    });
    let mut table = table.expect("the table of the Markdown");
    assert_eq!(usize::from(table.cols), cells.len());
    table.placement = Some(hwp_model::GsoPlacement {
        treat_as_char: true,
        ..Default::default()
    });
    for (cell, &(width, text, nested)) in table.cells.iter_mut().zip(cells) {
        (cell.width, cell.height) = (HwpUnit(width), HwpUnit(height));
        let para = &mut cell.paragraphs[0];
        para.chars = text.chars().map(HwpChar::Text).collect();
        para.controls.clear();
        if nested {
            anchor(para, 0, inline_table(500, &[(900, "", false)]));
        }
    }
    table
}

fn anchor(para: &mut Paragraph, at: usize, table: Table) {
    let ctrl_index = Some(para.controls.len() as u32);
    para.chars.insert(
        at,
        HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index,
        },
    );
    para.controls.push(Control::Table(table));
}

/// The cases of the issue: text that breaks in a narrow cell, a table in a cell, and the table
/// between two words, each without a stored object height and with the height of its row.
#[test]
fn an_omitted_cell_changes_nothing_around_a_short_inline_table() {
    for (name, text, at) in [("alone", "", 0), ("between words", "AAAA", 2)] {
        for (cell, nested, stored) in [
            ("text", false, 0),
            ("table", true, 0),
            ("text", false, 4000),
            ("table", true, 4000),
        ] {
            let mut doc = hwp_convert::from_markdown("A\n\nA\n");
            let para = &mut doc.sections[0].paragraphs[0];
            para.chars = text.chars().map(HwpChar::Text).collect();
            let cells = [(2000, "AAAAAA", nested), (4000, "A", false)];
            let mut table = inline_table(4000, &cells);
            table.placement.as_mut().unwrap().height = stored;
            anchor(para, at, table);
            prepare(&mut doc);
            assert!(
                changes(&doc).is_empty(),
                "{name}, {cell}, {stored}: {:?}",
                changes(&doc)
            );
        }
    }
}

/// Merged cells that agree about the border between them only without the omitted cell (#978).
#[test]
fn an_omitted_cell_moves_no_border_of_merged_cells() {
    let mut table = inline_table(1000, &[(4000, "A", false); 6]);
    let template = table.cells[0].clone();
    let spans = [
        (0, 0, 2, 4000),
        (0, 2, 2, 6000),
        (0, 4, 2, 4000),
        (1, 0, 3, 9000),
        (1, 3, 3, 5000),
    ];
    let cells = spans.map(|(row, col, col_span, width)| {
        let mut cell = template.clone();
        (cell.row, cell.col, cell.col_span, cell.width) = (row, col, col_span, HwpUnit(width));
        cell
    });
    (table.rows, table.row_cell_counts, table.cells) = (2, vec![3, 2], cells.into());
    let mut doc = hwp_convert::from_markdown("A\n\nA\n");
    anchor(&mut doc.sections[0].paragraphs[0], 0, table);
    prepare(&mut doc);
    assert!(changes(&doc).is_empty(), "{:?}", changes(&doc));
}

/// A table that draws no cell takes no room between two words, as one without any cell.
#[test]
fn a_table_of_omitted_cells_takes_no_room_in_the_line() {
    let between_words = |omitted: bool| {
        let mut table = inline_table(1000, &[(2000, "", false)]);
        table.placement.as_mut().unwrap().height = 1000;
        if omitted {
            table.cells[0].col = table.cols;
        } else {
            table.cells.clear();
        }
        let mut doc = hwp_convert::from_markdown("A\n\nA\n");
        let para = &mut doc.sections[0].paragraphs[0];
        para.chars = "AAAA".chars().map(HwpChar::Text).collect();
        anchor(para, 2, table);
        prepare(&mut doc);
        drawn(&doc)
    };
    assert_eq!(between_words(true), between_words(false));
}
