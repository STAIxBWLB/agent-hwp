//! #912: synthesized header, footer and table-cell line caches follow the paragraph's margins and
//! space-before the way Hangul saves them.
//!
//! No assertion depends on glyph widths: they pin the line box and the first line, and texts are
//! either one letter or far longer than the narrow box.

#[allow(dead_code)]
#[path = "../../hwp5/tests/support/hwp3.rs"]
mod hwp3_fixture;
#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::{
    CharShapeId, Control, Document, HwpChar, HwpUnit, LineSeg, ParaShapeId, Paragraph, Table,
};
use temp_path::TempPath;

fn run(command: &str, input: &Path, output: &Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg(command)
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn boxes(paragraph: &Paragraph) -> Vec<(i32, i32)> {
    let mut boxes: Vec<_> = paragraph
        .line_segs
        .iter()
        .map(|seg| (seg.col_start, seg.seg_width))
        .collect();
    boxes.dedup();
    boxes
}

fn tables(doc: &Document) -> Vec<&Table> {
    doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .collect()
}

/// The header or footer list with this control id.
fn band<'a>(doc: &'a Document, id: &[u8; 4]) -> &'a [Paragraph] {
    doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            Control::Generic(g) if g.ctrl_id == *id => Some(&g.paragraph_lists[0].paragraphs[..]),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(id)))
}

/// The document of the issue: both margins 20 mm, 30 pt before, 10 pt after, a 40 mm column.
fn composed(name: &str) -> Document {
    let spec = TempPath::new("nested-cache", &format!("{name}.yaml"));
    let output = TempPath::new("nested-cache", &format!("{name}.hwp"));
    let paragraph = r#"{type: paragraph, style: inset, runs: [{type: text, text: "가나다라마바사아자차카타파하"}]}"#;
    std::fs::write(
        &spec,
        format!(
            r#"version: "1.0"
page: {{width_mm: 210, height_mm: 297, margin_left_mm: 20, margin_right_mm: 20, margin_top_mm: 20, margin_bottom_mm: 20}}
styles:
  inset: {{font_size_pt: 10, margin_left_mm: 20, margin_right_mm: 20, spacing_before_pt: 30, spacing_after_pt: 10}}
sections:
  - id: main
    header: {{default: [{paragraph}]}}
    footer: {{default: [{paragraph}]}}
    blocks:
      - type: table
        columns: [{{width_mm: 40}}]
        rows:
          - cells:
              - blocks: [{paragraph}]
      - {paragraph}
"#
        ),
    )
    .unwrap();
    run("compose", &spec, &output);
    hwp5::read_document(&output).unwrap().document
}

/// Values Hangul saved for this document (issue #912, first table).
#[test]
fn composed_header_and_footer_lines_use_the_paragraph_box() {
    let doc = composed("bands");
    let body = doc.sections[0].paragraphs.last().unwrap();
    let body_box = boxes(body);
    assert_eq!(body_box.len(), 1);
    for id in [b"head", b"foot"] {
        let paragraph = &band(&doc, id)[0];
        assert_eq!(
            (paragraph.line_segs[0].v_pos, boxes(paragraph)),
            (3000, vec![(5669, 36850)]),
            "{}",
            String::from_utf8_lossy(id)
        );
        assert_eq!(boxes(paragraph), body_box, "the body already had this box");
    }
}

#[test]
fn composed_cell_lines_wrap_in_the_narrow_box() {
    let doc = composed("cell");
    let paragraph = &tables(&doc)[0].cells[0].paragraphs[0];
    assert_eq!(
        (paragraph.line_segs[0].v_pos, boxes(paragraph)),
        (3000, vec![(0, 1440)])
    );
    assert!(
        paragraph.line_segs.len() > 1,
        "14 syllables do not fit in 14.4 pt"
    );
}

/// `left`, `right`, `before` and `after` in HWPUNIT, stored doubled.
fn shape(doc: &mut Document, [left, right, before, after]: [i32; 4]) -> ParaShapeId {
    let mut shape = doc.header.para_shapes[0].clone();
    shape.margin_left = left * 2;
    shape.margin_right = right * 2;
    shape.spacing_top = before * 2;
    shape.spacing_bottom = after * 2;
    shape.indent = 0;
    shape.line_spacing_type = 0;
    shape.line_spacing = 160;
    shape.line_spacing_old = 160;
    doc.header.para_shapes.push(shape);
    ParaShapeId(doc.header.para_shapes.len() as u16 - 1)
}

fn letter(shape: ParaShapeId) -> Paragraph {
    Paragraph {
        para_shape: shape,
        chars: vec![HwpChar::Text('X')],
        char_shape_runs: vec![(0, CharShapeId(0))],
        ..Default::default()
    }
}

