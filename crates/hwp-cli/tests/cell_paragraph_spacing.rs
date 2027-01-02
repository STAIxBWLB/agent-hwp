//! #933: Hangul 12.30 cell positions from the #912 probes, in HWPUNIT.
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{
    Cell, CharShapeId, Control, Document, HwpChar, HwpUnit, LineSeg, ParaShapeId, Paragraph, Table,
};
use hwp_render::{FontStore, RenderIssueAccumulator, lineseg};
use std::path::{Path, PathBuf};
use temp_path::TempPath;

fn table_cells(doc: &mut Document) -> &mut Vec<Cell> {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(&mut t.cells),
            _ => None,
        })
        .unwrap()
}

fn cell(doc: &mut Document) -> &mut Vec<Paragraph> {
    &mut table_cells(doc)[0].paragraphs
}

fn sample(width: i32, before: i32, after: i32) -> Document {
    let mut doc = hwp_convert::from_markdown("Anchor\n\n| H |\n| --- |\n");
    doc.header.char_shapes[0].base_size = 1000;
    let mut shape = doc.header.para_shapes[0].clone();
    shape.margin_left = 0;
    shape.margin_right = 0;
    shape.spacing_top = before * 2;
    shape.spacing_bottom = after * 2;
    shape.line_spacing_type = 0;
    shape.line_spacing = 160;
    shape.line_spacing_old = 160;
    let id = ParaShapeId(doc.header.para_shapes.len() as u16);
    doc.header.para_shapes.push(shape);
    let p = Paragraph {
        para_shape: id,
        chars: vec![HwpChar::Text('X')],
        char_shape_runs: vec![(0, CharShapeId(0))],
        ..Default::default()
    };
    for ctrl in doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
    {
        if let Control::Table(t) = ctrl {
            t.inner_margins = [510, 510, 141, 141];
            t.cells[0].width = HwpUnit(width);
            t.cells[0].margins = t.inner_margins;
            t.cells[0].paragraphs = vec![p.clone(); 3];
        }
    }
    doc
}

fn convert(name: &str, doc: &Document) -> Document {
    let input = TempPath::new("cell-spacing", &format!("{name}.hwpx"));
    let output = TempPath::new("cell-spacing", &format!("{name}.hwp"));
    hwpx::write_document(doc, &input).unwrap();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("convert")
        .arg(&*input)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    hwp5::read_document(&output).unwrap().document
}

#[test]
fn saved_cell_positions_add_both_spacings_once() {
    // Force the middle paragraph's measured line count without relying on glyph widths.
    for (width, before, after, lines, starts, line_width) in [
        (14173, 0, 300, 8, [0, 1900, 15000], 13152),
        (11339, 0, 300, 10, [0, 1900, 18200], 10316),
        (14173, 0, 900, 8, [0, 2500, 16200], 13152),
        (14173, 500, 0, 8, [500, 2600, 15900], 13152),
        (14173, 1200, 0, 8, [1200, 4000, 18000], 13152),
        (14173, 500, 300, 8, [500, 2900, 16500], 13152),
        (9001, 500, 300, 12, [500, 2900, 22900], 7980),
    ] {
        let mut doc = sample(width, before, after);
        for _ in 1..lines {
            cell(&mut doc)[1].chars.extend([
                HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK),
                HwpChar::Text('X'),
            ]);
        }
        let mut out = convert("positions", &doc);
        let paras = cell(&mut out);
        assert_eq!(paras[1].line_segs.len(), lines);
        assert_eq!(paras[0].line_segs[0].seg_width, line_width);
        let actual: Vec<_> = paras.iter().map(|p| p.line_segs[0].v_pos).collect();
        assert_eq!(actual, starts, "{width} before {before} after {after}");
    }
}

fn keep_nested(doc: &mut Document) {
    lineseg::synthesize_linesegs_seeded(
        doc,
        &mut FontStore::new_isolated(),
        &mut RenderIssueAccumulator::new(),
        &lineseg::BodyFlow {
            seeds: &[],
            preserve_nested: true,
        },
    );
}

#[test]
fn a_retained_prefix_advances_by_its_own_space_after() {
    let mut doc = convert("prefix", &sample(14173, 500, 300));
    let paras = cell(&mut doc);
    paras[0].line_segs[0].v_pos = 700;
    let kept = paras[0].line_segs.clone();
    paras[1].line_segs.clear();
    keep_nested(&mut doc);
    let paras = cell(&mut doc);
    assert_eq!(paras[0].line_segs, kept);
    assert_eq!(paras[1].line_segs[0].v_pos, 3100);
    assert_eq!(paras[2].line_segs[0].v_pos, 5500);
}

