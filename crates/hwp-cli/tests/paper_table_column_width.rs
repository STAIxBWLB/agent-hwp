//! `paper build` fits generated tables to the template column (#867). The two-column
//! `fixtures/samples/journal-template.hwp` has a 23528 HWPUNIT column; Markdown tables are made at
//! the 42520 HWPUNIT default body width and must be narrowed to the column, for `.hwp` and `.hwpx`.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{Control, Document, Paragraph, Table};

/// The body column of `journal-template.hwp` (two columns), in HWPUNIT.
const COLUMN_WIDTH: i32 = 23528;

const MANUSCRIPT: &str = r#"---
title: Table width
authors:
  - name: Test Author
---

# Methods

| PLAIN_A | PLAIN_B | PLAIN_C |
| --- | --- | --- |
| 1 | 2 | 3 |
| 4 | 5 | 6 |

<table>
<tr><td colspan="2">MERGED_A</td><td>MERGED_B</td></tr>
<tr><td rowspan="2">MERGED_C</td><td>MERGED_D</td><td>MERGED_E</td></tr>
<tr><td>MERGED_F</td><td>MERGED_G</td></tr>
</table>

| PICTURE_A | PICTURE_B |
| --- | --- |
| ![cell figure](figure.png) | text |

<table>
<tr><td>NESTED_OUTER<table><tr><td>NESTED_A</td><td>NESTED_B</td></tr></table></td><td>NESTED_RIGHT</td></tr>
</table>
"#;

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

struct Inputs {
    _dir: temp_path::TempPath,
    map: PathBuf,
    manuscript: PathBuf,
}

fn inputs(prefix: &str, template: &Path) -> Inputs {
    inputs_with(prefix, template, MANUSCRIPT)
}

fn inputs_with(prefix: &str, template: &Path, manuscript_text: &str) -> Inputs {
    let dir = temp_path::TempPath::new(prefix, "dir");
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbaImage::from_pixel(40, 20, image::Rgba([30, 30, 240, 255]))
        .save(dir.join("figure.png"))
        .unwrap();
    let manuscript = dir.join("manuscript.md");
    std::fs::write(&manuscript, manuscript_text).unwrap();
    let map = dir.join("map.json");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "inspect"])
        .arg(template)
        .arg("-o")
        .arg(&map)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    Inputs {
        _dir: dir,
        map,
        manuscript,
    }
}

fn build(template: &Path, inputs: &Inputs, output: &Path) {
    build_with_stderr(template, inputs, output);
}

/// Builds as `build` does, in English, and returns the build's stderr (its warnings).
fn build_with_stderr(template: &Path, inputs: &Inputs, output: &Path) -> String {
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .env("HWP_LANG", "en")
        .args(["paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(&inputs.map)
        .arg("--from")
        .arg(&inputs.manuscript)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stderr).into_owned()
}

fn read(path: &Path) -> Document {
    if path.extension().is_some_and(|ext| ext == "hwpx") {
        hwpx::read_document(path).unwrap().document
    } else {
        hwp5::read_document(path).unwrap().document
    }
}

fn top_level_tables(document: &Document) -> Vec<&Table> {
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .collect()
}

fn cell_text(paragraphs: &[Paragraph]) -> String {
    paragraphs.iter().map(Paragraph::own_text).collect()
}

fn table_with<'a>(tables: &[&'a Table], marker: &str) -> &'a Table {
    tables
        .iter()
        .copied()
        .find(|table| {
            table
                .cells
                .iter()
                .any(|cell| cell_text(&cell.paragraphs).contains(marker))
        })
        .unwrap_or_else(|| panic!("no table with {marker}"))
}

/// The written width of every row: the cells that start in that row or cover it from above.
fn row_widths(table: &Table) -> Vec<i64> {
    (0..table.rows)
        .map(|row| {
            table
                .cells
                .iter()
                .filter(|cell| cell.row <= row && row < cell.row + cell.row_span.max(1))
                .map(|cell| i64::from(cell.width.0))
                .sum()
        })
        .collect()
}