/// One one-cell table per case, the case's paragraph repeated in the cell, written as HWPX and
/// converted to HWP5.
fn converted(name: &str, cases: &[(i32, [i32; 4])], paragraphs: usize) -> Document {
    let mut doc = hwp_convert::from_markdown("Anchor\n\n| H |\n| --- |\n");
    doc.header.char_shapes[0].base_size = 1000;
    let anchor = doc.sections[0]
        .paragraphs
        .iter()
        .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .unwrap();
    let host = doc.sections[0].paragraphs[anchor].clone();
    doc.sections[0].paragraphs.truncate(anchor);
    for &(width, values) in cases {
        let shape = shape(&mut doc, values);
        let mut host = host.clone();
        for control in &mut host.controls {
            if let Control::Table(table) = control {
                table.cells.truncate(1);
                table.rows = 1;
                table.row_cell_counts = vec![1];
                table.inner_margins = [510, 510, 141, 141];
                let cell = &mut table.cells[0];
                cell.width = HwpUnit(width);
                cell.margins = [510, 510, 141, 141];
                cell.paragraphs = vec![letter(shape); paragraphs];
            }
        }
        doc.sections[0].paragraphs.push(host);
        doc.sections[0].paragraphs.push(letter(ParaShapeId(0)));
    }
    let source = TempPath::new("nested-cache", &format!("{name}.hwpx"));
    let target = TempPath::new("nested-cache", &format!("{name}.hwp"));
    hwpx::write_document(&doc, &source).unwrap();
    run("convert", &source, &target);
    hwp5::read_document(&target).unwrap().document
}

/// Measured in Hangul (`s912-a.hwp`, `s912-c.hwp`); the cell margins are 510 on each side.
#[test]
fn cell_line_box_rounds_the_container_and_then_subtracts_the_margins() {
    let measured = [
        // Inner 7983 rounds down to 7980; the result 6379 is not rounded again.
        ((9003, [1001, 600, 0, 0]), (1001, 6379)),
        ((9003, [1001, 602, 0, 0]), (1001, 6377)),
        ((9003, [1003, 0, 0, 0]), (1003, 6977)),
        ((9000, [3000, 3000, 0, 0]), (3000, 1980)),
        // 1480 is kept, 1380 falls back.
        ((9000, [3300, 3200, 0, 0]), (3300, 1480)),
        ((9000, [3300, 3300, 0, 0]), (0, 1440)),
        ((9000, [4000, 4000, 0, 0]), (0, 1440)),
    ];
    let doc = converted("boxes", &measured.map(|(case, _)| case), 1);
    let actual: Vec<_> = tables(&doc)
        .iter()
        .map(|table| boxes(&table.cells[0].paragraphs[0]))
        .collect();
    assert_eq!(actual, measured.map(|(_, line_box)| vec![line_box]));
}

/// The table states 510 on each side, so a converted HWP 3.0 cell caches lines 1020 narrower than
/// the cell (#914).
#[test]
fn a_converted_hwp3_cell_caches_lines_inside_the_table_margins() {
    let source = TempPath::new("nested-cache", "legacy.hwp");
    let target = TempPath::new("nested-cache", "legacy-converted.hwp");
    std::fs::write(&source, hwp3_fixture::rich_document()).unwrap();
    run("convert", &source, &target);
    let doc = hwp5::read_document(&target).unwrap().document;
    let cells: Vec<_> = tables(&doc)[0]
        .cells
        .iter()
        .map(|cell| (cell.width.0, boxes(&cell.paragraphs[0])))
        .collect();
    assert_eq!(
        cells,
        [
            (9600, vec![(0, 8580)]),
            (4800, vec![(0, 3780)]),
            (4800, vec![(0, 3780)]),
        ]
    );
}

#[test]
fn every_cell_paragraph_starts_after_its_space_before() {
    let doc = converted("spacing", &[(14173, [0, 0, 500, 0])], 3);
    let starts: Vec<_> = tables(&doc)[0].cells[0]
        .paragraphs
        .iter()
        .map(|p| p.line_segs[0].v_pos)
        .collect();
    // 10 pt text at 160%: each line advances 1600.
    assert_eq!(starts, [500, 2600, 4700]);
}

/// The body paragraph after a table must start below the grown cell content.
#[test]
fn text_after_a_table_clears_its_taller_cells() {
    let bottom = |seg: &LineSeg| seg.v_pos + seg.line_height;
    let doc = converted("flow", &[(14173, [0, 0, 1200, 0])], 4);
    let body = &doc.sections[0].paragraphs;
    let host = body
        .iter()
        .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .unwrap();
    let cell = &tables(&doc)[0].cells[0];
    let content = bottom(cell.paragraphs.last().unwrap().line_segs.last().unwrap());
    assert_eq!(content, 4 * 1200 + 3 * 1600 + 1000);
    let grid = content + 141 + 141;
    let anchor = body[host].line_segs[0].v_pos;
    let next = body[host + 1].line_segs[0].v_pos;
    assert!(
        next >= anchor + grid,
        "the next paragraph starts at {next}, inside the table ({anchor} + {grid})"
    );
}

/// A cell of [`body_after`]: first row, column, row span and content.
type GridCell = (u16, u16, u16, Vec<Paragraph>);