#[test]
fn complete_native_cell_caches_and_body_lines_stay_intact() {
    let mut doc = convert("native", &sample(14173, 500, 300));
    // Deliberately different positions make a silent recomputation observable.
    cell(&mut doc)[1].line_segs[0].v_pos = 2731;
    let saved = cell(&mut doc).clone();
    let body: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .map(|p| p.line_segs.clone())
        .collect();
    keep_nested(&mut doc);
    assert_eq!(cell(&mut doc), &saved);
    for (p, expected) in doc.sections[0].paragraphs.iter().zip(body) {
        assert_eq!(p.line_segs, expected);
    }
}

fn edit(input: &Path, name: &str, args: &[&str]) -> TempPath {
    let (output, result) = try_edit(input, name, args);
    assert!(result.status.success(), "{result:?}");
    output
}

fn try_edit(input: &Path, name: &str, args: &[&str]) -> (TempPath, std::process::Output) {
    let output = TempPath::new("cell-spacing", name);
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("edit")
        .arg(input)
        .arg("-o")
        .arg(&*output)
        .args(args)
        .output()
        .unwrap();
    (output, result)
}

fn sample_path(name: &str) -> PathBuf {
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples");
    samples.join(name)
}

/// Every table in document order, a nested one after the table around it, as `ahwp edit` counts them.
fn tables(doc: &Document) -> Vec<&Table> {
    fn walk<'a>(paragraphs: &'a [Paragraph], out: &mut Vec<&'a Table>) {
        for control in paragraphs.iter().flat_map(|p| &p.controls) {
            if let Control::Table(table) = control {
                out.push(table);
            }
            for list in hwp_model::memo::nested_paragraph_lists(control) {
                walk(list, out);
            }
        }
    }
    let mut out = Vec::new();
    for section in &doc.sections {
        walk(&section.paragraphs, &mut out);
    }
    out
}

/// The text and the whole saved lines of every cell paragraph.
fn saved_lines(cells: &[Cell]) -> Vec<(String, &[LineSeg])> {
    let paragraphs = cells.iter().flat_map(|cell| &cell.paragraphs);
    paragraphs
        .map(|p| (p.plain_text(), &p.line_segs[..]))
        .collect()
}

/// The widths of the first lines of every cell; an empty list is left for Hangul to measure.
fn line_widths(mut doc: Document) -> Vec<Vec<i32>> {
    let cells = table_cells(&mut doc).iter();
    let lines = cells.map(|cell| &cell.paragraphs[0].line_segs);
    lines
        .map(|lines| lines.iter().map(|line| line.seg_width).collect())
        .collect()
}

/// #1069: the text width of a cell comes from its column, so deleting the row that made the column
/// wide measures the cells left in it again, wherever they moved, and leaves no line of the old
/// width in an HWPX output, which is not measured.
#[test]
fn deleting_the_widest_row_measures_the_other_cells_of_its_column_again() {
    let mut doc = hwp_convert::from_markdown("| H |\n| --- |\n| B |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(t),
            _ => None,
        })
        .unwrap();
    table.inner_margins = [0; 4];
    for (cell, width) in table.cells.iter_mut().zip([4000, 8000]) {
        (cell.width, cell.margins) = (HwpUnit(width), [0; 4]);
    }
    let line_width = |doc: &mut Document| cell(doc)[0].line_segs[0].seg_width;
    let mut native = convert("row-deletion", &doc);
    assert_eq!(line_width(&mut native), 8000, "setup: the column's width");

    let input = TempPath::new("cell-spacing", "row-deletion-native.hwp");
    let options = hwp5::WriteOptions {
        preserve_linesegs: true,
        ..Default::default()
    };
    hwp5::write_document(&native, &input, &options).unwrap();
    let edit = |name: &str, args: &[&str]| edit(&input, name, args);
    let hwp = |path: &TempPath| line_widths(hwp5::read_document(path).unwrap().document);
    let hwpx = |path: &TempPath| line_widths(hwpx::read_document(path).unwrap().document);

    let deleted = edit("row-deletion-edited.hwp", &["--delete-row", "0:1"]);
    assert_eq!(hwp(&deleted), [[4000]], "the width of the cell left");
    let moved = ["--add-row", "0:0:2:0", "--delete-row", "0:3"];
    let moved = edit("row-deletion-moved.hwp", &moved);
    assert_eq!(hwp(&moved), [[4000]; 3], "the cell left moved down");

    let kept = edit("row-deletion-kept.hwpx", &["--add-row", "0:0:2:0"]);
    let kept = hwpx(&kept);
    assert_eq!(kept[2..], [[8000]; 2], "the widths did not change");
    let deleted = edit("row-deletion-edited.hwpx", &["--delete-row", "0:1"]);
    assert_eq!(hwpx(&deleted), [[0i32; 0]], "no line of the old width");
}