fn cell<'a>(table: &'a Table, marker: &str) -> &'a hwp_model::Cell {
    table
        .cells
        .iter()
        .find(|cell| cell_text(&cell.paragraphs).contains(marker))
        .unwrap()
}

fn assert_fits_the_column(document: &Document, context: &str) {
    let tables = top_level_tables(document);
    for marker in ["PLAIN_A", "MERGED_A", "PICTURE_A"] {
        let table = table_with(&tables, marker);
        assert_eq!(
            row_widths(table),
            vec![i64::from(COLUMN_WIDTH); usize::from(table.rows)],
            "{context}: rows of the {marker} table"
        );
    }

    // Merged cells keep the sum of the columns they span.
    let merged = table_with(&tables, "MERGED_A");
    assert_eq!(
        cell(merged, "MERGED_A").width.0,
        cell(merged, "MERGED_C").width.0 + cell(merged, "MERGED_D").width.0,
        "{context}: column span"
    );
    assert_eq!(
        cell(merged, "MERGED_B").width.0,
        cell(merged, "MERGED_E").width.0,
        "{context}: third column"
    );
    assert_eq!(
        (
            cell(merged, "MERGED_F").width.0,
            cell(merged, "MERGED_G").width.0
        ),
        (
            cell(merged, "MERGED_D").width.0,
            cell(merged, "MERGED_E").width.0
        ),
        "{context}: the row under a row span"
    );

    // The picture in a cell is sized to the new cell width.
    let pictured = table_with(&tables, "PICTURE_A");
    let picture_cell = pictured
        .cells
        .iter()
        .find(|cell| {
            cell.paragraphs
                .iter()
                .any(|p| p.controls.iter().any(|c| matches!(c, Control::Picture(_))))
        })
        .unwrap_or_else(|| panic!("{context}: no picture in a cell"));
    let picture = picture_cell
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        picture.width.0, picture_cell.width.0,
        "{context}: picture width"
    );
}

#[test]
fn paper_build_fits_generated_tables_to_a_two_column_template() {
    let template = repo("fixtures/samples/journal-template.hwp");
    let inputs = inputs("ahwp-867-two-column", &template);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new("ahwp-867-two-column", &format!("built.{extension}"));
        build(&template, &inputs, &output);
        assert_fits_the_column(&read(&output), extension);
    }
}

/// A table the template itself carries outside the body keeps its cell widths, even when it is
/// wider than the column: only generated tables are fitted. The template's sample table (in the
/// body, replaced by the build) is copied after the last paragraph with 14000-wide cells.
#[test]
fn paper_build_leaves_the_template_tables_alone() {
    const TEMPLATE_CELL_WIDTH: i32 = 14000;
    let mut document = read(&repo("fixtures/samples/journal-template.hwp"));
    let section = &mut document.sections[0];
    let mut carrier = section
        .paragraphs
        .iter()
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|c| matches!(c, Control::Table(_)))
        })
        .expect("the template has a sample table")
        .clone();
    for control in &mut carrier.controls {
        if let Control::Table(table) = control {
            for cell in &mut table.cells {
                cell.width = hwp_model::HwpUnit(TEMPLATE_CELL_WIDTH);
            }
        }
    }
    section.paragraphs.push(carrier);
    let template = temp_path::TempPath::new("ahwp-867-template-table", "template.hwp");
    hwp5::write::write_document(&document, &template, &Default::default()).unwrap();

    let inputs = inputs("ahwp-867-template-table", &template);
    for extension in ["hwp", "hwpx"] {
        let output =
            temp_path::TempPath::new("ahwp-867-template-table", &format!("built.{extension}"));
        build(&template, &inputs, &output);
        let written = read(&output);
        assert_fits_the_column(&written, extension);
        let tables = top_level_tables(&written);
        let kept = tables
            .last()
            .unwrap_or_else(|| panic!("{extension}: no table"));
        assert!(
            kept.cells
                .iter()
                .all(|cell| cell.width.0 == TEMPLATE_CELL_WIDTH),
            "{extension}: the template table changed: {:?}",
            kept.cells
                .iter()
                .map(|cell| cell.width.0)
                .collect::<Vec<_>>()
        );
    }
}

