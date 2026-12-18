//! #877: an HWPX table with a row in which no cell starts (a row covered completely by
//! row-spanning cells) is refused by Hancom. The writer drops such rows, and `validate` reports the
//! shape in an existing file. Assertions read the package XML only, never rendered output.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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

/// Markdown for a two-row, one-column table (`A` over `B`).
const TWO_ROWS_ONE_COL: &str = "| A |\n|---|\n| B |\n";

/// #877 review: `edit --merge-cells --verify` that leaves a row owning no cell must verify against
/// the collapsed table the writer writes (2.7.0 accepted it; the first #877 head refused it).
#[test]
fn edit_merge_cells_verify_accepts_the_collapsed_row() {
    let scratch_dir = scratch("edit-verify");
    let dir: &Path = &scratch_dir;
    let input = new_from(dir, TWO_ROWS_ONE_COL, "in.hwpx");
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .args(["--merge-cells", "0:0:0:1:0", "--verify"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "edit --merge-cells --verify must accept the collapsed row: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let shape = assert_every_row_owns_a_cell(&out, &["A", "B"]);
    assert_eq!(shape.row_cnt, 1);
}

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

/// #877 review: the MCP `hwp_edit` path verifies the same projection as the CLI.
#[test]
fn mcp_hwp_edit_merge_cells_verify_accepts_the_collapsed_row() {
    let scratch_dir = scratch("mcp");
    let dir: &Path = &scratch_dir;
    let input = new_from(dir, TWO_ROWS_ONE_COL, "in.hwpx");
    let out = dir.join("mcp.hwpx");
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "name":"hwp_edit","arguments":{"input":input,"output":out,
            "merge_cells":[{"table":0,"r1":0,"c1":0,"r2":1,"c2":0}],"verify":true}}});
    let mut child = ahwp()
        .arg("mcp")
        .arg("--root")
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    serde_json::to_writer(&mut stdin, &request).unwrap();
    writeln!(stdin).unwrap();
    drop(stdin);
    let response = child.wait_with_output().unwrap();
    let response: Value = serde_json::from_slice(&response.stdout).unwrap();
    assert_eq!(
        response["result"]["isError"], false,
        "MCP hwp_edit --verify must accept the collapsed row: {response}"
    );
    let shape = assert_every_row_owns_a_cell(&out, &["A", "B"]);
    assert_eq!(shape.row_cnt, 1);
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

/// #877 review: `insert_blocks` into a document that holds a covered-row table (which the HWPX
/// writer collapses) reports table and cell ids a fresh `cat --segments v2` of the saved file
/// publishes. Since #891 a DocumentSpec table cannot itself carry a covered row.
#[test]
fn insert_blocks_report_ids_match_the_saved_file_next_to_a_collapsed_table() {
    let scratch_dir = scratch("insert-ids");
    let dir: &Path = &scratch_dir;
    let input = old_gap(dir, false);
    let para = |text: &str| json!({"type":"paragraph","runs":[{"type":"text","text":text}]});
    let ops = json!([{"op":"insert_blocks","address":{"at":{"section":0,"paragraph":0}},
        "position":"after","blocks":[{"type":"table",
            "columns":[{"width_mm":40},{"width_mm":40}],"rows":[
                {"cells":[{"blocks":[para("x")]},{"blocks":[para("y")]}]},
                {"cells":[{"blocks":[para("z")]},{"blocks":[para("w")]}]}]}]}]);
    let ops_path = dir.join("ops.json");
    std::fs::write(&ops_path, serde_json::to_vec(&ops).unwrap()).unwrap();
    let out = dir.join("out.hwpx");
    let report_path = dir.join("report.json");
    let result = ahwp()
        .arg("edit")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .arg("--ops")
        .arg(&ops_path)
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
    assert_eq!(
        shape(&section0(&out)).row_cnt,
        2,
        "the old table was collapsed"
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

/// #877 review round 2: an unrelated edit with `--verify` on a pre-#877 all-span table. The writer
/// collapses it and falls back to a derived table height; verification must follow both.
#[test]
fn set_meta_verify_accepts_an_old_all_span_table() {
    let scratch_dir = scratch("old-allspan");
    let dir: &Path = &scratch_dir;
    let old = old_allspan(dir);
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&old)
        .arg("-o")
        .arg(&out)
        .args(["--set-meta", "title=probe", "--verify"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "edit --set-meta --verify must accept an old all-span table: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// #877 review round 2: `redact --metadata-only --verify` copies the section bytes, so the
/// covered row stays; verification must not expect the collapse there.
#[test]
fn metadata_only_redaction_verify_accepts_a_copied_covered_row() {
    let scratch_dir = scratch("old-gap-redact");
    let dir: &Path = &scratch_dir;
    let authored = old_gap(dir, true);
    let clean = dir.join("clean.hwpx");
    let result = ahwp()
        .arg("redact")
        .arg(&authored)
        .arg("-o")
        .arg(&clean)
        .args(["--metadata-only", "--verify"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "redact --metadata-only --verify must accept a copied covered row: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        shape(&section0(&clean)).row_cnt,
        3,
        "metadata-only redaction copies the section bytes"
    );
}

/// #877 review round 2: a covered-row table inside verbatim `hp:container` XML is copied, not
/// rewritten, so an unrelated edit with `--verify` must not expect the collapse there.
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

/// #877 review round 3: a redaction hit below a covered row reports the row and cell of the
/// written (collapsed) table, so reading that address back from the output finds the masked cell.
#[test]
fn redact_hit_below_a_covered_row_addresses_the_written_table() {
    let scratch_dir = scratch("redact-row");
    let dir: &Path = &scratch_dir;
    let email = "probe.person@example.com";
    let input = old_gap_with(dir, false, email);
    let out = dir.join("red.hwpx");
    let report_path = dir.join("red.json");
    let result = ahwp()
        .arg("redact")
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .arg("--report")
        .arg(&report_path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
    let hit = report["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit.get("row").is_some())
        .unwrap_or_else(|| panic!("a table cell hit is reported: {report}"));
    let (row, col) = (hit["row"].as_u64().unwrap(), hit["col"].as_u64().unwrap());
    let xml = section0(&out);
    let text = cell_text_at(&xml, row, col);
    assert!(
        text.as_deref()
            .is_some_and(|t| !t.contains(email) && t.ends_with("@example.com")),
        "reported row {row} col {col} must address the masked cell of the written table, found {text:?} (rowCnt {})",
        shape(&xml).row_cnt
    );
}