/// #1069: each cell is compared with its own width before the edit. Another cell that holds the same
/// text, and saved lines too wide for it, says nothing about the lines of this one.
#[test]
fn deleting_a_row_compares_each_cell_with_its_own_width() {
    let mut doc = hwp_convert::from_markdown("| H | H |\n| --- | --- |\n| B | B |\n");
    let saved = cell(&mut convert("own-width", &doc))[0].line_segs[0];
    let line = hwp_model::LineSeg {
        seg_width: 6000,
        ..saved
    };
    let cells = table_cells(&mut doc);
    for (cell, width) in cells.iter_mut().zip([6000, 4000, 4000, 4000]) {
        cell.width = HwpUnit(width);
        cell.paragraphs[0].line_segs = vec![line];
    }
    let [_, _, left, right] = &cells[..] else {
        panic!("{cells:?}");
    };
    assert_eq!(left.paragraphs, right.paragraphs, "setup: the same content");
    let input = TempPath::new("cell-spacing", "own-width.hwpx");
    hwpx::write_document(&doc, &input).unwrap();
    let deleted = edit(&input, "own-width-edited.hwpx", &["--delete-row", "0:0"]);
    let deleted = line_widths(hwpx::read_document(&deleted).unwrap().document);
    assert_eq!(deleted, [vec![], vec![6000]], "the left column is narrower");
}

/// #1069: a column added and deleted again leaves every cell with its first width, so the batch
/// changes nothing and is refused, and beside another edit the table keeps its saved lines.
#[test]
fn a_column_added_and_deleted_again_keeps_the_saved_lines() {
    let input = sample_path("report-tables.hwpx");
    let cancelling = ["--add-col", "3", "--delete-col", "3:1"];
    let (output, result) = try_edit(&input, "cancelled.hwpx", &cancelling);
    assert!(!result.status.success() && !output.exists(), "{result:?}");
    let message = String::from_utf8_lossy(&result.stderr);
    assert!(message.contains("적용 가능한 편집이 없어"), "{message}");

    let with_another = [&cancelling[..], &["--add-row", "0"]].concat();
    let edited = edit(&input, "cancelled-beside.hwpx", &with_another);
    let before = hwpx::read_document(&input).unwrap().document;
    let after = hwpx::read_document(&edited).unwrap().document;
    let (before, after) = (tables(&before), tables(&after));
    assert_ne!(before[0].rows, after[0].rows, "setup: the other edit");
    assert_eq!(before.len(), after.len());
    let expected = saved_lines(&before[3].cells);
    assert!(expected.iter().any(|p| !p.1.is_empty()), "setup: lines");
    assert_eq!(saved_lines(&after[3].cells), expected);
}

/// #1069: a column added and deleted again leaves the others no unit off, also in a table where merged
/// cells hide the width of a column, and a cell split into rows keeps its width. Their lines stay.
#[test]
fn a_change_that_comes_back_keeps_the_saved_lines() {
    let input = sample_path("report-tables.hwpx");
    let before = hwpx::read_document(&input).unwrap().document;
    let lines = |doc: &Document, at: usize| -> Vec<(String, usize)> {
        let lines = saved_lines(&tables(doc)[at].cells).into_iter();
        let lines = lines.map(|(text, lines)| (text, lines.len()));
        lines.filter(|(text, _)| !text.is_empty()).collect()
    };
    for (name, table, args) in [
        ("four", 0, &["--add-col", "0", "--delete-col", "0:4"][..]),
        ("ten", 2, &["--add-col", "2", "--delete-col", "2:10"]),
        ("split", 0, &["--split-cell", "0:1:0"]),
    ] {
        let expected = lines(&before, table);
        assert!(expected.iter().map(|p| p.1).sum::<usize>() > 40, "setup");
        let args = [args, &["--set-cell", "1:0:0=X"]].concat();
        let edited = edit(&input, &format!("back-{name}.hwpx"), &args);
        let after = hwpx::read_document(&edited).unwrap().document;
        assert_eq!(lines(&after, table), expected, "{name}");
    }
}

