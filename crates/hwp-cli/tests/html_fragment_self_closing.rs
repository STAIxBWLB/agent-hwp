//! #894: the HTML fragment importer read only `Event::Start` for `<tr>`, `<td>` and `<th>`, so the
//! self-closing spelling the fragment contract asks for (`<tr/>`, `<td/>`) fell through the
//! catch-all arm and the row or cell vanished. Both spellings must write the same table grid,
//! read back from `.hwpx` and `.hwp`. Assertions read the IR only, never rendered output.

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{Control, Document};

#[path = "common/temp_path.rs"]
mod temp_path;

fn ahwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.env("LANG", "en_US.UTF-8");
    for key in ["LC_ALL", "LC_MESSAGES", "HWP_LANG"] {
        command.env_remove(key);
    }
    command
}

/// A fresh directory for one test, created exclusively (`create_dir` fails if it already exists)
/// and removed when the test passes.
fn scratch(name: &str) -> temp_path::TempPath {
    let dir = temp_path::TempPath::new("ahwp-894", name);
    std::fs::create_dir(&dir).unwrap();
    dir
}

/// Writes `markdown` and runs `ahwp new -o <out> --from <md>`.
fn new_from(dir: &Path, markdown: &str, out: &str) -> PathBuf {
    let md = dir.join(format!("{out}.md"));
    std::fs::write(&md, markdown).unwrap();
    let path = dir.join(out);
    let output = ahwp()
        .args(["new", "-o"])
        .arg(&path)
        .arg("--from")
        .arg(&md)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{out}: {} {}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    path
}

fn read(path: &Path) -> Document {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("hwp") => hwp5::read_document(path).unwrap().document,
        Some("hwpx") => hwpx::read_document(path).unwrap().document,
        other => panic!("unexpected output extension: {other:?}"),
    }
}

/// Table size and sorted (row, col, col_span, row_span) per anchor cell.
type Grid = (u16, u16, Vec<(u16, u16, u16, u16)>);

/// [`Grid`] of the first table, or `None` when the document carries no table at all.
fn grid(doc: &Document) -> Option<Grid> {
    let table = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })?;
    let mut cells: Vec<_> = table
        .cells
        .iter()
        .map(|cell| (cell.row, cell.col, cell.col_span, cell.row_span))
        .collect();
    cells.sort();
    Some((table.rows, table.cols, cells))
}

/// Both spellings of one table must write the same grid in `.hwpx` and `.hwp`. The expected size
/// is per format: #877 drops a row no cell starts in from HWPX only.
fn assert_same_grid(
    label: &str,
    open_md: &str,
    closed_md: &str,
    hwpx_shape: (u16, u16),
    hwp_shape: (u16, u16),
) {
    let dir = scratch(label);
    for (extension, shape) in [("hwpx", hwpx_shape), ("hwp", hwp_shape)] {
        let open = new_from(&dir, open_md, &format!("{label}-open.{extension}"));
        let closed = new_from(&dir, closed_md, &format!("{label}-closed.{extension}"));
        let open = grid(&read(&open));
        let closed = grid(&read(&closed));
        assert_eq!(
            closed, open,
            "{label}: self-closing spelling wrote a different .{extension} grid"
        );
        assert_eq!(
            open.as_ref().map(|grid| (grid.0, grid.1)),
            Some(shape),
            "{label}: .{extension} table size"
        );
    }
}

#[test]
fn 자기_닫힘_행이_중간에_있어도_같은_표() {
    assert_same_grid(
        "middle",
        "Body.\n\n<table><tr><td>a</td><td>b</td></tr><tr></tr><tr><td>c</td><td>d</td></tr></table>\n",
        "Body.\n\n<table><tr><td>a</td><td>b</td></tr><tr/><tr><td>c</td><td>d</td></tr></table>\n",
        (3, 2),
        (3, 2),
    );
}

#[test]
fn 자기_닫힘_행이_마지막이어도_같은_표() {
    assert_same_grid(
        "last",
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr></table>\n",
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr/></table>\n",
        (1, 2),
        (2, 2),
    );
}

#[test]
fn 자기_닫힘_셀이_span을_지킨다() {
    assert_same_grid(
        "span",
        "Body.\n\n<table><tr><td colspan=\"2\" rowspan=\"2\"></td><td>x</td></tr><tr><td>y</td></tr></table>\n",
        "Body.\n\n<table><tr><td colspan=\"2\" rowspan=\"2\"/><td>x</td></tr><tr><td>y</td></tr></table>\n",
        (2, 3),
        (2, 3),
    );
}