/// A column at least as wide as the generated tables (42520 HWPUNIT) changes nothing: the
/// two-column part of `journal-template.hwp` is made single-column, and every generated table keeps
/// the cell widths the Markdown import gave it, also where only the grid itself fits.
#[test]
fn paper_build_keeps_tables_that_fit_a_wide_column() {
    for body in [49324, 42520] {
        check_kept_tables(body);
    }
}

/// `journal-template.hwp` with one column of `body` HWPUNIT on every page.
fn one_column_template(prefix: &str, body: i32) -> temp_path::TempPath {
    let mut document = read(&repo("fixtures/samples/journal-template.hwp"));
    let mut columns_changed = 0;
    for paragraph in &mut document.sections[0].paragraphs {
        for control in &mut paragraph.controls {
            if let Control::Generic(generic) = control
                && generic.ctrl_id == *b"cold"
                && generic.data.len() >= 2
            {
                // Column attribute bits 2-9: column count. Make every column definition one column.
                let attr = u16::from_le_bytes([generic.data[0], generic.data[1]]);
                let attr = (attr & !(0xff << 2)) | (1 << 2);
                generic.data[..2].copy_from_slice(&attr.to_le_bytes());
                generic.column_def = None;
                columns_changed += 1;
            }
            if let Control::SectionDef(def) = control
                && let Some(page) = &mut def.page
            {
                page.margin_right.0 += page.body_width() - body;
                assert_eq!(page.body_width(), body);
            }
        }
    }
    assert!(columns_changed > 0, "the template has a column definition");
    let template = temp_path::TempPath::new(prefix, "template.hwp");
    hwp5::write::write_document(&document, &template, &Default::default()).unwrap();
    template
}

fn check_kept_tables(body: i32) {
    let template = one_column_template("ahwp-867-wide", body);
    let inputs = inputs("ahwp-867-wide", &template);

    let imported = hwp_convert::from_markdown(MANUSCRIPT);
    let imported_tables = top_level_tables(&imported);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new("ahwp-867-wide", &format!("built.{extension}"));
        build(&template, &inputs, &output);
        let written = read(&output);
        let tables = top_level_tables(&written);
        // The import here has no image folder, so the picture table's widths differ from the
        // build's; it keeps the default body width instead.
        let pictured = table_with(&tables, "PICTURE_A");
        assert_eq!(
            row_widths(pictured),
            vec![42520; usize::from(pictured.rows)],
            "{extension}: the PICTURE_A table changed in a wide column"
        );
        for marker in ["PLAIN_A", "MERGED_A"] {
            let widths = |table: &Table| -> Vec<i32> {
                table.cells.iter().map(|cell| cell.width.0).collect()
            };
            assert_eq!(
                widths(table_with(&tables, marker)),
                widths(table_with(&imported_tables, marker)),
                "{extension}: the {marker} table changed in a wide column"
            );
        }
        // The outer table fits, so the table nested in its cell keeps its import widths too.
        assert_eq!(
            nested_widths(&tables, "NESTED_A"),
            nested_widths(&imported_tables, "NESTED_A"),
            "{extension}: the nested table changed in a column of {body}"
        );
    }
}

/// The cell widths of the table nested in a cell of the top-level table that holds `marker`.
fn nested_widths(tables: &[&Table], marker: &str) -> Vec<i32> {
    let table = nested_table_with(tables, marker);
    table.cells.iter().map(|cell| cell.width.0).collect()
}

fn nested_table_with<'a>(tables: &[&'a Table], marker: &str) -> &'a Table {
    tables
        .iter()
        .flat_map(|table| &table.cells)
        .flat_map(|cell| &cell.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table)
                if table
                    .cells
                    .iter()
                    .any(|cell| cell_text(&cell.paragraphs).contains(marker)) =>
            {
                Some(table)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no nested table with {marker}"))
}