/// Converts a cacheless table of `rows` rows followed by a paragraph. Returns how far below the
/// table's anchor line that paragraph starts, and the saved document.
fn body_after(
    name: &str,
    rows: u16,
    cells: impl FnOnce(&mut Document) -> Vec<GridCell>,
) -> (i32, Document) {
    let mut doc = hwp_convert::from_markdown("Anchor\n\n| H |\n| --- |\n");
    doc.header.char_shapes[0].base_size = 1000;
    let cells = cells(&mut doc);
    let host = doc.sections[0]
        .paragraphs
        .iter()
        .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .unwrap();
    for control in &mut doc.sections[0].paragraphs[host].controls {
        if let Control::Table(table) = control {
            table.rows = rows;
            table.cols = cells.iter().map(|cell| cell.1).max().unwrap() + 1;
            table.inner_margins = [510, 510, 141, 141];
            table.row_cell_counts = (0..rows)
                .map(|row| cells.iter().filter(|cell| cell.0 == row).count() as u16)
                .collect();
            let model = table.cells[0].clone();
            table.cells = cells
                .iter()
                .map(|(row, col, row_span, paragraphs)| {
                    let mut cell = model.clone();
                    (cell.row, cell.col, cell.row_span) = (*row, *col, *row_span);
                    cell.width = HwpUnit(9000);
                    cell.margins = [510, 510, 141, 141];
                    cell.paragraphs = paragraphs.clone();
                    cell
                })
                .collect();
        }
    }
    doc.sections[0].paragraphs.truncate(host + 1);
    doc.sections[0].paragraphs.push(letter(ParaShapeId(0)));
    let source = TempPath::new("nested-cache", &format!("{name}.hwpx"));
    let target = TempPath::new("nested-cache", &format!("{name}.hwp"));
    hwpx::write_document(&doc, &source).unwrap();
    run("convert", &source, &target);
    let saved = hwp5::read_document(&target).unwrap().document;
    let body = &saved.sections[0].paragraphs;
    let offset = body[host + 1].line_segs[0].v_pos - body[host].line_segs[0].v_pos;
    (offset, saved)
}

/// The height the cell at `index` needs: the bottom of its last line and both cell margins.
fn needed(doc: &Document, index: usize) -> i32 {
    let cell = &tables(doc)[0].cells[index];
    let last = cell.paragraphs.last().unwrap().line_segs.last().unwrap();
    last.v_pos + last.line_height + 141 + 141
}

/// One 10 pt line and both cell margins.
const ONE_LINE_ROW: i32 = 1000 + 141 + 141;

/// `lines` lines in one paragraph, split by forced breaks so no font decides the count.
fn broken_lines(shape: ParaShapeId, lines: usize) -> Paragraph {
    let mut paragraph = letter(shape);
    for _ in 1..lines {
        paragraph
            .chars
            .push(HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK));
        paragraph.chars.push(HwpChar::Text('X'));
    }
    paragraph
}

#[test]
fn text_after_a_table_clears_a_merged_cell_with_space_before() {
    let (offset, saved) = body_after("merged-space", 2, |doc| {
        let plain = shape(doc, [0, 0, 0, 0]);
        let spaced = shape(doc, [0, 0, 1200, 0]);
        vec![
            (0, 0, 2, vec![letter(spaced); 4]),
            (0, 1, 1, vec![letter(plain)]),
            (1, 1, 1, vec![letter(plain)]),
        ]
    });
    let need = needed(&saved, 0);
    assert_eq!(need, 4 * 1200 + 3 * 1600 + ONE_LINE_ROW);
    assert!(
        offset >= need,
        "the next paragraph starts {offset} below the anchor, the merged cell needs {need}"
    );
}

#[test]
fn text_after_a_table_clears_a_merged_cell_with_several_lines() {
    let (offset, saved) = body_after("merged-lines", 2, |doc| {
        let plain = shape(doc, [0, 0, 0, 0]);
        vec![
            (0, 0, 2, vec![broken_lines(plain, 8)]),
            (0, 1, 1, vec![letter(plain)]),
            (1, 1, 1, vec![letter(plain)]),
        ]
    });
    let need = needed(&saved, 0);
    assert_eq!(need, 7 * 1600 + ONE_LINE_ROW);
    assert!(
        offset >= need,
        "the next paragraph starts {offset} below the anchor, the merged cell needs {need}"
    );
}

