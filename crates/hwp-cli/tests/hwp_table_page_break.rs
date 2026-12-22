//! #868: a `.hwp` table whose placement the writer synthesizes (no native common data, no
//! explicit placement) is written floating, so it must carry page break CELL and repeat header
//! (`0b110`) to continue on the next page in Hangul. Other tables keep their attribute.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, Document, Paragraph, Table};

const PAGE_BREAK_CELL_REPEAT_HEADER: u32 = 0b110;

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn assert_success(run: &std::process::Output, context: &str) {
    assert!(
        run.status.success(),
        "{context}: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

/// Every table in document order, nested tables in cells after their parent.
fn tables(document: &Document) -> Vec<&Table> {
    fn walk<'a>(paragraphs: &'a [Paragraph], out: &mut Vec<&'a Table>) {
        for paragraph in paragraphs {
            for control in &paragraph.controls {
                if let Control::Table(table) = control {
                    out.push(table);
                    for cell in &table.cells {
                        walk(&cell.paragraphs, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for section in &document.sections {
        walk(&section.paragraphs, &mut out);
    }
    out
}

fn written_attrs(path: &Path) -> Vec<u32> {
    let document = hwp5::read_document(path).unwrap().document;
    tables(&document).iter().map(|table| table.attr).collect()
}

/// `ahwp new --from <markdown> -o <name>`.
fn new_from(prefix: &str, markdown: &str, name: &str) -> temp_path::TempPath {
    let input = temp_path::TempPath::new(prefix, "in.md");
    std::fs::write(&input, markdown).unwrap();
    let output = temp_path::TempPath::new(prefix, name);
    let run = ahwp()
        .args(["new", "--from"])
        .arg(&*input)
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    assert_success(&run, "new --from");
    output
}

const MARKDOWN: &str =
    "# Long table\n\nBefore.\n\n| Item | Value |\n| --- | --- |\n| a | 1 |\n| b | 2 |\n\nAfter.\n";

#[test]
fn markdown_table_in_hwp_splits_across_pages() {
    let output = new_from("ahwp-868-md", MARKDOWN, "out.hwp");
    assert_eq!(written_attrs(&output), vec![PAGE_BREAK_CELL_REPEAT_HEADER]);
}

#[test]
fn html_tables_in_hwp_split_across_pages_including_nested_tables() {
    // A raw HTML table in Markdown imports through `from_html`.
    let markdown = "Before.\n\n<table><tr><th>Item</th><th>Value</th></tr><tr><td>a</td><td><table><tr><td>inner</td></tr></table></td></tr></table>\n\nAfter.\n";
    let output = new_from("ahwp-868-html", markdown, "out.hwp");
    let attrs = written_attrs(&output);
    assert_eq!(attrs.len(), 2, "outer and nested table: {attrs:?}");
    assert!(
        attrs
            .iter()
            .all(|attr| *attr == PAGE_BREAK_CELL_REPEAT_HEADER),
        "{attrs:?}"
    );
}

#[test]
fn edit_added_table_in_hwp_splits() {
    let prefix = "ahwp-868-edit";
    let source = new_from(prefix, "Head\n\nTail\n", "in.hwp");
    let output = temp_path::TempPath::new(prefix, "edited.hwp");
    let run = ahwp()
        .arg("edit")
        .arg(&*source)
        .arg("-o")
        .arg(&*output)
        .args(["--add-table", "Head=>[[\"a\",\"b\"],[\"1\",\"2\"]]"])
        .output()
        .unwrap();
    assert_success(&run, "edit --add-table");
    assert_eq!(written_attrs(&output), vec![PAGE_BREAK_CELL_REPEAT_HEADER]);
}

/// Writes `document` with the HWP 5.0 writer and returns the written table attributes.
fn write_and_read(prefix: &str, document: &Document) -> Vec<u32> {
    let output = temp_path::TempPath::new(prefix, "direct.hwp");
    hwp5::write::write_document(document, &output, &Default::default()).unwrap();
    written_attrs(&output)
}

fn markdown_table_mut(document: &mut Document) -> &mut Table {
    document
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap()
}

#[test]
fn explicit_placement_native_common_data_and_set_bits_keep_the_attribute() {
    let base = hwp_convert::from_markdown(MARKDOWN);
    assert_eq!(tables(&base)[0].attr, 0, "the model attribute stays 0");

    // Explicit placement: the caller owns the attribute.
    let mut placed = base.clone();
    markdown_table_mut(&mut placed).placement = Some(hwp_model::GsoPlacement {
        treat_as_char: true,
        ..Default::default()
    });
    assert_eq!(write_and_read("ahwp-868-placed", &placed), vec![0]);

    // Native object common data: written as the source holds it.
    let mut native = base.clone();
    let table = markdown_table_mut(&mut native);
    table.common_data = hwp5::write::synthesized_table_common_data(table);
    assert_eq!(write_and_read("ahwp-868-native", &native), vec![0]);

    // A synthesized placement whose page-break or repeat-header bits are already set keeps them.
    for attr in [1, 2, 0b100, 0b1001] {
        let mut set = base.clone();
        markdown_table_mut(&mut set).attr = attr;
        assert_eq!(write_and_read("ahwp-868-set", &set), vec![attr]);
    }

    // Other bits survive alongside the default.
    let mut other = base.clone();
    markdown_table_mut(&mut other).attr = 0b1000;
    assert_eq!(write_and_read("ahwp-868-other", &other), vec![0b1110]);
}

#[test]
fn hwpx_origin_table_written_as_hwp_keeps_its_attribute() {
    let prefix = "ahwp-868-hwpx";
    // Markdown to HWPX, then HWPX to HWP. The HWPX reader gives the table a placement.
    let hwpx_path = new_from(prefix, MARKDOWN, "mid.hwpx");
    let read = hwpx::read_document(&hwpx_path).unwrap().document;
    let hwpx_attr = tables(&read)[0].attr;
    assert!(tables(&read)[0].placement.is_some());
    let back = temp_path::TempPath::new(prefix, "back.hwp");
    let run = ahwp()
        .arg("convert")
        .arg(&*hwpx_path)
        .arg("-o")
        .arg(&*back)
        .output()
        .unwrap();
    assert_success(&run, "hwpx -> hwp");
    assert_eq!(written_attrs(&back), vec![hwpx_attr]);
}