/// The written left outer margin and object width of a table: `hp:outMargin` and `hp:sz` in
/// HWPX, the object common attributes (width at bytes 12..16, left outer margin at 24..26) in
/// HWP 5.0.
fn object_geometry(table: &Table) -> (i64, i64) {
    if let Some(placement) = &table.placement {
        return (
            i64::from(placement.out_margins[0]),
            i64::from(placement.width),
        );
    }
    let common = &table.common_data;
    (
        i64::from(u16::from_le_bytes([common[24], common[25]])),
        i64::from(i32::from_le_bytes(common[12..16].try_into().unwrap())),
    )
}

fn build_two_column(prefix: &str, manuscript: &str, extension: &str) -> Document {
    let template = repo("fixtures/samples/journal-template.hwp");
    let inputs = inputs_with(prefix, &template, manuscript);
    let output = temp_path::TempPath::new(prefix, &format!("built.{extension}"));
    build(&template, &inputs, &output);
    read(&output)
}

/// A narrowed table starts at the column's left edge: its left outer margin plus its grid fits
/// the column, so the grid does not run past the column's right edge.
#[test]
fn paper_build_keeps_a_fitted_table_inside_the_column() {
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-offset", MANUSCRIPT, extension);
        let tables = top_level_tables(&written);
        let table = table_with(&tables, "PLAIN_A");
        let (left, _) = object_geometry(table);
        let grid = row_widths(table)[0];
        assert!(
            left + grid <= i64::from(COLUMN_WIDTH),
            "{extension}: left outer margin {left} + grid {grid} > column {COLUMN_WIDTH}"
        );
    }
}

/// A table every column of which is merged in some row (spans [2, 1] and [1, 2]) has its object
/// width equal to its rows, not to the sum of its single-span columns.
#[test]
fn paper_build_writes_the_object_width_of_a_fitted_merged_table() {
    const MERGED: &str = "---\ntitle: Table width\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n<table>\n<tr><td colspan=\"2\">SPAN_A</td><td>SPAN_B</td></tr>\n<tr><td>SPAN_C</td><td colspan=\"2\">SPAN_D</td></tr>\n</table>\n";
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-merged-object", MERGED, extension);
        let tables = top_level_tables(&written);
        let table = table_with(&tables, "SPAN_A");
        assert_eq!(
            row_widths(table),
            vec![i64::from(COLUMN_WIDTH); 2],
            "{extension}: rows"
        );
        assert_eq!(
            object_geometry(table).1,
            i64::from(COLUMN_WIDTH),
            "{extension}: object width"
        );
    }
}

/// A column the import gives no width (header texts of 1, 1, 1, 20 and 2 characters leave the
/// last at 0) still gets a positive width, and every row adds up to the column exactly.
#[test]
fn paper_build_keeps_every_fitted_column_positive_and_rows_exact() {
    const NARROW: &str = "---\ntitle: Table width\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n| A | B | C | TWENTY_CHARACTERS_XX | MW |\n| --- | --- | --- | --- | --- |\n| 1 | 2 | 3 | 4 | 5 |\n";
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-minimum", NARROW, extension);
        let tables = top_level_tables(&written);
        let table = table_with(&tables, "TWENTY_CHARACTERS_XX");
        assert_eq!(
            row_widths(table),
            vec![i64::from(COLUMN_WIDTH); usize::from(table.rows)],
            "{extension}: rows {:?}",
            table
                .cells
                .iter()
                .map(|cell| cell.width.0)
                .collect::<Vec<_>>()
        );
        assert!(
            table.cells.iter().all(|cell| cell.width.0 > 0),
            "{extension}: a column collapsed"
        );
    }
}

/// A table nested in a narrowed table fits the inside of its cell: the new cell width less the
/// cell's left and right margins (`Table::cell_margins`), read back in both formats. Its object
/// width and every row equal that inner width, so it does not cross the cell border.
#[test]
fn paper_build_fits_a_nested_table_inside_its_cell() {
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-nested-inner", MANUSCRIPT, extension);
        let tables = top_level_tables(&written);
        let outer = table_with(&tables, "NESTED_OUTER");
        let (cell, nested) = outer
            .cells
            .iter()
            .find_map(|cell| {
                cell.paragraphs
                    .iter()
                    .flat_map(|paragraph| &paragraph.controls)
                    .find_map(|control| match control {
                        Control::Table(table) => Some((cell, table)),
                        _ => None,
                    })
            })
            .unwrap_or_else(|| panic!("{extension}: no nested table"));
        let margins = outer.cell_margins(cell);
        let inner = i64::from(cell.width.0) - i64::from(margins[0]) - i64::from(margins[1]);
        assert_eq!(
            (row_widths(nested), object_geometry(nested).1),
            (vec![inner; usize::from(nested.rows)], inner),
            "{extension}: nested rows and object width against the cell's inner width"
        );
    }
}