/// The first merged cell grows row 1, the second one covers rows 1 and 2. Row 0 lies outside the
/// second cell, so the table is one row taller than either cell.
#[test]
fn text_after_a_table_clears_two_overlapping_merged_cells() {
    let (offset, saved) = body_after("merged-overlap", 3, |doc| {
        let plain = shape(doc, [0, 0, 0, 0]);
        vec![
            (0, 0, 2, vec![broken_lines(plain, 8)]),
            (0, 1, 1, vec![letter(plain)]),
            (0, 2, 1, vec![letter(plain)]),
            (1, 1, 2, vec![broken_lines(plain, 8)]),
            (1, 2, 1, vec![letter(plain)]),
            (2, 0, 1, vec![letter(plain)]),
            (2, 2, 1, vec![letter(plain)]),
        ]
    });
    let need = needed(&saved, 0);
    assert_eq!(need, needed(&saved, 3));
    let grid = need + ONE_LINE_ROW;
    assert!(
        offset >= grid,
        "the next paragraph starts {offset} below the anchor, the rows need {grid}"
    );
}

#[test]
fn a_merged_cell_that_fits_its_rows_does_not_move_the_text_after_the_table() {
    let offset = |name: &str, lines: usize| {
        let (offset, saved) = body_after(name, 2, |doc| {
            let plain = shape(doc, [0, 0, 0, 0]);
            vec![
                (0, 0, 2, vec![broken_lines(plain, lines)]),
                (0, 1, 1, vec![broken_lines(plain, 2)]),
                (1, 1, 1, vec![broken_lines(plain, 2)]),
            ]
        });
        assert!(needed(&saved, 0) <= 2 * (1600 + ONE_LINE_ROW));
        offset
    };
    assert_eq!(offset("merged-fits", 3), offset("merged-one", 1));
}

/// One table Hangul measured for #954: two columns of 10 pt text, a one-line paragraph after it.
struct Measured {
    case: &'static str,
    /// Stored cell height and lines of each row. The second cell of a row always has one line.
    rows: [(i32, usize); 3],
    /// The first cell covers rows 0 and 1.
    merged: bool,
    stored_object: i32,
    /// Top and bottom outer margin.
    margins: [u16; 2],
    line: i32,
}

/// The saved height of the table's line and the distance from it to the next paragraph, after a
/// cacheless conversion to `.hwp`. `adjust` gets the finished table and a plain paragraph shape.
fn table_line(case: &Measured, adjust: impl Fn(&mut Table, ParaShapeId)) -> (i32, i32) {
    let plain = table_line_in(case, &adjust, false);
    // A section with a kept paragraph takes its positions from the layout prepass.
    assert_eq!(table_line_in(case, &adjust, true), plain, "{}", case.case);
    plain
}

