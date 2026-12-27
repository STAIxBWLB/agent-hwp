//! A table that states all four inner margins as zero reads back as zero (#893).
//!
//! `[0; 4]` used to be how a producer said "I state no margins", so the readers and the CLI view
//! treated an all-zero table as "take `DEFAULT_CELL_MARGINS`". #893 split the two meanings: the
//! `0xffff` sentinel on a side is the only inherit marker, and a stated zero is a zero. This file
//! pins the regression from both ends - a stated zero stays zero, and a table that states the
//! defaults keeps them - in the four positions a table can sit in and in both formats.
//!
//! Every assertion is font-independent. The margins are read as exact values; the geometry is
//! margin arithmetic between two of our own outputs on one host, so both sides of each comparison
//! see the same fonts (the doctrine `render_layout.rs` states for its identity cases).

use hwp_model::{
    Cell, CharShapeId, Control, Document, GenericControl, HwpChar, HwpUnit, Paragraph,
    ParagraphList, Table,
};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

#[path = "common/temp_path.rs"]
mod temp_path;

use temp_path::TempPath;

/// HWPUNIT per typographic point: the 510 HWPUNIT left margin is 5.10 pt.
const HWPUNIT_PER_PT: f64 = 100.0;

/// Where the measured margins are: on the table itself, or on a table nested in the host table.
#[derive(Clone, Copy)]
enum Position {
    Body,
    Cell,
    Caption,
    TextBox,
}

impl Position {
    fn label(self) -> &'static str {
        match self {
            Position::Body => "a body table",
            Position::Cell => "a table nested in a cell",
            Position::Caption => "a table inside a caption",
            Position::TextBox => "a table inside a text box",
        }
    }

    /// Tables the document holds: a cell and a caption place the measured table inside a host.
    fn table_count(self) -> usize {
        match self {
            Position::Body | Position::TextBox => 1,
            Position::Cell | Position::Caption => 2,
        }
    }

    /// Whether the layout artifact records the measured table's own rows. It does not descend
    /// into a caption (measured: the caption's host paragraph box covers the area, the nested
    /// table's rows never appear), so the caption case pins the JSON surface alone.
    fn in_layout(self) -> bool {
        !matches!(self, Position::Caption)
    }

    fn build(self, margins: [u16; 4]) -> Document {
        match self {
            Position::Body => body(margins),
            Position::Cell => nested_in_cell(margins),
            Position::Caption => nested_in_caption(margins),
            Position::TextBox => in_text_box(margins),
        }
    }
}

#[derive(Clone, Copy)]
enum Format {
    Hwpx,
    Hwp,
}

impl Format {
    fn label(self) -> &'static str {
        match self {
            Format::Hwpx => "hwpx",
            Format::Hwp => "hwp",
        }
    }

    fn extension(self) -> &'static str {
        self.label()
    }

    fn write(self, doc: &Document, path: &Path) {
        match self {
            Format::Hwpx => {
                let warnings = hwpx::write::write_document(doc, path).expect("hwpx write");
                assert!(
                    warnings.is_empty(),
                    "{}: the fixture must write cleanly: {warnings:?}",
                    path.display()
                );
            }
            Format::Hwp => {
                hwp5::write::write_document(doc, path, &Default::default()).expect("hwp5 write");
            }
        }
    }

    fn read(self, path: &Path) -> Document {
        match self {
            Format::Hwpx => hwpx::read_document(path).expect("hwpx read").document,
            Format::Hwp => hwp5::read_document(path).expect("hwp5 read").document,
        }
    }
}