const FRONT: &str =
    "---\ntitle: Table width\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n";

/// The written object height of a table: `hp:sz` height in HWPX, common-data bytes 16..20 in
/// HWP 5.0.
fn object_height(table: &Table) -> i64 {
    if let Some(placement) = &table.placement {
        return i64::from(placement.height);
    }
    i64::from(i32::from_le_bytes(
        table.common_data[16..20].try_into().unwrap(),
    ))
}

fn nested_table(outer: &Table) -> &Table {
    outer
        .cells
        .iter()
        .flat_map(|cell| &cell.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("a nested table")
}

/// A table every cell of which spans rows (no single-row cell) still gets a positive object
/// height, and its object width is the column width.
#[test]
fn paper_build_writes_a_positive_height_for_a_fitted_row_spanning_table() {
    let manuscript = format!(
        "{FRONT}<table>\n<tr><td rowspan=\"2\" colspan=\"2\">SPANA</td><td rowspan=\"2\">SPANB</td></tr>\n<tr></tr>\n</table>\n"
    );
    // One that fits with room to spare, whose columns have cells of their own, is not resized (#996).
    let fitting = format!(
        "{FRONT}<table>\n<tr><td rowspan=\"2\">SPANA</td><td rowspan=\"2\">SPANB</td></tr>\n<tr></tr>\n</table>\n"
    );
    let template = one_column_template("ahwp-867-row-span", 45354);
    let inputs = inputs_with("ahwp-867-row-span", &template, &fitting);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new("ahwp-867-row-span", &format!("fits.{extension}"));
        build(&template, &inputs, &output);
        let written = read(&output);
        let tables = top_level_tables(&written);
        let table = table_with(&tables, "SPANA");
        let geometry = (object_geometry(table).1, object_height(table) > 0);
        assert_eq!(
            geometry,
            (42520, true),
            "{extension}: {}",
            object_height(table)
        );
    }
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-row-span", &manuscript, extension);
        let tables = top_level_tables(&written);
        let table = table_with(&tables, "SPANA");
        let geometry = (object_geometry(table).1, object_height(table) > 0);
        assert_eq!(
            geometry,
            (i64::from(COLUMN_WIDTH), true),
            "{extension}: object width and positive height (height {})",
            object_height(table)
        );
    }
}

/// A nested table that cannot be fitted into its cell (23 outer columns leave a cell 2 units
/// wide inside its margins, fewer than the nested table's 3 columns) keeps its import widths,
/// its rows add up to its own object width, and the build warns.
#[test]
fn paper_build_keeps_and_reports_a_nested_table_too_wide_for_its_cell() {
    let manuscript = tight_table_manuscript("<td>T1</td><td>T2</td><td>T3</td>");
    let imported = hwp_convert::from_markdown(&manuscript);
    let import_widths: Vec<i32> =
        nested_table(table_with(&top_level_tables(&imported), "TIGHT_OUTER"))
            .cells
            .iter()
            .map(|cell| cell.width.0)
            .collect();
    let template = repo("fixtures/samples/journal-template.hwp");
    let inputs = inputs_with("ahwp-867-tight", &template, &manuscript);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new("ahwp-867-tight", &format!("built.{extension}"));
        let stderr = build_with_stderr(&template, &inputs, &output);
        let written = read(&output);
        let tables = top_level_tables(&written);
        let nested = nested_table(table_with(&tables, "TIGHT_OUTER"));
        let widths: Vec<i32> = nested.cells.iter().map(|cell| cell.width.0).collect();
        assert_eq!(
            (
                widths,
                row_widths(nested)[0],
                stderr.contains("could not be fitted into their cell")
            ),
            (import_widths.clone(), object_geometry(nested).1, true),
            "{extension}: nested widths, row sum against object width, warning: {stderr}"
        );
    }
}