fn table_line_in(
    case: &Measured,
    adjust: &impl Fn(&mut Table, ParaShapeId),
    keep_lines: bool,
) -> (i32, i32) {
    let mut doc = hwp_convert::from_markdown("Anchor\n\n| H |\n| --- |\n");
    doc.header.char_shapes[0].base_size = 1000;
    let plain = shape(&mut doc, [0, 0, 0, 0]);
    let kept = shape(&mut doc, [0, 0, 0, 0]);
    doc.header.para_shapes[usize::from(kept.0)].attr1 |= 1 << 18;
    let host = doc.sections[0]
        .paragraphs
        .iter()
        .position(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .unwrap();
    doc.sections[0].paragraphs[host].para_shape = plain;
    for control in &mut doc.sections[0].paragraphs[host].controls {
        if let Control::Table(table) = control {
            table.rows = 3;
            table.cols = 2;
            table.inner_margins = [510, 510, 141, 141];
            let [top, bottom] = case.margins;
            table.placement = Some(hwp_model::GsoPlacement {
                treat_as_char: true,
                width: 18000,
                height: case.stored_object,
                out_margins: [283, 283, top, bottom],
                ..table.placement.clone().unwrap_or_default()
            });
            let model = table.cells[0].clone();
            table.cells.clear();
            for (row, &(height, lines)) in case.rows.iter().enumerate() {
                for col in 0..2 {
                    if case.merged && (row, col) == (1, 0) {
                        continue;
                    }
                    let mut cell = model.clone();
                    (cell.row, cell.col) = (row as u16, col);
                    cell.row_span = if case.merged && (row, col) == (0, 0) {
                        2
                    } else {
                        1
                    };
                    cell.width = HwpUnit(9000);
                    // A merged cell stores the height of the rows it covers.
                    cell.height = HwpUnit(height * i32::from(cell.row_span));
                    cell.margins = [510, 510, 141, 141];
                    cell.paragraphs = vec![broken_lines(plain, if col == 0 { lines } else { 1 })];
                    table.cells.push(cell);
                }
            }
            table.row_cell_counts = (0..3)
                .map(|row| table.cells.iter().filter(|cell| cell.row == row).count() as u16)
                .collect();
            adjust(table, plain);
        }
    }
    doc.sections[0].paragraphs.truncate(host + 1);
    let after = if keep_lines { kept } else { plain };
    doc.sections[0].paragraphs.push(letter(after));
    let name = format!("{}-{keep_lines}", case.case);
    let source = TempPath::new("table-line", &format!("{name}.hwpx"));
    let target = TempPath::new("table-line", &format!("{name}.hwp"));
    hwpx::write_document(&doc, &source).unwrap();
    run("convert", &source, &target);
    let saved = hwp5::read_document(&target).unwrap().document;
    let body = &saved.sections[0].paragraphs;
    let line = body[host].line_segs[0];
    (
        line.line_height,
        body[host + 1].line_segs[0].v_pos - line.v_pos,
    )
}

/// Measured in Hangul for Mac 12.30.0 on cacheless tables (issue #954, cases A to I): a row is as
/// tall as its stored cells or its text, whichever is more, the object is the sum of its rows
/// whatever height it stores, and its line adds the table's own outer margins. The line spacing
/// is 600.
#[test]
fn an_inline_table_line_is_as_tall_as_its_rows_and_outer_margins() {
    let case = |case, rows, stored_object, margins, line| Measured {
        case,
        rows,
        merged: false,
        stored_object,
        margins,
        line,
    };
    let row = |height| [(height, 1); 3];
    let cases = [
        case("A", row(1282), 3846, [0, 0], 3846),
        case("B", row(3000), 9000, [0, 0], 9000),
        case("C", row(3000), 5000, [141, 141], 9282),
        case("D", row(3000), 12000, [141, 141], 9282),
        case("E", row(3000), 9000, [283, 850], 10133),
        case("F", row(500), 1500, [141, 141], 4128),
        Measured {
            merged: true,
            ..case(
                "G",
                [(1282, 6), (1282, 1), (6000, 1)],
                8564,
                [283, 283],
                15848,
            )
        },
        case(
            "H",
            [(1282, 23), (6000, 1), (1282, 1)],
            8564,
            [283, 283],
            44330,
        ),
        case(
            "I",
            [(3000, 1), (3000, 4), (3000, 1)],
            9000,
            [283, 283],
            12648,
        ),
    ];
    let actual: Vec<_> = cases
        .iter()
        .map(|c| (c.case, table_line(c, |_, _| {})))
        .collect();
    let measured: Vec<_> = cases
        .iter()
        .map(|c| (c.case, (c.line, c.line + 600)))
        .collect();
    assert_eq!(actual, measured);
}

/// The second sample of issue #954: every cell stores 3000 and the outer margins are 141 unless
/// the case says otherwise.
#[test]
fn an_inline_table_line_counts_uneven_cells_spacing_and_captions() {
    type Adjust = fn(&mut Table, ParaShapeId);
    fn store(table: &mut Table, row: u16, col: u16, height: i32) {
        let cell = table
            .cells
            .iter_mut()
            .find(|cell| (cell.row, cell.col) == (row, col))
            .unwrap();
        cell.height = HwpUnit(height);
    }
    fn caption(table: &mut Table, shape: ParaShapeId, side: hwp_model::CaptionSide) {
        table.caption = Some(hwp_model::Caption {
            side,
            direction: hwp_model::CaptionDirection::Horizontal,
            gap: 850,
            width: None,
            last_width: 18000,
            paragraphs: vec![letter(shape)],
        });
    }
    let cases: [(&'static str, bool, i32, Adjust); 8] = [
        ("first row 3000 and 2000", false, 9282, |t, _| {
            store(t, 0, 1, 2000)
        }),
        ("first row 5000 and 3000", false, 11282, |t, _| {
            store(t, 0, 0, 5000)
        }),
        ("interlocked spans", true, 11282, |t, _| {
            store(t, 0, 0, 5000);
            store(t, 1, 1, 8000);
            t.cells.retain(|cell| (cell.row, cell.col) != (2, 1));
            t.cells
                .iter_mut()
                .find(|cell| (cell.row, cell.col) == (1, 1))
                .unwrap()
                .row_span = 2;
            t.row_cell_counts = vec![2, 1, 1];
        }),
        ("merged cell stores 9000", true, 12282, |t, _| {
            store(t, 0, 0, 9000)
        }),
        ("merged cell stores 4000", true, 9282, |t, _| {
            store(t, 0, 0, 4000)
        }),
        ("cell spacing 283", false, 10414, |t, _| {
            t.cell_spacing = 283
        }),
        ("caption above", false, 11132, |t, shape| {
            caption(t, shape, hwp_model::CaptionSide::Top);
        }),
        ("caption below", false, 11132, |t, shape| {
            caption(t, shape, hwp_model::CaptionSide::Bottom);
        }),
    ];
    let actual = cases.map(|(case, merged, line, adjust)| {
        let table = Measured {
            case,
            rows: [(3000, 1); 3],
            merged,
            stored_object: 9000,
            margins: [141, 141],
            line,
        };
        (case, table_line(&table, adjust))
    });
    assert_eq!(
        actual,
        cases.map(|(case, _, line, _)| (case, (line, line + 600)))
    );
}

/// The lines of a cell do not include the height of a table inside it, so the row sum is too small
/// there and the stored object height stays the minimum, as before #954.
#[test]
fn an_inline_table_with_a_nested_table_keeps_its_stored_height() {
    let case = Measured {
        case: "nested table",
        rows: [(3000, 1); 3],
        merged: false,
        stored_object: 20000,
        margins: [141, 141],
        line: 20282,
    };
    let actual = table_line(&case, |table, _| {
        let mut nested = table.clone();
        nested.rows = 1;
        nested.cols = 1;
        nested.cells.truncate(1);
        nested.cells[0].height = HwpUnit(15000);
        nested.row_cell_counts = vec![1];
        nested.placement.as_mut().unwrap().height = 15000;
        let paragraph = &mut table.cells[2].paragraphs[0];
        paragraph.chars = vec![HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        }];
        paragraph.controls = vec![Control::Table(nested)];
    });
    assert_eq!(actual, (case.line, case.line + 600));
}

/// Two files saved by Hangul hold an inline table of height 1700 with a caption below it, gap 850:
/// two paragraphs of two lines at 0, 1600, 3500 and 5100, each 1000 high. The line that holds the
/// table is 8650 high there, which is 1700 + 850 + (5100 + 1000). The height counts every line and
/// paragraph of a caption below the table down to the bottom of its last line (#994). Several lines
/// above the table are not measured, so a caption there counts only when it is one line.
#[test]
fn an_inline_table_line_counts_every_line_of_its_caption() {
    let case = Measured {
        case: "caption with several lines",
        rows: [(3000, 1); 3],
        merged: false,
        stored_object: 9000,
        margins: [141, 141],
        line: 9282,
    };
    let caption = |side, paragraphs: usize, lines| {
        move |table: &mut Table, shape| {
            table.caption = Some(hwp_model::Caption {
                side,
                direction: hwp_model::CaptionDirection::Horizontal,
                gap: 850,
                width: None,
                last_width: 18000,
                paragraphs: vec![broken_lines(shape, lines); paragraphs],
            });
        }
    };
    use hwp_model::CaptionSide::{Bottom, Left, Right, Top};
    // The last line starts at 1600 in one paragraph of two lines, at 4800 in two of them.
    let one = 9282 + 850 + 1600 + 1000;
    let two = 9282 + 850 + 4800 + 1000;
    let short = 9282 + 850 + 1000;
    for (side, paragraphs, lines, line) in [
        (Bottom, 1, 1, short),
        (Bottom, 1, 2, one),
        (Bottom, 2, 2, two),
        (Top, 1, 1, short),
    ] {
        assert_eq!(
            table_line(&case, caption(side, paragraphs, lines)),
            (line, line + 600),
            "{side:?}, {paragraphs} paragraph(s) of {lines} line(s)"
        );
    }
    // Only the first paragraph has lines, as before a blank `<hp:p/>` or the text of a box that moved
    // here (#995). The others are laid out below them.
    for (blank, line) in [(true, one + 1600), (false, two)] {
        let some = |table: &mut Table, shape| {
            caption(Bottom, 2, 2)(table, shape);
            let paragraphs = &mut table.caption.as_mut().unwrap().paragraphs;
            let line = |at: i32| hwp_model::LineSeg {
                text_start: at as u32 * 2,
                v_pos: at * 1600,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width: 18000,
                flags: 0,
            };
            paragraphs[0].line_segs = vec![line(0), line(1)];
            if blank {
                paragraphs[1].chars.clear();
            }
        };
        assert_eq!(table_line(&case, some), (line, line + 600), "{blank}");
    }
    // A caption beside the table does not make its line higher.
    assert_eq!(
        [Left, Right].map(|side| table_line(&case, caption(side, 1, 2))),
        [(9282, 9882); 2]
    );
    // Hangul's line under a higher caption above the table is not measured: it keeps its height
    // without the caption. Only the saved height is compared, the layout prepass of a kept section
    // still starts the next paragraph below the drawn table.
    for paragraphs in [1, 2] {
        for keep_lines in [false, true] {
            assert_eq!(
                table_line_in(&case, &caption(Top, paragraphs, 2), keep_lines).0,
                case.line,
                "{paragraphs} paragraph(s) above, kept: {keep_lines}"
            );
        }
    }
    // Nor is the line above several columns of vertical text below the table.
    let vertical = |table: &mut Table, shape| {
        caption(Bottom, 1, 2)(table, shape);
        table.caption.as_mut().unwrap().direction = hwp_model::CaptionDirection::Vertical;
    };
    assert_eq!(table_line_in(&case, &vertical, false).0, case.line);
}

/// Hangul's height is not measured for a table taller than the page, so it keeps the stored object
/// height it had before #954.
#[test]
fn an_unmeasured_inline_table_keeps_its_previous_line() {
    let case = Measured {
        case: "taller than the page",
        rows: [(3000, 60), (3000, 1), (3000, 1)],
        merged: false,
        stored_object: 9000,
        margins: [141, 141],
        line: 9282,
    };
    assert_eq!(table_line_in(&case, &|_, _| {}, false).0, case.line);
}

/// The paragraph lists of the composed document a hostile space-before is tried in.
#[derive(Clone, Copy, Debug)]
enum Place {
    Header,
    Footer,
    Cell,
}

fn list_mut(doc: &mut Document, place: Place) -> &mut Vec<Paragraph> {
    let band = match place {
        Place::Header => Some(*b"head"),
        Place::Footer => Some(*b"foot"),
        Place::Cell => None,
    };
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|control| match control {
            Control::Generic(g) if band == Some(g.ctrl_id) => {
                Some(&mut g.paragraph_lists[0].paragraphs)
            }
            Control::Table(table) if band.is_none() => Some(&mut table.cells[0].paragraphs),
            _ => None,
        })
        .unwrap()
}