/// #1069: an added column makes the first one narrower and the style gives it its width back, so
/// its lines stay; those of the second column go.
#[test]
fn a_style_that_gives_a_column_its_width_back_keeps_the_lines() {
    let text = "| abcdefghij | abcdefghij |";
    let mut doc = hwp_convert::from_markdown(&format!("{text}\n| --- | --- |\n{text}\n"));
    for cell in table_cells(&mut doc) {
        cell.width = HwpUnit(21260);
        cell.paragraphs[0].line_segs = vec![LineSeg {
            text_start: 0,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: 21260 - 1020,
            flags: 0x60000,
        }];
    }
    let input = TempPath::new("cell-spacing", "styled-width.hwpx");
    hwpx::write_document(&doc, &input).unwrap();
    let args = ["--add-col", "0", "--style-tables", "official"];
    let edited = edit(&input, "styled-width-edited.hwpx", &args);
    let edited = hwpx::read_document(&edited).unwrap().document;
    let cells = &tables(&edited)[0].cells;
    let body: Vec<_> = (cells.iter().filter(|cell| cell.row == 1))
        .map(|cell| (cell.width.0, cell.paragraphs[0].line_segs.len()))
        .collect();
    assert_eq!(body, [(21260, 1), (17860, 0), (3400, 0)]);
}

/// #1069: the cells below a deleted row keep the whole of their own saved lines in a native output.
#[test]
fn native_cells_below_a_deleted_row_keep_their_saved_lines() {
    let input = sample_path("journal-template.hwp");
    let edited = edit(&input, "row-shift.hwp", &["--delete-row", "0:0"]);
    let before = hwp5::read_document(&input).unwrap().document;
    let after = hwp5::read_document(&edited).unwrap().document;
    let (before, after) = (tables(&before)[0], tables(&after)[0]);
    let widths = before.cell_text_widths();
    let first = before.cells.iter().filter(|cell| cell.row == 0).count();
    assert_eq!(widths[first..], after.cell_text_widths(), "setup: widths");
    let expected = saved_lines(&before.cells[first..]);
    assert!(expected.iter().any(|p| !p.1.is_empty()), "setup: lines");
    assert_eq!(saved_lines(&after.cells), expected);
}

/// #1069: two rows with the same text and the same saved lines are two rows. Deleting one leaves the
/// lines of the other, in both formats.
#[test]
fn deleting_one_of_two_equal_rows_keeps_the_lines_of_the_other() {
    let mut doc = hwp_convert::from_markdown(
        "| A | B | C |\n| --- | --- | --- |\n| x | x | x |\n| x | x | x |\n",
    );
    for (at, cell) in table_cells(&mut doc).iter_mut().enumerate() {
        cell.width = HwpUnit([14173, 14173, 14174][at % 3]);
    }
    let native = convert("equal-rows", &doc);
    let hwp = TempPath::new("cell-spacing", "equal-rows-native.hwp");
    let options = hwp5::WriteOptions {
        preserve_linesegs: true,
        ..Default::default()
    };
    hwp5::write_document(&native, &hwp, &options).unwrap();
    let hwpx = TempPath::new("cell-spacing", "equal-rows-native.hwpx");
    hwpx::write_document(&native, &hwpx).unwrap();
    let before = saved_lines(&tables(&native)[0].cells);
    assert!(before.iter().all(|p| p.1.len() == 1), "setup: {before:?}");
    assert_eq!(before[3..6], before[6..], "setup: equal rows");
    for (input, name) in [(&hwp, "equal-rows.hwp"), (&hwpx, "equal-rows.hwpx")] {
        let output = edit(input, name, &["--delete-row", "0:1"]);
        let after = if name.ends_with("hwpx") {
            hwpx::read_document(&output).unwrap().document
        } else {
            hwp5::read_document(&output).unwrap().document
        };
        assert_eq!(saved_lines(&tables(&after)[0].cells), before[..6], "{name}");
    }
}

/// #1069: an edit inside a nested table changes the text of the outer cell, which still keeps or loses
/// its lines by its own width. No line is left that is wider than its cell.
#[test]
fn no_cell_keeps_a_line_wider_than_its_text() {
    let input = sample_path("report-tables.hwpx");
    let args = ["--set-cell", "3:0:0=ReviewWidthChange", "--add-col", "2"];
    let edited = edit(&input, "nested-width.hwpx", &args);
    let before = hwpx::read_document(&input).unwrap().document;
    let after = hwpx::read_document(&edited).unwrap().document;
    let (before, after) = (tables(&before)[2], tables(&after)[2]);
    assert_eq!(before.cols + 1, after.cols, "setup: the added column");
    let mut narrowed = 0;
    for (cell, width) in after.cells.iter().zip(after.cell_text_widths()) {
        for line in cell.paragraphs.iter().flat_map(|p| &p.line_segs) {
            assert!(line.seg_width <= width, "{} in {width}", line.seg_width);
        }
        narrowed += usize::from(cell.paragraphs.iter().all(|p| p.line_segs.is_empty()));
    }
    assert!(narrowed > 0, "setup: a cell lost its lines");
}