fn tight_table_manuscript(cells: &str) -> String {
    let mut row = format!("<td>TIGHT_OUTER<table><tr>{cells}</tr></table></td>");
    for column in 1..23 {
        row.push_str(&format!("<td>c{column}</td>"));
    }
    format!("{FRONT}<table>\n<tr>{row}</tr>\n</table>\n")
}

/// Two visible cells still need three logical columns, but the outer cell has only two units.
#[test]
fn paper_build_counts_columns_hidden_by_a_span_in_a_tight_cell() {
    let manuscript = tight_table_manuscript(r#"<td colspan="2">T1</td><td>T3</td>"#);
    let template = repo("fixtures/samples/journal-template.hwp");
    let inputs = inputs_with("ahwp-867-tight-span", &template, &manuscript);
    let imported = hwp_convert::from_markdown(&manuscript);
    let original = nested_widths(&top_level_tables(&imported), "T1");
    assert_eq!(original, [28_346, 14_173]);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new("ahwp-867-tight-span", &format!("built.{extension}"));
        let stderr = build_with_stderr(&template, &inputs, &output);
        let written = read(&output);
        let widths = nested_widths(&top_level_tables(&written), "T1");
        let warnings = stderr
            .matches("1 nested table(s) could not be fitted into their cell")
            .count();
        assert_eq!((&widths, warnings), (&original, 1), "{extension}: {stderr}");
        // The object is as wide as the grid, the part under the merged cell included.
        let tables = top_level_tables(&written);
        let (_, width) = object_geometry(nested_table_with(&tables, "T1"));
        assert_eq!(width, 42_519, "{extension}");
    }
}

/// In `.hwpx` a narrowed table is inline, so a paragraph margin or indent would shift it past
/// the column: the paragraph holding only the table gets its paragraph shape without them,
/// while text paragraphs keep theirs. `.hwp` tables are floating and column-relative and keep
/// the mapped shape.
#[test]
fn paper_build_clears_the_margins_of_a_fitted_table_paragraph_in_hwpx() {
    check_indented_table("ahwp-867-indent", false, None);
}

/// The first paragraph also carries the template's column definition.
#[test]
fn paper_build_clears_the_margins_when_the_table_starts_the_body() {
    check_indented_table("ahwp-867-first", true, None);
}

/// A page-number restart travels with the column definition to the first body paragraph.
#[test]
fn paper_build_clears_first_table_margins_with_a_carried_page_restart() {
    check_indented_table("ahwp-867-restart", true, Some(7));
}