/// Converts a cacheless HWPX whose list holds one letter after `FAR` HWPUNIT and then `chars`
/// after `before`. Returns the saved lines of the second paragraph.
fn far_down(name: &str, place: Place, before: i32, chars: Vec<HwpChar>) -> Vec<LineSeg> {
    let mut doc = composed(name);
    let first = letter(shape(&mut doc, [0, 0, FAR, 0]));
    let mut second = letter(shape(&mut doc, [0, 0, before, 0]));
    second.chars = chars;
    *list_mut(&mut doc, place) = vec![first, second];
    let source = TempPath::new("nested-cache", &format!("{name}-far.hwpx"));
    let target = TempPath::new("nested-cache", &format!("{name}-far.hwp"));
    hwpx::write_document(&doc, &source).unwrap();
    run("convert", &source, &target);
    let mut saved = hwp5::read_document(&target).unwrap().document;
    let list = list_mut(&mut saved, place);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].line_segs[0].v_pos, FAR, "{place:?}");
    list[1].line_segs.clone()
}

/// The largest space-before a paragraph shape can store: two of them pass `i32::MAX`.
const FAR: i32 = i32::MAX / 2;

fn assert_one_line_at_the_limit(name: &str, place: Place, chars: Vec<HwpChar>) {
    let lines = far_down(name, place, FAR, chars);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].v_pos, i32::MAX);
}

