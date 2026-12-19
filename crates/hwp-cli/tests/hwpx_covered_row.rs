//! #877: an HWPX table with a row in which no cell starts (a row covered completely by
//! row-spanning cells) is refused by Hancom. The writer drops such rows, and `validate` reports the
//! shape in an existing file. Assertions read the package XML only, never rendered output.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

#[path = "common/fixture_skip.rs"]
mod fixture_skip;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel)
}

fn ahwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.env("LANG", "en_US.UTF-8");
    for key in ["LC_ALL", "LC_MESSAGES", "HWP_LANG"] {
        command.env_remove(key);
    }
    command
}

#[path = "common/temp_path.rs"]
mod temp_path;

/// A fresh directory for one test, created exclusively (`create_dir` fails if it already exists)
/// and removed when the test passes.
fn scratch(name: &str) -> temp_path::TempPath {
    let dir = temp_path::TempPath::new("ahwp-877", name);
    std::fs::create_dir(&dir).unwrap();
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
    let scratch_dir = scratch("all-span");
    let dir: &Path = &scratch_dir;
    let path = new_from(
        dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B"]);
    assert_eq!((s.row_cnt, s.cells), (1, 2));
    assert_eq!(s.spans, vec![(0, 1), (0, 1)]);
}

#[test]
fn covered_middle_row_is_dropped_and_spans_shortened() {
    let scratch_dir = scratch("middle");
    let dir: &Path = &scratch_dir;
    let path = new_from(
        dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>c</td><td>d</td></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B", "c", "d"]);
    assert_eq!((s.row_cnt, s.cells), (2, 4));
    assert_eq!(s.spans, vec![(0, 1), (0, 1), (1, 1), (1, 1)]);
}

#[test]
fn covered_row_inside_a_longer_span_keeps_the_rest_of_the_span() {
    let scratch_dir = scratch("long-span");
    let dir: &Path = &scratch_dir;
    let path = new_from(
        dir,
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
    let scratch_dir = scratch("validate");
    let dir: &Path = &scratch_dir;
    let ordinary = new_from(
        dir,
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
    let scratch_dir = scratch("ordinary");
    let dir: &Path = &scratch_dir;
    let path = new_from(
        dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td colspan=\"2\">B</td></tr><tr><td>c</td><td>d</td></tr><tr><td colspan=\"3\">e</td></tr></table>\n",
        "out.hwpx",
    );
    let s = assert_every_row_owns_a_cell(&path, &["A", "B", "c", "d", "e"]);
    assert_eq!((s.row_cnt, s.cells), (3, 5));
    assert_eq!(s.spans, vec![(0, 2), (0, 1), (1, 1), (1, 1), (2, 1)]);
}

/// Ground truth (#877, local-only gt877 fixtures): Hancom keeps a covered row in its own `.hwp`
/// save; converting that file to HWPX must give the collapsed form Hancom builds natively.
#[test]
fn hancom_saved_hwp_with_a_covered_row_converts_to_the_collapsed_form() {
    let src = fixture("hwp5/gt877-covered-row-hangul-saveas.hwp");
    if fixture_skip::fixture_missing(&src) {
        return;
    }
    let scratch_dir = scratch("gt-convert");
    let dir: &Path = &scratch_dir;
    let out = dir.join("out.hwpx");
    let status = ahwp()
        .arg("convert")
        .arg(&src)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    let xml = section0(&out);
    let s = shape(&xml);
    assert_eq!((s.row_cnt, s.owned_rows, s.tr, s.cells), (2, 2, 2, 4));
    assert_eq!(s.spans, vec![(0, 1), (0, 1), (1, 1), (1, 1)]);
    assert!(validate(&out).0);
}

/// Hancom's own `.hwpx` save of the covered row (`rowCnt="3"`, an empty `<hp:tr/>`) is a file
/// Hancom refuses to read back; validate reports it. Hancom's native collapse stays valid.
#[test]
fn validate_flags_the_hancom_saved_covered_row_and_passes_the_native_collapse() {
    let saved = fixture("hwpx/gt877-covered-row-hangul-saveas.hwpx");
    let native = fixture("hwpx/gt877-covered-row-native-collapse.hwpx");
    let control = fixture("hwpx/gt877-ordinary-merge-hangul-saveas.hwpx");
    if fixture_skip::fixture_missing(&saved)
        || fixture_skip::fixture_missing(&native)
        || fixture_skip::fixture_missing(&control)
    {
        return;
    }
    let (valid, errors) = validate(&saved);
    assert!(!valid, "Hancom-saved covered row not reported");
    assert!(errors.contains("rowCnt 3"), "{errors}");
    for ok in [&native, &control] {
        let (valid, errors) = validate(ok);
        assert!(valid, "{}: {errors}", ok.display());
    }
}

const TWO_ROWS_ONE_COL: &str = "| A |\n|---|\n| B |\n";

fn compose_spec(dir: &Path) -> PathBuf {
    let para = |text: &str| json!({"type":"paragraph","runs":[{"type":"text","text":text}]});
    let spec = json!({"version":"1.0","sections":[{"blocks":[
        para("Before"),
        {"type":"table","columns":[{"width_mm":40},{"width_mm":40}],"rows":[
            {"cells":[{"row_span":2,"blocks":[para("A")]},{"row_span":2,"blocks":[para("B")]}]},
            {"cells":[]},
            {"cells":[{"blocks":[para("c")]},{"blocks":[para("d")]}]}
        ]}
    ]}]});
    let path = dir.join("spec.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&spec).unwrap()).unwrap();
    path
}

/// A DocumentSpec row with no starting cell is refused by spec validation since #891, so compose
/// (the editor's path) never reaches the writer's collapse with one; it must refuse cleanly and
/// write nothing rather than fail verification.
#[test]
fn compose_refuses_a_fully_spanned_row_spec_cleanly() {
    let scratch_dir = scratch("compose");
    let dir: &Path = &scratch_dir;
    let spec = compose_spec(dir);
    let out = dir.join("c.hwpx");
    let result = ahwp()
        .arg("compose")
        .arg(&spec)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "the spec row must be refused");
    assert!(stderr.contains("invalid_table"), "{stderr}");
    assert!(
        !stderr.contains("의미 검증"),
        "refused by the spec, not by verification: {stderr}"
    );
    assert!(!out.exists(), "a refused compose writes nothing");
}

fn segment_ids(path: &Path, kind: &str) -> Vec<String> {
    let out = ahwp()
        .arg("cat")
        .arg(path)
        .args(["--format", "json", "--with-segments", "--segments", "v2"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let envelope: Value = serde_json::from_slice(&out.stdout).unwrap();
    envelope["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["kind"] == kind)
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect()
}

/// Replaces the first `count` occurrences of `from` in `text` (all when `count` is `usize::MAX`).
fn replace_n(text: &str, from: &str, to: &str, count: usize) -> String {
    text.replacen(from, to, count)
}

/// The pre-#877 all-span shape (what 2.7.0 wrote for `allspan.md`): `rowCnt="2"`, both cells
/// `rowSpan="2"`, and a table height of 0 because no single-row cell exists.
fn old_allspan(dir: &Path) -> PathBuf {
    let fresh = new_from(
        dir,
        "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr></table>\n",
        "fresh-allspan.hwpx",
    );
    let old = dir.join("old-allspan.hwpx");
    rewrite_section(&fresh, &old, |xml| {
        let xml = xml
            .replace("rowCnt=\"1\"", "rowCnt=\"2\"")
            .replace("rowSpan=\"1\"", "rowSpan=\"2\"");
        // The table's own `<hp:sz>` is the first one after `<hp:tbl`.
        let at = xml.find("<hp:tbl").unwrap();
        let (head, tail) = xml.split_at(at);
        let size = tail.find("<hp:sz ").unwrap();
        let height = size + tail[size..].find(" height=\"").unwrap() + " height=\"".len();
        let end = height + tail[height..].find('"').unwrap();
        format!("{head}{}0{}", &tail[..height], &tail[end..])
    });
    assert_eq!(
        shape(&section0(&old)).row_cnt,
        2,
        "built the pre-collapse shape"
    );
    old
}

/// The pre-#877 covered-middle-row shape (what 2.7.0 wrote for `gap.md`): `rowCnt="3"`, the first
/// row's cells `rowSpan="2"`, the last row at `rowAddr="2"`.
/// With `author`, the file also carries a custom author (set before the section is rewritten, so
/// the section keeps the old shape).
fn old_gap(dir: &Path, author: bool) -> PathBuf {
    old_gap_with(dir, author, "c")
}

/// [`old_gap`] with `last` as the text of the last row's first cell.
fn old_gap_with(dir: &Path, author: bool, last: &str) -> PathBuf {
    let mut fresh = new_from(
        dir,
        &format!(
            "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>{last}</td><td>d</td></tr></table>\n"
        ),
        "fresh-gap.hwpx",
    );
    if author {
        let authored = dir.join("fresh-gap-author.hwpx");
        let status = ahwp()
            .arg("edit")
            .arg(&fresh)
            .arg("-o")
            .arg(&authored)
            .args(["--set-meta", "author=Probe"])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        fresh = authored;
    }
    let old = dir.join("old-gap.hwpx");
    rewrite_section(&fresh, &old, |xml| {
        replace_n(
            &xml.replace("rowCnt=\"2\"", "rowCnt=\"3\"")
                .replace("rowAddr=\"1\"", "rowAddr=\"2\""),
            "rowSpan=\"1\"",
            "rowSpan=\"2\"",
            2,
        )
    });
    assert_eq!(
        shape(&section0(&old)).row_cnt,
        3,
        "built the pre-collapse shape"
    );
    old
}

/// The text of the cell at (`row`, `col`) in the first table of `xml`, from its `cellAddr`.
fn cell_text_at(xml: &str, row: u64, col: u64) -> Option<String> {
    let addr = format!("<hp:cellAddr colAddr=\"{col}\" rowAddr=\"{row}\"/>");
    xml.split("<hp:tc ").skip(1).find_map(|tc| {
        tc.contains(&addr).then(|| {
            tc.split("<hp:t")
                .skip(1)
                .filter_map(|t| {
                    t.split_once('>')
                        .and_then(|(_, rest)| rest.split("</hp:t>").next())
                })
                .collect::<String>()
        })
    })
}

/// #877 review round 2: a covered-row table inside verbatim `hp:container` XML is copied as bytes,
/// which the issue leaves out of scope (`validate` reports it), so the guard does not refuse an
/// unrelated edit with `--verify` there.
#[test]
fn unrelated_edit_verify_accepts_a_covered_row_in_verbatim_container_xml() {
    let scratch_dir = scratch("container");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, "Anchor paragraph.\n", "fresh.hwpx");
    let input = dir.join("container.hwpx");
    let cell = |row: u32, span: u32, text: &str| {
        format!(
            r#"<hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>{text}</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="{row}"/><hp:cellSpan colSpan="1" rowSpan="{span}"/><hp:cellSz width="1000" height="500"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc>"#
        )
    };
    let container = format!(
        r#"<hp:container id="78" zOrder="3"><hp:sz width="2000" height="1000"/><hp:subList><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:tbl id="9" zOrder="0" pageBreak="NONE" repeatHeader="0" rowCnt="3" colCnt="1" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="1000" height="1000"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:tr>{}</hp:tr><hp:tr></hp:tr><hp:tr>{}</hp:tr></hp:tbl></hp:run></hp:p></hp:subList></hp:container>"#,
        cell(0, 2, "Top"),
        cell(2, 1, "Bottom")
    );
    rewrite_section(&fresh, &input, |xml| {
        xml.replacen("</hp:run>", &format!("{container}</hp:run>"), 1)
    });
    assert!(
        section0(&input).contains("<hp:container"),
        "built the container"
    );
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .args(["--set-meta", "title=probe", "--verify"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "an unrelated edit --verify must accept a copied covered row in container XML: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    // `validate` reports it with the rebuild advice only: convert cannot reach captured XML.
    let (valid, errors) = validate(&input);
    assert!(!valid, "validate reports the container table: {errors}");
    assert!(
        errors.contains("hp:container")
            && errors.contains("그대로 복사")
            && !errors.contains("ahwp convert")
            && !errors.contains("rowCnt 밖에서"),
        "a table in captured XML gets the container reason, not convert or the grid reason: {errors}"
    );
}

/// The repair: after `ahwp convert`, the same commands succeed with `--verify`, and every reported
/// row, cell address and id matches a fresh read of the saved file.
#[test]
fn after_convert_edit_and_redact_verify_and_report_the_written_table() {
    let scratch_dir = scratch("after-convert");
    let dir: &Path = &scratch_dir;
    let email = "probe.person@example.com";
    let old = old_gap_with(dir, false, email);
    let repaired = dir.join("repaired.hwpx");
    let result = ahwp()
        .arg("convert")
        .arg(&old)
        .arg("-o")
        .arg(&repaired)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(validate(&repaired).0, "convert repairs the table");
    assert_eq!(shape(&section0(&repaired)).row_cnt, 2);

    // edit --ops --verify: every reported id is published by a fresh `cat --segments v2`.
    let ops = insert_table_ops(dir);
    let out = dir.join("edited.hwpx");
    let report_path = dir.join("report.json");
    let result = ahwp()
        .arg("edit")
        .arg(&repaired)
        .arg("-o")
        .arg(&out)
        .arg("--ops")
        .arg(&ops)
        .arg("--report")
        .arg(&report_path)
        .arg("--verify")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
    let reported: Vec<String> = report["ops"][0]["changed"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|pair| pair["after"].as_str().map(str::to_owned))
        .collect();
    let saved: Vec<String> = ["para", "run", "table", "cell"]
        .iter()
        .flat_map(|kind| segment_ids(&out, kind))
        .collect();
    assert!(!reported.is_empty());
    for id in &reported {
        assert!(
            saved.contains(id),
            "reported id {id} is not in the saved file: {saved:?}"
        );
    }

    // redact --verify: the hit's row and cell address the masked cell of the saved file.
    let red = dir.join("red.hwpx");
    let red_report = dir.join("red.json");
    let result = ahwp()
        .arg("redact")
        .arg(&repaired)
        .arg("-o")
        .arg(&red)
        .arg("--report")
        .arg(&red_report)
        .arg("--verify")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&std::fs::read(&red_report).unwrap()).unwrap();
    let hit = report["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit.get("row").is_some())
        .unwrap_or_else(|| panic!("a table cell hit is reported: {report}"));
    let (row, col) = (hit["row"].as_u64().unwrap(), hit["col"].as_u64().unwrap());
    let text = cell_text_at(&section0(&red), row, col);
    assert!(
        text.as_deref()
            .is_some_and(|t| !t.contains(email) && t.ends_with("@example.com")),
        "reported row {row} col {col} must address the masked cell, found {text:?}"
    );
}

/// `validate` gives a grid `convert` leaves alone (a cell starting at or beyond `rowCnt`) the
/// rebuild advice, not the convert repair.
#[test]
fn validate_gives_rebuild_advice_for_a_grid_convert_leaves_alone() {
    let scratch_dir = scratch("stray");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, TWO_ROWS_ONE_COL, "fresh.hwpx");
    let stray = dir.join("stray.hwpx");
    rewrite_section(&fresh, &stray, |xml| {
        xml.replace("rowAddr=\"1\"", "rowAddr=\"5\"")
    });
    let (valid, errors) = validate(&stray);
    assert!(!valid, "validate reports the stray cell");
    assert!(
        !errors.contains("ahwp convert") && errors.contains("원본에서 다시 만들어"),
        "validate gives the rebuild advice, not convert, for a grid convert leaves alone: {errors}"
    );
}

/// #877 split scope: only creation, conversion and `validate` change. Other commands write a
/// covered-row input as on main (no refusal, the table kept as it is); issue #904 decides them.
#[test]
fn other_commands_write_a_covered_row_input_as_on_main() {
    let scratch_dir = scratch("as-on-main");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "{{name}}");
    let runs: [(&str, Vec<&str>); 3] = [
        ("edited.hwpx", vec!["edit", "--set-meta", "title=probe"]),
        ("filled.hwpx", vec!["fill", "--set", "name=Kim"]),
        ("redacted.hwpx", vec!["redact"]),
    ];
    for (name, args) in runs {
        let out = dir.join(name);
        let result = ahwp()
            .arg(args[0])
            .arg(&gap)
            .arg("-o")
            .arg(&out)
            .args(&args[1..])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{} writes as on main: {}",
            args[0],
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            shape(&section0(&out)).row_cnt,
            3,
            "{} keeps the table as it is",
            args[0]
        );
    }
}

/// `convert` says that it dropped a row and renumbered the rows below, so row-addressed work
/// reads its addresses again.
#[test]
fn convert_reports_the_renumbered_rows() {
    let scratch_dir = scratch("convert-note");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let out = dir.join("repaired.hwpx");
    let result = ahwp()
        .arg("convert")
        .arg(&gap)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    assert!(
        stderr.contains("행 번호를 당겼습니다"),
        "convert says the rows were renumbered: {stderr}"
    );
    // The 2.7.0 all-span table (stored height 0) converts through the height fallback (convert
    // verifies its HWPX output), and the result validates.
    let allspan = old_allspan(dir);
    let all_out = dir.join("allspan-out.hwpx");
    let result = ahwp()
        .arg("convert")
        .arg(&allspan)
        .arg("-o")
        .arg(&all_out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        validate(&all_out).0,
        "the converted all-span table validates"
    );
    // A table with no such row gets no note.
    let plain = new_from(dir, TWO_ROWS_ONE_COL, "plain.hwpx");
    let result = ahwp()
        .arg("convert")
        .arg(&plain)
        .arg("-o")
        .arg(dir.join("plain-out.hwpx"))
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&result.stderr).contains("행 번호를 당겼습니다"),
        "no note without a dropped row"
    );
}

/// `validate` locates a nested table by its owning body paragraph and a content-free path, so two
/// covered-row tables in different cells of one table get different locations.
#[test]
fn validate_locates_nested_tables_by_their_body_paragraph() {
    let scratch_dir = scratch("nested");
    let dir: &Path = &scratch_dir;
    let inner = |a: &str, b: &str| {
        format!(
            "<table><tr><td rowspan=\"2\">{a}</td><td rowspan=\"2\">{b}</td></tr><tr></tr><tr><td>c</td><td>d</td></tr></table>"
        )
    };
    let fresh = new_from(
        dir,
        &format!(
            "Body.\n\n<table><tr><td>{}</td><td>{}</td></tr></table>\n",
            inner("A", "B"),
            inner("E", "F")
        ),
        "fresh-nested.hwpx",
    );
    let nested = dir.join("nested.hwpx");
    rewrite_section(&fresh, &nested, |xml| {
        let mut parts = xml.split("<hp:tbl ");
        let mut out = parts.next().unwrap().to_string();
        for part in parts {
            let part = part
                .replace("rowCnt=\"2\"", "rowCnt=\"3\"")
                .replace("rowAddr=\"1\"", "rowAddr=\"2\"")
                .replacen("rowSpan=\"1\"", "rowSpan=\"2\"", 2);
            out.push_str("<hp:tbl ");
            out.push_str(&part);
        }
        out
    });
    let (valid, errors) = validate(&nested);
    assert!(!valid, "{errors}");
    let errors: Vec<String> = serde_json::from_str(&errors).unwrap();
    let locations: Vec<&str> = errors
        .iter()
        .filter_map(|error| error.split(" 표: ").next())
        .collect();
    assert_eq!(locations.len(), 2, "{errors:?}");
    assert_ne!(
        locations[0], locations[1],
        "distinct locations: {locations:?}"
    );
    for location in &locations {
        assert!(
            location.starts_with("구역 0 문단 1 > 개체 0 셀(행 0, 열 "),
            "located from the owning body paragraph 1: {location}"
        );
    }
}

fn insert_table_ops(dir: &Path) -> PathBuf {
    let para = |text: &str| json!({"type":"paragraph","runs":[{"type":"text","text":text}]});
    let ops = json!([{"op":"insert_blocks","address":{"at":{"section":0,"paragraph":0}},
        "position":"after","blocks":[{"type":"table",
            "columns":[{"width_mm":40},{"width_mm":40}],"rows":[
                {"cells":[{"blocks":[para("x")]},{"blocks":[para("y")]}]},
                {"cells":[{"blocks":[para("z")]},{"blocks":[para("w")]}]}]}]}]);
    let path = dir.join("ops.json");
    std::fs::write(&path, serde_json::to_vec(&ops).unwrap()).unwrap();
    path
}

/// A formula field addresses cells by row, so renumbering the rows of its table would point it at
/// other cells. `convert` (from `.hwp` and from `.hwpx`) refuses such a table before writing
/// anything; `convert` to `.hwp` keeps the row and still writes it.
#[test]
fn convert_refuses_a_covered_row_table_holding_a_formula() {
    let scratch_dir = scratch("convert-formula");
    let dir: &Path = &scratch_dir;
    let src = gap_formula(dir);
    // The `.hwp` form keeps the row, so this conversion still succeeds.
    let hwp = dir.join("gap-formula.hwp");
    let result = ahwp()
        .arg("convert")
        .arg(&src)
        .arg("-o")
        .arg(&hwp)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for (input, name) in [(&hwp, "from-hwp.hwpx"), (&src, "from-hwpx.hwpx")] {
        let out = dir.join(name);
        let result = ahwp()
            .arg("convert")
            .arg(input)
            .arg("-o")
            .arg(&out)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success(),
            "convert {} refuses the formula table: {stderr}",
            input.display()
        );
        assert!(
            stderr.contains("계산식") && stderr.contains("구역 0 문단 1"),
            "names the cause and the table: {stderr}"
        );
        assert!(
            stderr.contains("<사본>.hwp"),
            "gives the .hwp route Hancom can open: {stderr}"
        );
        assert!(!out.exists(), "nothing is written: {}", out.display());
    }
}

/// [`old_gap`] with `=SUM(A3,B3)` in the last row's first cell: a covered-row `.hwpx` whose table
/// holds a formula field.
fn gap_formula(dir: &Path) -> PathBuf {
    let gap = old_gap_with(dir, false, "FMLCELL");
    let src = dir.join("gap-formula.hwpx");
    rewrite_section(&gap, &src, |xml| {
        xml.replacen(
            r#"<hp:t xml:space="preserve">FMLCELL</hp:t>"#,
            r#"<hp:ctrl><hp:fieldBegin id="7" type="FORMULA" name="" editable="1" dirty="0" zorder="-1" fieldid="7" metaTag=""><hp:parameters cnt="1" name=""><hp:stringParam name="Command">=SUM(A3,B3)</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t xml:space="preserve">FMLCELL</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="7" fieldid="7"/></hp:ctrl>"#,
            1,
        )
    });
    assert!(
        section0(&src).contains("type=\"FORMULA\""),
        "built the input"
    );
    src
}

/// `validate` does not offer `convert` (which refuses) for a covered-row table holding a formula;
/// it gives the `.hwp` route.
#[test]
fn validate_gives_the_hwp_route_for_a_formula_table() {
    let scratch_dir = scratch("validate-formula");
    let dir: &Path = &scratch_dir;
    let src = gap_formula(dir);
    let (ok, report) = validate(&src);
    assert!(!ok, "the covered row is reported: {report}");
    assert!(
        !report.contains("<출력>.hwpx"),
        "convert is not named as the repair: {report}"
    );
    assert!(
        report.contains("<사본>.hwp"),
        "gives the .hwp route: {report}"
    );
}

/// Batch `convert --to hwpx` checks every input before writing: a formula table in the second
/// input leaves the first input's existing output untouched.
#[test]
fn batch_convert_refuses_a_formula_table_before_writing_any_output() {
    let scratch_dir = scratch("batch-formula");
    let dir: &Path = &scratch_dir;
    let plain = new_from(dir, TWO_ROWS_ONE_COL, "plain.hwpx");
    let src = gap_formula(dir);
    let out = dir.join("out");
    std::fs::create_dir(&out).unwrap();
    let existing = out.join("plain.hwpx");
    std::fs::write(&existing, b"existing output").unwrap();
    let result = ahwp()
        .arg("convert")
        .arg(&plain)
        .arg(&src)
        .args(["--to", "hwpx", "--out-dir"])
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(
        std::fs::read(&existing).unwrap(),
        b"existing output",
        "the first member's existing output is unchanged: {stderr}"
    );
    assert!(!result.status.success(), "the batch refuses: {stderr}");
    assert!(
        stderr.contains("gap-formula.hwpx") && stderr.contains("계산식"),
        "names the failing input: {stderr}"
    );
    assert!(!out.join("gap-formula.hwpx").exists());
}

/// `convert` refuses the whole document when any covered-row table holds a formula, so `validate`
/// names convert for no table of that document, whichever order the tables come in: the plain
/// table is pointed at the formula table and the `.hwp` route.
#[test]
fn validate_names_no_convert_repair_when_another_table_holds_a_formula() {
    let scratch_dir = scratch("validate-two-tables");
    let dir: &Path = &scratch_dir;
    let gap = |first: &str| {
        format!(
            "<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>{first}</td><td>d</td></tr></table>\n"
        )
    };
    for (name, formula_first) in [("formula-first.hwpx", true), ("formula-second.hwpx", false)] {
        let (one, two) = if formula_first {
            (gap("FMLCELL"), gap("c"))
        } else {
            (gap("c"), gap("FMLCELL"))
        };
        let fresh = new_from(
            dir,
            &format!("Body.\n\n{one}\nMiddle.\n\n{two}"),
            "fresh-two.hwpx",
        );
        let src = dir.join(name);
        rewrite_section(&fresh, &src, |xml| {
            let mut parts = xml.split("<hp:tbl ");
            let mut out = parts.next().unwrap().to_string();
            for part in parts {
                let part = part
                    .replace("rowCnt=\"2\"", "rowCnt=\"3\"")
                    .replace("rowAddr=\"1\"", "rowAddr=\"2\"")
                    .replacen("rowSpan=\"1\"", "rowSpan=\"2\"", 2);
                out.push_str("<hp:tbl ");
                out.push_str(&part);
            }
            out.replacen(
                r#"<hp:t xml:space="preserve">FMLCELL</hp:t>"#,
                r#"<hp:ctrl><hp:fieldBegin id="7" type="FORMULA" name="" editable="1" dirty="0" zorder="-1" fieldid="7" metaTag=""><hp:parameters cnt="1" name=""><hp:stringParam name="Command">=SUM(A3,B3)</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t xml:space="preserve">FMLCELL</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="7" fieldid="7"/></hp:ctrl>"#,
                1,
            )
        });
        let (valid, errors) = validate(&src);
        assert!(!valid, "{name}: {errors}");
        let errors: Vec<String> = serde_json::from_str(&errors).unwrap();
        assert_eq!(
            errors.len(),
            2,
            "{name}: both tables are reported: {errors:?}"
        );
        for error in &errors {
            assert!(
                !error.contains("<출력>.hwpx"),
                "{name}: convert is not named as the repair: {error}"
            );
            assert!(
                error.contains("<사본>.hwp"),
                "{name}: gives the .hwp route: {error}"
            );
        }
    }
}