/// A row of the `render --layout-json` artifact this test compares.
struct Row {
    kind: String,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Row {
    fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("ahwp-zero-margins", name);
    std::fs::create_dir_all(&*dir).expect("temp dir");
    dir
}

fn ahwp(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run ahwp");
    assert!(
        out.status.success(),
        "{args:?} failed: {} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    out.stdout
}

/// Every JSON object that is a table, in document order: a host before the tables it nests.
fn tables(value: &Value, found: &mut Vec<Value>) {
    match value {
        Value::Object(map) => {
            if map.contains_key("inner_margins") && map.contains_key("cells") {
                found.push(value.clone());
            }
            for child in map.values() {
                tables(child, found);
            }
        }
        Value::Array(items) => {
            for child in items {
                tables(child, found);
            }
        }
        _ => {}
    }
}

fn four(value: &Value) -> Vec<u64> {
    value
        .as_array()
        .expect("a four-sided margin")
        .iter()
        .map(|side| side.as_u64().expect("a margin side"))
        .collect()
}

/// The layout artifact the `render --layout-json` contract publishes, rows flattened.
fn layout_rows(path: &Path, format: Format) -> Vec<Row> {
    let doc = format.read(path);
    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let (list, map) =
        hwp_render::layout::layout_document_with_segments(&doc, &mut store, &mut warnings);
    let selected: Vec<usize> = (1..=list.pages.len()).collect();
    let artifact = hwp_cli::render_layout::layout_json(&list, &map, &selected);
    let mut rows = Vec::new();
    for page in artifact["pages"].as_array().expect("pages") {
        for row in page["rows"].as_array().expect("rows") {
            let box_ = &row["box"];
            rows.push(Row {
                kind: row["kind"].as_str().expect("row kind").to_string(),
                x0: box_["x0"].as_f64().expect("x0"),
                y0: box_["y0"].as_f64().expect("y0"),
                x1: box_["x1"].as_f64().expect("x1"),
                y1: box_["y1"].as_f64().expect("y1"),
            });
        }
    }
    rows
}

/// The measured table's own box and the first text line it holds: the innermost table is the
/// first table row, and the leftmost text row inside it starts at the cell's left margin. The
/// paragraph that hosts the table publishes the table's own box, so it is not a text line.
fn table_and_first_line(rows: &[Row]) -> (&Row, &Row) {
    let table = rows
        .iter()
        .find(|row| row.kind == "table")
        .expect("a table row");
    let same_box = |row: &&Row| {
        (row.x0 - table.x0).abs() < 0.01
            && (row.y0 - table.y0).abs() < 0.01
            && (row.x1 - table.x1).abs() < 0.01
            && (row.y1 - table.y1).abs() < 0.01
    };
    let line = rows
        .iter()
        .filter(|row| {
            row.kind == "para"
                && row.y0 >= table.y0 - 0.01
                && row.y1 <= table.y1 + 0.01
                && row.x0 >= table.x0 - 0.01
                && row.x1 <= table.x1 + 0.01
        })
        .filter(|row| !same_box(row))
        .min_by(|a, b| a.x0.total_cmp(&b.x0))
        .expect("a text line inside the table");
    (table, line)
}

/// A markdown table with the four inner margins and the cells stated as given.
///
/// The cells carry no own-margin flag, so they inherit whatever the table states - the rule this
/// file pins. The cell height is left at its 300 HWPUNIT minimum so a row is a table row, not a
/// pinned box.
fn table(margins: [u16; 4]) -> Table {
    let mut doc = hwp_convert::from_markdown("| A | B |\n|---|---|\n| C | D |\n");
    let mut table = first_table(&mut doc).clone();
    table.inner_margins = margins;
    for cell in &mut table.cells {
        cell.list_attr &= !Cell::OWN_MARGIN;
        cell.margins = [0; 4];
        cell.height = HwpUnit(300);
    }
    table
}

fn first_table(doc: &mut Document) -> &mut Table {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("the markdown table")
}

/// Left-align every paragraph shape: a centred cell paragraph would cancel the left margin between
/// the cell edge and its text, and the geometry case would have nothing to measure.
fn left_align(doc: &mut Document) {
    for shape in &mut doc.header.para_shapes {
        shape.attr1 &= !0x1c;
    }
}

/// One paragraph holding `control`, reached the way a reader and both writers reach a nested
/// control: by an `ExtCtrl` character naming its index. Without the marker the writers drop the
/// nested table silently (measured), and the fixture would test an empty cell.
fn controlling_paragraph(control: Control) -> Paragraph {
    let ctrl_id = control.ctrl_id();
    Paragraph {
        chars: vec![
            HwpChar::ExtCtrl {
                code: 11,
                ctrl_id,
                payload: Vec::new(),
                ctrl_index: Some(0),
            },
            HwpChar::CharCtrl(13),
        ],
        char_shape_runs: vec![(0, CharShapeId(0))],
        controls: vec![control],
        ..Paragraph::default()
    }
}

fn body(margins: [u16; 4]) -> Document {
    let mut doc = hwp_convert::from_markdown("| A | B |\n|---|---|\n| C | D |\n");
    left_align(&mut doc);
    *first_table(&mut doc) = table(margins);
    doc
}

fn nested_in_cell(margins: [u16; 4]) -> Document {
    let mut doc = hwp_convert::from_markdown("| A | B |\n|---|---|\n| C | D |\n");
    left_align(&mut doc);
    first_table(&mut doc).cells[0].paragraphs =
        vec![controlling_paragraph(Control::Table(table(margins)))];
    doc
}

fn nested_in_caption(margins: [u16; 4]) -> Document {
    let mut doc = hwp_convert::from_markdown("| A | B |\n|---|---|\n| C | D |\n");
    left_align(&mut doc);
    first_table(&mut doc).caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![controlling_paragraph(Control::Table(table(margins)))],
    });
    doc
}