/// Only the later lines pass the limit, so the per-line position is reached.
fn assert_later_lines_at_the_limit(name: &str, place: Place) {
    // The first paragraph's 10 pt line advances 1600.
    let before = i32::MAX - 1000 - FAR - 1600;
    let lines = far_down(name, place, before, vec![HwpChar::Text('가'); 400]);
    assert!(lines.len() > 1);
    assert_eq!(lines[0].v_pos, i32::MAX - 1000);
    assert_eq!(lines[1].v_pos, i32::MAX);
}

#[test]
fn header_line_at_the_position_limit_converts() {
    assert_one_line_at_the_limit("far-line-head", Place::Header, vec![HwpChar::Text('X')]);
}

#[test]
fn cell_line_at_the_position_limit_converts() {
    assert_one_line_at_the_limit("far-line-cell", Place::Cell, vec![HwpChar::Text('X')]);
}

#[test]
fn empty_header_paragraph_at_the_position_limit_converts() {
    assert_one_line_at_the_limit("far-empty-head", Place::Header, Vec::new());
}

#[test]
fn empty_cell_paragraph_at_the_position_limit_converts() {
    assert_one_line_at_the_limit("far-empty-cell", Place::Cell, Vec::new());
}

#[test]
fn later_header_lines_at_the_position_limit_convert() {
    assert_later_lines_at_the_limit("far-lines-head", Place::Header);
}

#[test]
fn later_cell_lines_at_the_position_limit_convert() {
    assert_later_lines_at_the_limit("far-lines-cell", Place::Cell);
}

/// 16 pt before, then one 10 pt line at 160%, as a saved record. The width marks it: synthesis
/// never writes 12340 here.
const SAVED_LINE: LineSeg = LineSeg {
    text_start: 0,
    v_pos: 1600,
    line_height: 1000,
    text_height: 1000,
    baseline_gap: 850,
    line_spacing: 600,
    col_start: 0,
    seg_width: 12340,
    flags: 0x0006_0000,
};

/// Converts a HWPX without body line caches whose list holds one letter per entry of `cached`,
/// each 1600 after the previous one, with [`SAVED_LINE`] where the entry is true. `edit` runs on
/// the document before it is written. Returns the saved document.
fn partly_cached(
    name: &str,
    place: Place,
    cached: &[bool],
    edit: impl FnOnce(&mut Document),
) -> Document {
    let mut doc = composed(name);
    let spaced = shape(&mut doc, [0, 0, 1600, 0]);
    for paragraph in &mut doc.sections[0].paragraphs {
        paragraph.line_segs.clear();
    }
    *list_mut(&mut doc, place) = cached
        .iter()
        .map(|&cached| Paragraph {
            line_segs: if cached { vec![SAVED_LINE] } else { Vec::new() },
            ..letter(spaced)
        })
        .collect();
    edit(&mut doc);
    let source = TempPath::new("nested-cache", &format!("{name}-partial.hwpx"));
    let target = TempPath::new("nested-cache", &format!("{name}-partial.hwp"));
    hwpx::write_document_with(
        &doc,
        &source,
        &hwpx::HwpxWriteOptions {
            preserve_linesegs: true,
        },
    )
    .unwrap();
    let mut read = hwpx::read_document(&source).unwrap().document;
    let input: Vec<_> = list_mut(&mut read, place)
        .iter()
        .map(|p| p.line_segs.clone())
        .collect();
    let expected: Vec<_> = cached
        .iter()
        .map(|&cached| if cached { vec![SAVED_LINE] } else { Vec::new() })
        .collect();
    assert_eq!(input, expected, "the input holds exactly these caches");
    run("convert", &source, &target);
    hwp5::read_document(&target).unwrap().document
}