fn check_indented_table(prefix: &str, table_first: bool, restart: Option<u16>) {
    let mut manuscript = MANUSCRIPT.to_owned();
    if table_first {
        manuscript = manuscript.replace("# Methods", "");
        manuscript.push_str("\n# Methods\n");
    }
    let mut document = read(&repo("fixtures/samples/journal-template.hwp"));
    if let Some(number) = restart {
        let body = hwp_cli::paper_map::inspect(&document, String::new())
            .sample_body
            .unwrap();
        let anchor = &mut document.sections[body.section].paragraphs[body.start];
        let mut data = 0u32.to_le_bytes().to_vec(); // Page number kind.
        data.extend_from_slice(&number.to_le_bytes());
        let marker = hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::PAGE_CONTROL,
            ctrl_id: *b"nwno",
            payload: hwp_convert::field::rev_payload(b"nwno"),
            ctrl_index: Some(anchor.controls.len() as u32),
        };
        let end = anchor
            .chars
            .iter()
            .position(|ch| matches!(ch, hwp_model::HwpChar::CharCtrl(13)))
            .unwrap_or(anchor.chars.len());
        anchor.chars.insert(end, marker);
        anchor
            .controls
            .push(Control::Generic(hwp_model::GenericControl {
                ctrl_id: *b"nwno",
                data,
                paragraph_lists: Vec::new(),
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
        anchor.line_segs.clear();
    }
    for shape in &mut document.header.para_shapes {
        shape.margin_left = 1500;
        shape.margin_right = 700;
        shape.indent = 600;
    }
    let template = temp_path::TempPath::new(prefix, "template.hwp");
    hwp5::write::write_document(&document, &template, &Default::default()).unwrap();
    let inputs = inputs_with(prefix, &template, &manuscript);
    for extension in ["hwp", "hwpx"] {
        let output = temp_path::TempPath::new(prefix, &format!("built.{extension}"));
        build(&template, &inputs, &output);
        let written = read(&output);
        let margins = |paragraph: &Paragraph| {
            let shape = &written.header.para_shapes[usize::from(paragraph.para_shape.0)];
            (shape.margin_left, shape.margin_right, shape.indent)
        };
        let paragraphs: Vec<&Paragraph> = written
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .collect();
        let table_paragraph = paragraphs
            .iter()
            .find(|paragraph| {
                paragraph.controls.iter().any(|control| {
                    matches!(control, Control::Table(table) if table.cells.iter().any(|cell| cell_text(&cell.paragraphs).contains("PLAIN_A")))
                })
            })
            .expect("the PLAIN_A table paragraph");
        if table_first {
            assert!(table_paragraph.controls.iter().any(|control| matches!(control,
                Control::Generic(g) if g.ctrl_id == *b"cold" && g.column_def.as_ref().is_some_and(|def| def.count == 2)
            )), "{extension}: the first table lost its column definition");
        }
        if let Some(number) = restart {
            assert!(
                table_paragraph
                    .controls
                    .iter()
                    .any(|control| matches!(control,
                        Control::Generic(g) if g.ctrl_id == *b"nwno"
                            && g.data.get(4..6) == Some(number.to_le_bytes().as_slice())
                    )),
                "{extension}: the first table lost its page restart"
            );
        }
        let text_paragraph = paragraphs
            .iter()
            .find(|paragraph| paragraph.own_text().contains("Methods"))
            .expect("the Methods heading");
        let tables = top_level_tables(&written);
        let expected_table_margins = if extension == "hwpx" {
            (0, 0, 0)
        } else {
            (1500, 700, 600)
        };
        assert_eq!(
            (
                margins(table_paragraph),
                margins(text_paragraph),
                row_widths(table_with(&tables, "PLAIN_A"))[0]
            ),
            (
                expected_table_margins,
                (1500, 700, 600),
                i64::from(COLUMN_WIDTH)
            ),
            "{extension}: table paragraph margins, text paragraph margins, table width"
        );
    }
}

/// A narrowed top-level table and a narrowed nested table read back with page break CELL, a
/// repeated header and the placement each format writes: inline in HWPX, floating in HWP 5.0.
#[test]
fn paper_build_writes_the_page_break_and_placement_of_fitted_tables() {
    for extension in ["hwp", "hwpx"] {
        let written = build_two_column("ahwp-867-bits", MANUSCRIPT, extension);
        let tables = top_level_tables(&written);
        let outer = table_with(&tables, "PLAIN_A");
        let nested = nested_table(table_with(&tables, "NESTED_OUTER"));
        for (name, table) in [("top-level", outer), ("nested", nested)] {
            let treat_as_char = match &table.placement {
                Some(placement) => placement.treat_as_char,
                None => u32::from_le_bytes(table.common_data[0..4].try_into().unwrap()) & 1 == 1,
            };
            assert_eq!(
                (table.attr & 0b11, (table.attr >> 2) & 1, treat_as_char),
                (2, 1, extension == "hwpx"),
                "{extension}: {name} page break, repeat header, treat as character"
            );
        }
    }
}

/// An outer cell paragraph that holds nothing but a narrowed nested table drops its left and
/// right margins and indent in `.hwpx`, as a body table paragraph does.
#[test]
fn paper_build_clears_the_margins_of_a_cell_paragraph_holding_only_a_nested_table() {
    let mut document = read(&repo("fixtures/samples/journal-template.hwp"));
    for shape in &mut document.header.para_shapes {
        shape.margin_left = 1500;
        shape.margin_right = 700;
        shape.indent = 600;
    }
    let template = temp_path::TempPath::new("ahwp-867-cell-indent", "template.hwp");
    hwp5::write::write_document(&document, &template, &Default::default()).unwrap();
    let manuscript = format!(
        "{FRONT}<table>\n<tr><td><table><tr><td>CELLONLY_A</td><td>CELLONLY_B</td></tr></table></td><td>CELLONLY_RIGHT</td></tr>\n</table>\n"
    );
    let inputs = inputs_with("ahwp-867-cell-indent", &template, &manuscript);
    let output = temp_path::TempPath::new("ahwp-867-cell-indent", "built.hwpx");
    build(&template, &inputs, &output);
    let written = read(&output);
    let tables = top_level_tables(&written);
    let outer = table_with(&tables, "CELLONLY_RIGHT");
    let holder = outer
        .cells
        .iter()
        .flat_map(|cell| &cell.paragraphs)
        .find(|paragraph| {
            paragraph
                .controls
                .iter()
                .any(|control| matches!(control, Control::Table(_)))
        })
        .expect("the cell paragraph holding the nested table");
    let shape = &written.header.para_shapes[usize::from(holder.para_shape.0)];
    assert_eq!(
        (
            holder.own_text(),
            shape.margin_left,
            shape.margin_right,
            shape.indent
        ),
        (String::new(), 0, 0, 0),
        "the nested table's cell paragraph: text, left and right margins, indent"
    );
}

#[test]
fn a_template_with_a_negative_side_margin_or_gutter_is_refused() {
    let source = read(&repo("fixtures/samples/journal-template.hwp"));
    for field in ["left", "right", "gutter"] {
        let dir = temp_path::TempPath::new("ahwp-paper-negative", "dir");
        std::fs::create_dir_all(&dir).unwrap();
        let mut document = source.clone();
        let page = document.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|paragraph| &mut paragraph.controls)
            .find_map(|control| match control {
                Control::SectionDef(def) => def.page.as_mut(),
                _ => None,
            })
            .unwrap();
        match field {
            "left" => page.margin_left.0 = -1000,
            "right" => page.margin_right.0 = -1000,
            _ => page.gutter.0 = -1000,
        }
        let template = dir.join("template.hwpx");
        hwpx::write_document(&document, &template).unwrap();
        let inputs = inputs("ahwp-paper-negative-in", &template);
        let output = dir.join("out.hwpx");
        let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["paper", "build", "--template"])
            .arg(&template)
            .arg("--map")
            .arg(&inputs.map)
            .arg("--from")
            .arg(&inputs.manuscript)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{field}: built");
        assert!(
            stderr.contains("본문 폭을 알 수 없습니다"),
            "{field}: {stderr}"
        );
        assert!(!output.exists(), "{field}: an output was written");
    }
}