fn in_text_box(margins: [u16; 4]) -> Document {
    let mut doc = hwp_convert::from_markdown("holder\n");
    left_align(&mut doc);
    let shape = GenericControl {
        ctrl_id: *b"rect",
        data: Vec::new(),
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![controlling_paragraph(Control::Table(table(margins)))],
        }],
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: vec![hwp_model::ShapeGeom {
            placement: Some(hwp_model::GsoPlacement {
                vert_offset: 1000,
                horz_offset: 1000,
                ..Default::default()
            }),
            kind: hwp_model::ShapeKind::Rect,
            x: 1000,
            y: 1000,
            w: 30000,
            h: 20000,
            points: Vec::new(),
            fill: 0,
            fill_gradient: None,
            border_color: 0,
            border_width: 100,
            round_ratio: 0,
            border_style: 0,
            arrow_start: 0,
            arrow_end: 0,
            anchored: false,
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
    };
    doc.sections[0]
        .paragraphs
        .push(controlling_paragraph(Control::Generic(shape)));
    doc
}

/// Write the stated-zero document and the stated-default document, then read both back through
/// the JSON surface and the layout artifact.
fn check(position: Position, format: Format) {
    let name = format!("{}-{}", position.label().replace(' ', "-"), format.label());
    let dir = workspace(&name);
    let zero_path = dir.join(format!("zero.{}", format.extension()));
    let plain_path = dir.join(format!("plain.{}", format.extension()));
    format.write(&position.build([0; 4]), &zero_path);
    format.write(
        &position.build(hwp_model::control::DEFAULT_CELL_MARGINS),
        &plain_path,
    );

    let zero_name = zero_path.file_name().unwrap().to_str().unwrap().to_string();
    let zero_json: Value =
        serde_json::from_slice(&ahwp(&dir, &["cat", &zero_name, "--format", "json"]))
            .expect("cat --format json");
    let plain_name = plain_path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let plain_json: Value =
        serde_json::from_slice(&ahwp(&dir, &["cat", &plain_name, "--format", "json"]))
            .expect("cat --format json");

    let mut zero_tables = Vec::new();
    tables(&zero_json, &mut zero_tables);
    assert_eq!(
        zero_tables.len(),
        position.table_count(),
        "{} in {}: the fixture must read back as {} table(s)",
        position.label(),
        format.label(),
        position.table_count()
    );
    let zero_table = &zero_tables[position.table_count() - 1];
    assert_eq!(
        four(&zero_table["inner_margins"]),
        vec![0; 4],
        "{} in {}: the file states all four inner margins as zero, and the JSON view must not \
         replace them with the default",
        position.label(),
        format.label()
    );
    for cell in zero_table["cells"].as_array().expect("cells") {
        assert_eq!(
            four(&cell["margins"]),
            vec![0; 4],
            "{} in {}: a cell with no own-margin flag inherits the stated zero, not \
             DEFAULT_CELL_MARGINS",
            position.label(),
            format.label()
        );
    }

    let mut plain_tables = Vec::new();
    tables(&plain_json, &mut plain_tables);
    assert_eq!(
        plain_tables.len(),
        position.table_count(),
        "{} in {}: the fixture must read back as {} table(s)",
        position.label(),
        format.label(),
        position.table_count()
    );
    let plain_table = &plain_tables[position.table_count() - 1];
    let defaults: Vec<u64> = hwp_model::control::DEFAULT_CELL_MARGINS
        .iter()
        .map(|side| u64::from(*side))
        .collect();
    assert_eq!(
        four(&plain_table["inner_margins"]),
        defaults,
        "{} in {}: a stated default must read back as stated",
        position.label(),
        format.label()
    );
    for cell in plain_table["cells"].as_array().expect("cells") {
        assert_eq!(
            four(&cell["margins"]),
            defaults,
            "{} in {}: a cell inheriting stated defaults keeps them",
            position.label(),
            format.label()
        );
    }

    if !position.in_layout() {
        return;
    }
    let zero_rows = layout_rows(&zero_path, format);
    let (zero_box, zero_line) = table_and_first_line(&zero_rows);
    let plain_rows = layout_rows(&plain_path, format);
    let (plain_box, plain_line) = table_and_first_line(&plain_rows);

    let left_margin_pt = f64::from(hwp_model::control::DEFAULT_CELL_MARGINS[0]) / HWPUNIT_PER_PT;
    let shift = plain_line.x0 - zero_line.x0;
    assert!(
        (shift - left_margin_pt).abs() < 0.01,
        "{} in {}: the 510 HWPUNIT left margin must move the first line {left_margin_pt:.2} pt \
         between the stated zero and the stated default; measured {shift:.2} pt",
        position.label(),
        format.label()
    );

    let vertical_pt = (f64::from(hwp_model::control::DEFAULT_CELL_MARGINS[2])
        + f64::from(hwp_model::control::DEFAULT_CELL_MARGINS[3]))
        / HWPUNIT_PER_PT;
    let growth = plain_box.height() - zero_box.height();
    assert!(
        growth >= vertical_pt - 0.01,
        "{} in {}: the stated 141 HWPUNIT top and bottom margins must widen the table row by at \
         least the {vertical_pt:.2} pt they add; measured {growth:.2} pt",
        position.label(),
        format.label()
    );
}

#[test]
fn stated_zero_margins_survive_a_body_table_in_hwpx() {
    check(Position::Body, Format::Hwpx);
}

#[test]
fn stated_zero_margins_survive_a_body_table_in_hwp() {
    check(Position::Body, Format::Hwp);
}

#[test]
fn stated_zero_margins_survive_a_cell_nested_table_in_hwpx() {
    check(Position::Cell, Format::Hwpx);
}

#[test]
fn stated_zero_margins_survive_a_cell_nested_table_in_hwp() {
    check(Position::Cell, Format::Hwp);
}

#[test]
fn stated_zero_margins_survive_a_caption_table_in_hwpx() {
    check(Position::Caption, Format::Hwpx);
}

#[test]
fn stated_zero_margins_survive_a_caption_table_in_hwp() {
    check(Position::Caption, Format::Hwp);
}

#[test]
fn stated_zero_margins_survive_a_text_box_table_in_hwpx() {
    check(Position::TextBox, Format::Hwpx);
}

#[test]
fn stated_zero_margins_survive_a_text_box_table_in_hwp() {
    check(Position::TextBox, Format::Hwp);
}
