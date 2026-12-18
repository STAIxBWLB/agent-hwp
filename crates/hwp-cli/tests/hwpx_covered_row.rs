//! #877: an HWPX table with a row in which no cell starts (a row covered completely by
//! row-spanning cells) is refused by Hancom. The writer drops such rows, and `validate` reports the
//! shape in an existing file. Assertions read the package XML only, never rendered output.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn ahwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.env("LANG", "en_US.UTF-8");
    for key in ["LC_ALL", "LC_MESSAGES", "HWP_LANG"] {
        command.env_remove(key);
    }
    command
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ahwp-877-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes `markdown` and runs `ahwp new -o <out> --from <md>`.
fn new_from(dir: &Path, markdown: &str, out: &str) -> PathBuf {
    let md = dir.join("in.md");
    std::fs::write(&md, markdown).unwrap();
    let path = dir.join(out);
    let status = ahwp()
        .args(["new", "-o"])
        .arg(&path)
        .arg("--from")
        .arg(&md)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    path
}

fn section0(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

fn attr_values(xml: &str, attr: &str) -> Vec<u32> {
    let needle = format!(" {attr}=\"");
    xml.match_indices(&needle)
        .map(|(i, _)| {
            let rest = &xml[i + needle.len()..];
            rest[..rest.find('"').unwrap()].parse().unwrap()
        })
        .collect()
}

/// (rowCnt, rows with a starting cell, `<hp:tr>` count, (row, rowSpan) per cell, cell count).
struct Shape {
    row_cnt: u32,
    owned_rows: usize,
    tr: usize,
    spans: Vec<(u32, u32)>,
    cells: usize,
}

fn shape(xml: &str) -> Shape {
    let rows = attr_values(xml, "rowAddr");
    let spans = attr_values(xml, "rowSpan");
    let mut owned = rows.clone();
    owned.sort_unstable();
    owned.dedup();
    Shape {
        row_cnt: attr_values(xml, "rowCnt")[0],
        owned_rows: owned.len(),
        tr: xml.matches("<hp:tr>").count(),
        spans: rows.iter().copied().zip(spans).collect(),
        cells: xml.matches("<hp:tc ").count(),
    }
}

fn validate(path: &Path) -> (bool, String) {
    let out = ahwp()
        .args(["validate", "--json"])
        .arg(path)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    (json["valid"].as_bool().unwrap(), json["errors"].to_string())
}

fn assert_every_row_owns_a_cell(path: &Path, texts: &[&str]) -> Shape {
    let xml = section0(path);
    let s = shape(&xml);
    assert_eq!(
        s.row_cnt as usize, s.owned_rows,
        "rowCnt must equal the rows that own a starting cell"
    );
    assert_eq!(s.tr, s.owned_rows);
    for text in texts {
        assert!(
            xml.contains(&format!(">{text}<")),
            "visible cell {text} lost"
        );
    }
    let (valid, errors) = validate(path);
    assert!(valid, "{errors}");
    s
}

#[test]
fn two_rows_spanned_by_every_cell_collapse_to_one_row() {
    let dir = scratch("all-span");
    let path = new_from(
        &dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B"]);
    assert_eq!((s.row_cnt, s.cells), (1, 2));
    assert_eq!(s.spans, vec![(0, 1), (0, 1)]);
}

#[test]
fn covered_middle_row_is_dropped_and_spans_shortened() {
    let dir = scratch("middle");
    let path = new_from(
        &dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>c</td><td>d</td></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B", "c", "d"]);
    assert_eq!((s.row_cnt, s.cells), (2, 4));
    assert_eq!(s.spans, vec![(0, 1), (0, 1), (1, 1), (1, 1)]);
}

#[test]
fn covered_row_inside_a_longer_span_keeps_the_rest_of_the_span() {
    let dir = scratch("long-span");
    let path = new_from(
        &dir,
        "Body.\n\n<table><tr><td rowspan=\"3\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>c</td></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B", "c"]);
    assert_eq!((s.row_cnt, s.cells), (2, 3));
    assert_eq!(s.spans, vec![(0, 2), (0, 1), (1, 1)]);
}

/// Rewrites `Contents/section0.xml` of `src` into `dst` through `edit`, keeping entry order.
fn rewrite_section(src: &Path, dst: &Path, edit: impl Fn(&str) -> String) {
    let mut zin = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
    let mut zout = zip::ZipWriter::new(std::fs::File::create(dst).unwrap());
    for i in 0..zin.len() {
        let mut entry = zin.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Contents/section0.xml" {
            bytes = edit(std::str::from_utf8(&bytes).unwrap()).into_bytes();
        }
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        zout.start_file(name, options).unwrap();
        zout.write_all(&bytes).unwrap();
    }
    zout.finish().unwrap();
}

#[test]
fn validate_reports_row_count_larger_than_owned_rows() {
    let dir = scratch("validate");
    let ordinary = new_from(
        &dir,
        "Body.\n\n<table><tr><td>A</td><td>B</td></tr><tr><td>c</td><td>d</td></tr></table>\n",
        "ordinary.hwpx",
    );
    assert!(validate(&ordinary).0);
    // The shape the pre-#877 writer produced: rowCnt counts a row no cell starts in.
    let gap = dir.join("gap.hwpx");
    rewrite_section(&ordinary, &gap, |xml| {
        xml.replace("rowCnt=\"2\"", "rowCnt=\"3\"")
    });
    let (valid, errors) = validate(&gap);
    assert!(!valid, "covered row not reported");
    assert!(errors.contains("rowCnt 3"), "{errors}");
    // The hand-edited form from the issue: an empty <hp:tr> for the covered row is still refused.
    let empty_tr = dir.join("empty-tr.hwpx");
    rewrite_section(&ordinary, &empty_tr, |xml| {
        xml.replace("rowCnt=\"2\"", "rowCnt=\"3\"")
            .replace("</hp:tbl>", "<hp:tr></hp:tr></hp:tbl>")
    });
    let (valid, errors) = validate(&empty_tr);
    assert!(!valid, "empty row not reported");
    assert!(errors.contains("rowCnt 3"), "{errors}");
}

#[test]
fn ordinary_merged_tables_are_unchanged() {
    let dir = scratch("ordinary");
    let path = new_from(
        &dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td colspan=\"2\">B</td></tr><tr><td>c</td><td>d</td></tr><tr><td colspan=\"3\">e</td></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B", "c", "d", "e"]);
    assert_eq!((s.row_cnt, s.cells), (3, 5));
    assert_eq!(s.spans, vec![(0, 2), (0, 1), (1, 1), (1, 1), (2, 1)]);
}