/// #996: the gutter takes width only where the renderer gives it some, on a page bound at the left.
#[test]
fn a_gutter_of_a_top_bound_or_facing_page_does_not_narrow_the_table() {
    let source = read(&repo("fixtures/samples/journal-template.hwp"));
    for (binding, width) in [
        (0, COLUMN_WIDTH - 1000),
        (2, COLUMN_WIDTH),
        (4, COLUMN_WIDTH),
    ] {
        let dir = temp_path::TempPath::new("ahwp-paper-gutter", "dir");
        std::fs::create_dir_all(&dir).unwrap();
        let mut document = source.clone();
        let page = document.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|paragraph| &mut paragraph.controls)
            .find_map(|control| match control {
                Control::SectionDef(def) => def.page.as_mut(),
                _ => None,
            })
            .unwrap();
        page.gutter.0 += 2000;
        page.attr = (page.attr & !0b110) | binding;
        let template = dir.join("template.hwpx");
        hwpx::write_document(&document, &template).unwrap();
        let inputs = inputs("ahwp-paper-gutter-in", &template);
        let output = dir.join("out.hwpx");
        build(&template, &inputs, &output);
        let written = read(&output);
        let table = table_with(&top_level_tables(&written), "PLAIN_A");
        assert_eq!(
            row_widths(table),
            vec![i64::from(width); usize::from(table.rows)],
            "binding {binding}"
        );
    }
}