fn starts(list: &[Paragraph]) -> Vec<i32> {
    list.iter().map(|p| p.line_segs[0].v_pos).collect()
}

/// The saved line ends at 1600 + 1000 + 600; the next paragraph starts 1600 below that.
fn assert_text_clears_the_kept_line(name: &str, place: Place) {
    let mut saved = partly_cached(name, place, &[true, false], |_| {});
    let list = list_mut(&mut saved, place);
    assert_eq!(list[0].line_segs, [SAVED_LINE], "the saved record is kept");
    assert_eq!(starts(list), [1600, 4800], "{place:?}");
}

/// The first paragraph is laid out again, so the record after it no longer describes its place.
fn assert_a_stale_later_line_is_replaced(name: &str, place: Place) {
    let mut saved = partly_cached(name, place, &[false, true], |_| {});
    let list = list_mut(&mut saved, place);
    assert_eq!(starts(list), [1600, 4800], "{place:?}");
    assert_ne!(list[1].line_segs[0].seg_width, SAVED_LINE.seg_width);
}

#[test]
fn header_text_after_a_saved_line_starts_below_it() {
    assert_text_clears_the_kept_line("kept-first-head", Place::Header);
}

#[test]
fn footer_text_after_a_saved_line_starts_below_it() {
    assert_text_clears_the_kept_line("kept-first-foot", Place::Footer);
}

#[test]
fn a_saved_header_line_after_new_text_is_laid_out_again() {
    assert_a_stale_later_line_is_replaced("kept-last-head", Place::Header);
}

#[test]
fn a_saved_footer_line_after_new_text_is_laid_out_again() {
    assert_a_stale_later_line_is_replaced("kept-last-foot", Place::Footer);
}

/// A header with nothing to lay out keeps every record, even two at one position.
#[test]
fn a_header_with_all_its_saved_lines_keeps_them() {
    let mut saved = partly_cached("kept-all", Place::Header, &[true, true], |_| {});
    for paragraph in list_mut(&mut saved, Place::Header) {
        assert_eq!(paragraph.line_segs, [SAVED_LINE]);
    }
}

/// Keeping a header line does not keep the cells of a table in the same header.
#[test]
fn a_table_in_a_header_with_saved_lines_recomputes_its_cells() {
    let mut saved = partly_cached("kept-table", Place::Header, &[true, false], |doc| {
        let mut table = tables(doc)[0].clone();
        for paragraph in &mut table.cells[0].paragraphs {
            paragraph.line_segs = vec![SAVED_LINE];
        }
        let host = &mut list_mut(doc, Place::Header)[1];
        host.chars.push(HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        });
        host.controls.push(Control::Table(table));
    });
    let host = &list_mut(&mut saved, Place::Header)[1];
    let Some(Control::Table(table)) = host.controls.first() else {
        panic!("the header table is written")
    };
    let line = &table.cells[0].paragraphs[0].line_segs[0];
    assert_eq!((line.v_pos, line.seg_width), (3000, 1440));
}

/// Landscape headers were not measured (#912), so their saved lines still do not move the text.
#[test]
fn an_unmeasured_header_keeps_its_saved_lines_in_place() {
    let mut saved = partly_cached("kept-wide", Place::Header, &[false, true], |doc| {
        let page = doc.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|p| &mut p.controls)
            .find_map(|c| match c {
                Control::SectionDef(def) => def.page.as_mut(),
                _ => None,
            })
            .unwrap();
        page.attr |= 1;
    });
    let list = list_mut(&mut saved, Place::Header);
    assert_eq!(list[0].line_segs[0].v_pos, 0);
    assert_eq!(list[1].line_segs, [SAVED_LINE]);
}

#[test]
fn a_cached_header_suffix_with_extreme_hanging_indent_is_remeasured() {
    let mut saved = partly_cached("extreme-indent", Place::Header, &[false, true], |doc| {
        let id = shape(doc, [0, 0, 1600, 0]);
        doc.header.para_shapes[id.0 as usize].indent = i32::MIN;
        list_mut(doc, Place::Header)[1].para_shape = id;
    });
    let list = list_mut(&mut saved, Place::Header);
    assert_eq!(starts(list), [1600, 4800]);
    assert_ne!(list[1].line_segs[0].seg_width, SAVED_LINE.seg_width);
}
