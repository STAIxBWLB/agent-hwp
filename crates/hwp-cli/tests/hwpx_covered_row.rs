//! #877: an HWPX table with a row in which no cell starts (a row covered completely by
//! row-spanning cells) is refused by Hancom. The writer drops such rows, and `validate` reports the
//! shape in an existing file. Assertions read the package XML only, never rendered output.

#[path = "common/covered_row_input.rs"]
mod covered_row_input;
use covered_row_input::*;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

#[path = "common/fixture_skip.rs"]
mod fixture_skip;

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel)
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
            && !errors.contains("`convert`")
            && !errors.contains("rowCnt 밖에서"),
        "a table in captured XML gets the container reason, not convert or the grid reason: {errors}"
    );
}

/// Runs `ahwp` with `args` and asserts the #877 guard refused: non-zero exit, the repair named,
/// keyed on the input, and no file at `out`.
fn assert_refused(args: &[&std::ffi::OsStr], out: &Path, what: &str) {
    assert_refused_with(args, out, what, &["행 번호를 당기므로", "discovery"]);
}

/// [`assert_refused`] with the advice this operation gets about its addresses.
fn assert_refused_with(args: &[&std::ffi::OsStr], out: &Path, what: &str, advice: &[&str]) {
    let result = ahwp().args(args).output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success(),
        "{what} must refuse a covered-row table: {stderr}"
    );
    assert!(
        (stderr.contains("`convert`") || stderr.contains("`new --from`"))
            && stderr.contains("rowCnt"),
        "{what}: the refusal names the table and the repair: {stderr}"
    );
    assert!(
        stderr.contains("입력의 표에"),
        "{what}: the refusal keys on the input, before any work: {stderr}"
    );
    assert!(
        advice.iter().all(|part| stderr.contains(part)),
        "{what}: the refusal says to read addresses again ({advice:?}): {stderr}"
    );
    assert!(!out.exists(), "{what}: no output is published");
}

fn os(items: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<std::ffi::OsString> {
    items.iter().map(|item| item.as_ref().to_owned()).collect()
}

fn refs(items: &[std::ffi::OsString]) -> Vec<&std::ffi::OsStr> {
    items.iter().map(|item| item.as_os_str()).collect()
}

/// #877 scope decision: `edit` (flags) refuses to write `.hwpx` from an input that holds a
/// covered-row table, with `--verify` or without.
#[test]
fn edit_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-edit");
    let dir: &Path = &scratch_dir;
    let old = old_allspan(dir);
    let out = dir.join("out.hwpx");
    let args = os(&[
        &"edit",
        &old,
        &"-o",
        &out,
        &"--set-meta",
        &"title=probe",
        &"--verify",
    ]);
    assert_refused(&refs(&args), &out, "edit --set-meta --verify");
}

/// `edit` that itself leaves a row with no starting cell (merging a whole column) is refused by the
/// output guard with its own advice (change the merge or write `.hwp`), never the `convert` advice,
/// which cannot repair a gap the operation creates. The advice works: the same merge to `.hwp`
/// succeeds.
#[test]
fn edit_refuses_a_merge_that_leaves_a_covered_row() {
    let scratch_dir = scratch("guard-merge");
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
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success(),
        "the merge must be refused: {stderr}"
    );
    assert!(
        !stderr.contains("`convert`"),
        "no convert advice for a gap the edit creates: {stderr}"
    );
    assert!(
        stderr.contains(".hwp로"),
        "the advice names the .hwp output: {stderr}"
    );
    assert!(!out.exists());
    let hwp = dir.join("out.hwp");
    let result = ahwp()
        .arg("edit")
        .arg(&input)
        .arg("-o")
        .arg(&hwp)
        .args(["--merge-cells", "0:0:0:1:0", "--verify"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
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

/// `edit --ops` refuses as well, and publishes no report.
#[test]
fn edit_ops_refuses_a_covered_row_input_with_a_refused_report() {
    let scratch_dir = scratch("guard-ops");
    let dir: &Path = &scratch_dir;
    let old = old_gap(dir, false);
    let ops = insert_table_ops(dir);
    let out = dir.join("out.hwpx");
    let report = dir.join("report.json");
    let args = os(&[
        &"edit",
        &old,
        &"-o",
        &out,
        &"--ops",
        &ops,
        &"--report",
        &report,
    ]);
    assert_refused(&refs(&args), &out, "edit --ops");
    // `edit --report` writes its refused-run report by contract (agent-conventions, "Classify a
    // refused edit"): it must carry the refusal and apply nothing.
    let value: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    assert!(
        value["refusal"].is_object(),
        "the edit report records the refusal: {value}"
    );
    assert!(
        value["ops"]
            .as_array()
            .is_none_or(|ops| ops.iter().all(|op| op["status"] != "applied")),
        "the refused edit applies nothing: {value}"
    );
}

/// `redact` refuses in content mode and in metadata-only mode.
#[test]
fn redact_refuses_a_covered_row_input_in_both_modes() {
    let scratch_dir = scratch("guard-redact");
    let dir: &Path = &scratch_dir;
    let old = old_gap_with(dir, true, "probe.person@example.com");
    let out = dir.join("red.hwpx");
    let args = os(&[&"redact", &old, &"-o", &out]);
    assert_refused(&refs(&args), &out, "redact");
    let args = os(&[
        &"redact",
        &old,
        &"-o",
        &out,
        &"--metadata-only",
        &"--verify",
    ]);
    assert_refused(&refs(&args), &out, "redact --metadata-only");
}

/// `fill` (byte-level placeholder patch) refuses.
#[test]
fn fill_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-fill");
    let dir: &Path = &scratch_dir;
    let old = old_gap_with(dir, false, "{{name}}");
    let out = dir.join("filled.hwpx");
    let args = os(&[&"fill", &old, &"-o", &out, &"--set", &"name=Kim"]);
    assert_refused(&refs(&args), &out, "fill");
}

/// `paper anonymize` refuses.
#[test]
fn paper_anonymize_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-paper");
    let dir: &Path = &scratch_dir;
    let old = old_gap_with(dir, false, "Hong Gildong");
    let out = dir.join("anon.hwpx");
    let args = os(&[
        &"paper",
        &"anonymize",
        &old,
        &"--names",
        &"Hong Gildong",
        &"-o",
        &out,
    ]);
    assert_refused(&refs(&args), &out, "paper anonymize");
}

/// MCP `hwp_edit` and `hwp_redact` refuse through the same guard.
#[test]
fn mcp_edit_and_redact_refuse_a_covered_row_input() {
    let scratch_dir = scratch("guard-mcp");
    let dir: &Path = &scratch_dir;
    let old = old_gap_with(dir, false, "probe.person@example.com");
    let out = dir.join("mcp-edit.hwpx");
    let response = mcp_call(
        dir,
        "hwp_edit",
        json!({"input":old,"output":out,"set_meta":[{"key":"title","value":"probe"}],"verify":true}),
    );
    assert_eq!(response["result"]["isError"], true, "hwp_edit: {response}");
    assert!(response.to_string().contains("`hwp_convert`"), "{response}");
    assert!(!out.exists(), "hwp_edit publishes nothing");
    let out = dir.join("mcp-red.hwpx");
    let response = mcp_call(dir, "hwp_redact", json!({"input":old,"output":out}));
    assert_eq!(
        response["result"]["isError"], true,
        "hwp_redact: {response}"
    );
    assert!(response.to_string().contains("`hwp_convert`"), "{response}");
    assert!(!out.exists(), "hwp_redact publishes nothing");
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

/// The guard refuses exactly what `convert` repairs: a grid the projection leaves alone (a cell
/// starting at or beyond `rowCnt`) is not refused by the #877 guards and stays a `validate`
/// finding; commands that validate before publishing (fill) refuse it through that check.
#[test]
fn guard_leaves_a_grid_the_projection_does_not_change() {
    let scratch_dir = scratch("guard-stray");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, TWO_ROWS_ONE_COL, "fresh.hwpx");
    let stray = dir.join("stray.hwpx");
    rewrite_section(&fresh, &stray, |xml| {
        xml.replace("rowAddr=\"1\"", "rowAddr=\"5\"")
    });
    let (valid, errors) = validate(&stray);
    assert!(!valid, "validate reports the stray cell");
    assert!(
        !errors.contains("`convert`") && errors.contains("원본에서 다시 만들어"),
        "validate gives the rebuild advice, not convert, for a grid convert leaves alone: {errors}"
    );
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&stray)
        .arg("-o")
        .arg(&out)
        .args(["--set-meta", "title=probe"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !stderr.contains("`convert`"),
        "no convert hint for a grid convert cannot fix: {stderr}"
    );
    assert!(result.status.success(), "{stderr}");
    // The guard acts only on what `convert` repairs, so `fill --allow-partial` (the package
    // placeholder path, which runs no `validate`) writes such a grid with an unmatched-placeholder
    // warning and no convert hint; `validate` keeps reporting the stray cell (#904).
    let out = dir.join("filled.hwpx");
    let result = ahwp()
        .arg("fill")
        .arg(&stray)
        .arg("-o")
        .arg(&out)
        .args(["--set", "unrelated=x", "--allow-partial"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !stderr.contains("`convert`") && !stderr.contains("입력의 표에"),
        "fill gives no convert hint for a grid convert cannot fix: {stderr}"
    );
    assert!(result.status.success(), "{stderr}");
    assert!(
        stderr.contains("unrelated"),
        "the unmatched placeholder is reported: {stderr}"
    );
    let (valid, errors) = validate(&out);
    assert!(
        !valid && errors.contains("원본에서 다시 만들어"),
        "the written grid still gets the rebuild advice: {errors}"
    );
}

/// #877 round 5 (A, B): an input that holds a covered row is refused even when the edit fills the
/// gap before staging (`--split-cell`), with the repair, with or without `--verify`.
#[test]
fn split_cell_on_a_covered_row_input_is_refused_at_the_input() {
    let scratch_dir = scratch("guard-split-cell");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let advice = ["셀 주소를 다시 읽고", "이미 나눈 셀"];
    let out = dir.join("out.hwpx");
    let args = os(&[&"edit", &gap, &"-o", &out, &"--split-cell", &"0:0:0"]);
    assert_refused_with(&refs(&args), &out, "edit --split-cell (gap)", &advice);
    let all = old_allspan(dir);
    let args = os(&[
        &"edit",
        &all,
        &"-o",
        &out,
        &"--split-cell",
        &"0:0:0",
        &"--verify",
    ]);
    assert_refused_with(
        &refs(&args),
        &out,
        "edit --split-cell --verify (all-span)",
        &advice,
    );
}

/// #877 round 5 (D): `fill` from an `.hwp` that holds a covered row to `.hwpx` is refused, with
/// zero matches (the unchanged-publish path) and with matching data alike; it does not normalise.
#[test]
fn cross_format_fill_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-fill-cross");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "{{name}}");
    let hwp = dir.join("gap.hwp");
    let result = ahwp()
        .arg("convert")
        .arg(&gap)
        .arg("-o")
        .arg(&hwp)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let data = dir.join("empty.json");
    std::fs::write(
        &data,
        r#"{"tables":[{"table":0,"start_row":1,"rows":[]}],"fields":{"unrelated":"x"}}"#,
    )
    .unwrap();
    let out = dir.join("out.hwpx");
    let args = os(&[
        &"fill",
        &hwp,
        &"-o",
        &out,
        &"--data",
        &data,
        &"--allow-partial",
    ]);
    assert_refused(&refs(&args), &out, "fill .hwp -> .hwpx with zero matches");
    let matching = dir.join("matching.json");
    std::fs::write(
        &matching,
        r#"{"tables":[{"table":0,"start_row":1,"rows":[]}],"fields":{"name":"Kim"}}"#,
    )
    .unwrap();
    let args = os(&[&"fill", &hwp, &"-o", &out, &"--data", &matching]);
    assert_refused(&refs(&args), &out, "fill .hwp -> .hwpx with matching data");
}

/// `merge` writes `.hwpx` from existing documents and refuses such an input. (`split` stages its
/// fragments with the input named, so `StagedOutput::new` runs the same guard; a synthetic input
/// has no stored line layout, which `split --pages` needs, so it has no CLI test here.)
#[test]
fn merge_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-split-merge");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let other = new_from(dir, "Other.\n", "other.hwpx");
    let out = dir.join("merged.hwpx");
    let args = os(&[&"merge", &other, &gap, &"-o", &out]);
    assert_refused(&refs(&args), &out, "merge");
}

/// Form bindings refuse such an input before any receipt is staged.
#[test]
fn form_bindings_refuse_a_covered_row_input_without_a_receipt() {
    let scratch_dir = scratch("guard-bindings");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "{{ allocation }}");
    let discovery = ahwp()
        .args(["slots", "--json", "--forms", "--occurrences"])
        .arg(&gap)
        .output()
        .unwrap();
    assert!(
        discovery.status.success(),
        "{}",
        String::from_utf8_lossy(&discovery.stderr)
    );
    let catalogue: Value = serde_json::from_slice(&discovery.stdout).unwrap();
    let targets: Vec<Value> = catalogue["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "placeholder")
        .map(|item| json!({"occurrence_id":item["id"],"copies":[0],"max_chars":100,"allow_reflow":true}))
        .collect();
    assert!(
        !targets.is_empty(),
        "the placeholder is discovered: {catalogue}"
    );
    let receipt = dir.join("receipt.json");
    let op = json!([{"op":"apply_form_bindings","plan":{
        "version":1,"source_sha256":catalogue["source_sha256"],"structural_sha256":catalogue["structural_sha256"],
        "bindings":[{"key":"allocation","targets":targets}],"repeats":[],"constraints":[]},
        "values":{"allocation":"Value"},"receipt":receipt,"preview":dir.join("preview.json")}]);
    let ops = dir.join("ops.json");
    std::fs::write(&ops, serde_json::to_vec(&op).unwrap()).unwrap();
    let out = dir.join("bound.hwpx");
    let args = os(&[&"edit", &gap, &"--ops", &ops, &"-o", &out, &"--verify"]);
    assert_refused(&refs(&args), &out, "apply_form_bindings");
    assert!(!receipt.exists(), "no receipt is published");
}

/// `template` (both reference modes, normal and dry run) and MCP `hwp_template` refuse such a
/// reference inside the `template_spec` envelope, naming the table and the repair.
#[test]
fn template_refuses_a_covered_row_reference_in_its_envelope() {
    for mode in ["reference_hwpx", "reference_regenerate"] {
        let scratch_dir = scratch(&format!("guard-template-{mode}"));
        let dir: &Path = &scratch_dir;
        let (template, data) = template_reference(dir, mode);
        let out = dir.join("out.hwpx");
        for dry in [false, true] {
            let mut command = ahwp();
            command
                .arg("template")
                .arg(&template)
                .arg("--data")
                .arg(&data)
                .arg("-o")
                .arg(&out);
            if dry {
                command.arg("--dry-run");
            }
            let result = command.output().unwrap();
            let all = format!(
                "{}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(!result.status.success(), "{mode} dry={dry}: {all}");
            assert!(
                all.contains("covered_row_table"),
                "{mode} dry={dry}: typed code: {all}"
            );
            assert!(
                all.contains("`convert`") && all.contains("section 0"),
                "{mode} dry={dry}: {all}"
            );
            assert!(
                !all.contains("Probe") && !all.contains("기관명"),
                "{mode} dry={dry}: content-free: {all}"
            );
            // #904: the issue pointer resolves in the supplied spec (`/source/path`).
            assert!(
                all.contains("/source/path") && !all.contains("/source/reference"),
                "{mode} dry={dry}: the pointer names /source/path: {all}"
            );
            assert!(!out.exists());
        }
        let response = mcp_call(
            dir,
            "hwp_template",
            json!({"template_path":template,"data_path":data,"output":out}),
        );
        let text = response.to_string();
        assert_eq!(response["result"]["isError"], true, "{mode}: {response}");
        assert!(
            text.contains("covered_row_table") && text.contains("`hwp_convert`"),
            "{mode}: {text}"
        );
        assert!(!out.exists());
    }
}

/// Requests that address a cell by row are refused before the address resolves: on the 2.7.0 gap
/// table row 1 has no starting cell, so without the preflight they failed as a missing cell
/// without the repair.
#[test]
fn row_addressed_requests_are_refused_before_the_address_resolves() {
    let scratch_dir = scratch("guard-preflight");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let out = dir.join("cell.hwpx");
    let args = os(&[&"edit", &gap, &"-o", &out, &"--set-cell", &"0:1:0=X"]);
    assert_refused(&refs(&args), &out, "edit --set-cell on the covered row");
    let data = dir.join("rows.json");
    std::fs::write(&data, r#"{"tables":[{"table":0,"rows":[["X","Y"]]}]}"#).unwrap();
    let out = dir.join("filled.hwpx");
    let args = os(&[&"fill", &gap, &"-o", &out, &"--data", &data]);
    assert_refused(
        &refs(&args),
        &out,
        "fill with one data row at the default start_row",
    );
}

/// A refusal leaves existing report and ledger files as they were (redact `--report`, split
/// `--loss-report`).
#[test]
fn refusal_leaves_existing_reports_untouched() {
    let scratch_dir = scratch("guard-reports");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "probe.person@example.com");
    let before = b"previous report bytes".to_vec();

    let report = dir.join("redact-report.json");
    std::fs::write(&report, &before).unwrap();
    let out = dir.join("red.hwpx");
    let args = os(&[&"redact", &gap, &"-o", &out, &"--report", &report]);
    assert_refused(&refs(&args), &out, "redact --report");
    assert_eq!(
        std::fs::read(&report).unwrap(),
        before,
        "redact leaves an existing report as it was"
    );

    let ledger = dir.join("loss.json");
    std::fs::write(&ledger, &before).unwrap();
    let parts = dir.join("parts");
    let result = ahwp()
        .arg("split")
        .arg(&gap)
        .arg("--out-dir")
        .arg(&parts)
        .arg("--loss-report")
        .arg(&ledger)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("입력의 표에"),
        "split refuses at the input: {stderr}"
    );
    assert_eq!(
        std::fs::read(&ledger).unwrap(),
        before,
        "split leaves an existing ledger as it was"
    );
    let published = std::fs::read_dir(&parts).map_or(0, |entries| entries.count());
    assert_eq!(published, 0, "split publishes no fragment");
}

/// `paper anonymize --map` checks the original: deleting the mapped author paragraph that hosts
/// the only covered-row table must not let the scrubbed copy publish over an existing file.
#[test]
fn paper_anonymize_map_checks_the_original_before_scrub() {
    let scratch_dir = scratch("guard-paper-map");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "Hong Gildong");
    let map = dir.join("map.json");
    let inspect = ahwp()
        .args(["paper", "inspect"])
        .arg(&gap)
        .arg("-o")
        .arg(&map)
        .output()
        .unwrap();
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let mut value: Value = serde_json::from_slice(&std::fs::read(&map).unwrap()).unwrap();
    // The table host is the second `바탕글` paragraph; the first carries the section definition
    // and stays, so scrub deletes the host (and the table) and leaves an ordinary paragraph.
    let normal = value["unmapped"]
        .as_array()
        .unwrap()
        .iter()
        .find(|style| style["id"] == 0)
        .cloned()
        .unwrap();
    value["unmapped"] = json!([]);
    value["roles"] = json!({"author":{"style":normal,"confidence":"high","evidence":"reviewed"}});
    std::fs::write(&map, serde_json::to_vec(&value).unwrap()).unwrap();
    // The writer keeps the input format, so an extensionless name is still an HWPX write.
    for name in ["anon.hwpx", "review"] {
        let out = dir.join(name);
        let before = b"existing destination".to_vec();
        std::fs::write(&out, &before).unwrap();
        let result = ahwp()
            .args(["paper", "anonymize"])
            .arg(&gap)
            .arg("--map")
            .arg(&map)
            .args(["--names", "Hong Gildong", "-o"])
            .arg(&out)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && stderr.contains("입력의 표에"),
            "paper anonymize --map -o {name} refuses on the original: {stderr}"
        );
        assert_eq!(
            std::fs::read(&out).unwrap(),
            before,
            "-o {name}: the existing destination is left as it was"
        );
    }
}

/// The source check uses the format the writer actually writes, not the output suffix: an HWP5
/// document named `.hwpx` splits into HWP5 fragments (the row stays, Hancom opens it) and its
/// ledger is written.
#[test]
fn split_keys_on_the_written_format_not_the_suffix() {
    let scratch_dir = scratch("guard-split-suffix");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let hwp = dir.join("gap.hwp");
    let converted = ahwp()
        .arg("convert")
        .arg(&gap)
        .arg("-o")
        .arg(&hwp)
        .output()
        .unwrap();
    assert!(converted.status.success(), "{converted:?}");
    let disguised = dir.join("disguised.hwpx");
    std::fs::copy(&hwp, &disguised).unwrap();
    let parts = dir.join("parts");
    let ledger = dir.join("loss.json");
    let result = ahwp()
        .arg("split")
        .arg(&disguised)
        .arg("--out-dir")
        .arg(&parts)
        .arg("--loss-report")
        .arg(&ledger)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "an HWP5 input splits into HWP5 fragments whatever its suffix: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(ledger.exists(), "the ledger is written");
}

/// A reference with many covered-row tables keeps the typed code, the first table and the repair
/// within the template diagnostic budget, and counts the rest.
#[test]
fn template_covered_row_diagnostic_stays_within_its_budget() {
    let scratch_dir = scratch("guard-template-many");
    let dir: &Path = &scratch_dir;
    let table = "<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>c</td><td>d</td></tr></table>\n\n";
    let markdown = format!("{{{{기관명}}}}\n\n{}", table.repeat(900));
    let fresh = new_from(dir, &markdown, "fresh-many.hwpx");
    let reference = dir.join("reference.hwpx");
    rewrite_section(&fresh, &reference, |xml| {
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
    let template = dir.join("t.json");
    let spec = json!({"version":"1.0","variables":{"institution":{"type":"string","required":true}},
        "source":{"mode":"reference_hwpx","path":"reference.hwpx","bindings":[{
            "region":"institution_region","variable":"institution","target":"placeholder","name":"기관명"}]}});
    std::fs::write(&template, serde_json::to_vec(&spec).unwrap()).unwrap();
    let data = dir.join("data.json");
    std::fs::write(
        &data,
        r#"{"version":"1.0","values":{"institution":"Probe"}}"#,
    )
    .unwrap();
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("template")
        .arg(&template)
        .arg("--data")
        .arg(&data)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!result.status.success());
    assert!(
        all.contains("covered_row_table") && all.contains("`convert`") && all.contains("899 more"),
        "the code, first table, repair and a count survive: {}",
        &all[..all.len().min(600)]
    );
    assert!(!out.exists());
}

/// `--split-cell` on a covered-row input: the refusal explains that converting shortens the
/// merge (the retry on the converted file has nothing to split). `hwpx_covered_row_guard.rs` runs
/// the manual route it describes instead.
#[test]
fn split_cell_refusal_explains_why_convert_alone_is_not_the_repair() {
    let scratch_dir = scratch("guard-split-cell-retry");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&gap)
        .arg("-o")
        .arg(&out)
        .args(["--split-cell", "0:0:0"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("병합도 줄어"),
        "the split-cell refusal says what convert does to the merge: {stderr}"
    );
    // The repair removes the two-row merge, so the retry has nothing to split.
    let repaired = dir.join("repaired.hwpx");
    let converted = ahwp()
        .arg("convert")
        .arg(&gap)
        .arg("-o")
        .arg(&repaired)
        .output()
        .unwrap();
    assert!(converted.status.success(), "{converted:?}");
    let retry = ahwp()
        .arg("edit")
        .arg(&repaired)
        .arg("-o")
        .arg(dir.join("retry.hwpx"))
        .args(["--split-cell", "0:0:0"])
        .output()
        .unwrap();
    assert!(
        !retry.status.success(),
        "the merge is gone after convert: {}",
        String::from_utf8_lossy(&retry.stderr)
    );
}

/// `split --pages` on a covered-row input: the refusal says page splitting needs saved line
/// layout, which the default convert does not write, and gives the Hangul re-save step. Section
/// splitting gets no such note.
#[test]
fn split_pages_refusal_gives_the_layout_step() {
    let scratch_dir = scratch("guard-split-pages");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let run = |extra: &[&str]| {
        let result = ahwp()
            .arg("split")
            .arg(&gap)
            .arg("--out-dir")
            .arg(dir.join("parts"))
            .args(extra)
            .output()
            .unwrap();
        assert!(!result.status.success());
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    let pages = run(&["--pages", "1"]);
    assert!(
        pages.contains("입력의 표에") && pages.contains("한글에서 열어 저장하세요"),
        "split --pages gets the layout step: {pages}"
    );
    let sections = run(&[]);
    assert!(
        sections.contains("입력의 표에") && !sections.contains("줄 배치"),
        "section split gets the plain repair: {sections}"
    );
}

/// The default placeholder fill always writes an HWPX package, so an extensionless output is
/// still checked on the source, with or without matches.
#[test]
fn placeholder_fill_to_an_extensionless_output_is_checked() {
    let scratch_dir = scratch("guard-fill-noext");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "{{name}}");
    for set in ["missing=x", "name=Kim"] {
        let out = dir.join("review");
        let args = os(&[&"fill", &gap, &"--set", &set, &"-o", &out]);
        assert_refused(&refs(&args), &out, &format!("fill --set {set} -o review"));
    }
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
            stderr.contains("새 .hwp 파일"),
            "gives the .hwp route Hancom can open: {stderr}"
        );
        assert!(!out.exists(), "nothing is written: {}", out.display());
    }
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
        report.contains("새 .hwp 파일"),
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
                error.contains("새 .hwp 파일"),
                "{name}: gives the .hwp route: {error}"
            );
        }
    }
}

/// The formula refusal of `convert`, and `validate`'s note about it on another table, locate the
/// formula table as `validate` locates any table: nested path and object number included.
#[test]
fn formula_refusals_locate_the_nested_table() {
    let scratch_dir = scratch("formula-nested");
    let dir: &Path = &scratch_dir;
    let inner = |last: &str| {
        format!(
            "<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>{last}</td><td>d</td></tr></table>"
        )
    };
    let fresh = new_from(
        dir,
        &format!(
            "Body.\n\n<table><tr><td>{}</td><td>{}</td></tr></table>\n",
            inner("c"),
            inner("FMLCELL")
        ),
        "fresh-formula-nested.hwpx",
    );
    let src = dir.join("formula-nested.hwpx");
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
    let (_, errors) = validate(&src);
    let errors: Vec<String> = serde_json::from_str(&errors).unwrap();
    assert_eq!(errors.len(), 2, "{errors:?}");
    let place = errors[1].split(": rowCnt").next().unwrap();
    assert!(
        place.starts_with("구역 0 문단 1 > 개체 0 셀(행 0, 열 1) 문단 ") && place.ends_with(" 표"),
        "the formula table: {place}"
    );
    let result = ahwp()
        .arg("convert")
        .arg(&src)
        .arg("-o")
        .arg(dir.join("out.hwpx"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains(&format!("({place})")),
        "convert names {place}: {stderr}"
    );
    assert!(
        errors[0].contains(&format!("{place}에 계산식")),
        "the other table's error names {place}: {}",
        errors[0]
    );
}

/// Copies the package at `src` to `dst`, passing every entry's bytes through `edit` (by name) and
/// appending `extra` entries, each stored.
fn rewrite_package(
    src: &Path,
    dst: &Path,
    edit: impl Fn(&str, Vec<u8>) -> Vec<u8>,
    extra: &[(&str, &[u8])],
) {
    let mut zin = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
    let mut zout = zip::ZipWriter::new(std::fs::File::create(dst).unwrap());
    for i in 0..zin.len() {
        let mut entry = zin.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        let bytes = edit(&name, bytes);
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        zout.start_file(name, options).unwrap();
        zout.write_all(&bytes).unwrap();
    }
    for (name, bytes) in extra {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .large_file(bytes.len() as u64 > u64::from(u32::MAX));
        zout.start_file(*name, options).unwrap();
        zout.write_all(bytes).unwrap();
    }
    zout.finish().unwrap();
}

/// #913: `paper build` to `.hwpx` brings a manuscript table row in which no cell starts to the
/// native form, and the `.hwp` output keeps the row.
#[test]
fn paper_build_writes_a_covered_manuscript_row_in_the_native_form() {
    let scratch_dir = scratch("paper-build");
    let dir: &Path = &scratch_dir;
    let run = |args: &[std::ffi::OsString]| {
        let result = ahwp().args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    };
    let template = dir.join("template.hwpx");
    run(&os(&[
        &"convert",
        &fixture("samples/journal-template.hwp"),
        &"-o",
        &template,
    ]));
    let map = dir.join("map.json");
    run(&os(&[
        &"paper", &"inspect", &template, &"--json", &"-o", &map,
    ]));
    let sample = std::fs::read_to_string(fixture("samples/journal-manuscript.md")).unwrap();
    let table = "<table>\n<tr><td rowspan=\"2\">GAPA</td><td rowspan=\"2\">GAPB</td></tr>\n<tr></tr>\n<tr><td>GAPC</td><td>GAPD</td></tr>\n</table>\n";
    let at = sample.rfind("\n# ").expect("a last heading");
    let manuscript = dir.join("manuscript.md");
    std::fs::write(
        &manuscript,
        format!("{}\n\n{table}\n{}", &sample[..at], &sample[at..]),
    )
    .unwrap();
    let build = |name: &str| {
        let out = dir.join(name);
        run(&os(&[
            &"paper",
            &"build",
            &"--template",
            &template,
            &"--map",
            &map,
            &"--from",
            &manuscript,
            &"-o",
            &out,
        ]));
        out
    };
    // (rows, start row of each cell) of the table that holds GAPA.
    let gap_table = |doc: &hwp_model::Document| {
        doc.sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|para| &para.controls)
            .find_map(|control| match control {
                hwp_model::Control::Table(table)
                    if table.cells[0]
                        .paragraphs
                        .iter()
                        .any(|para| para.plain_text().contains("GAPA")) =>
                {
                    Some((
                        table.rows,
                        table.cells.iter().map(|cell| cell.row).collect::<Vec<_>>(),
                    ))
                }
                _ => None,
            })
            .expect("the manuscript table")
    };
    let hwpx = hwpx::read_document(&build("paper.hwpx")).unwrap().document;
    assert_eq!(gap_table(&hwpx), (2, vec![0, 0, 1, 1]), "the native form");
    let hwp = hwp5::read_document(&build("paper.hwp")).unwrap().document;
    assert_eq!(gap_table(&hwp), (3, vec![0, 0, 2, 2]), ".hwp keeps the row");
}

/// #904: `hwp_put_file` is a byte copy, not a document writer, so a damaged `.hwpx` upload is
/// stored; `hwp_validate` then reports it and `hwp_convert` repairs it, in one MCP workspace.
#[test]
fn mcp_put_then_validate_and_convert_a_covered_row_upload() {
    let scratch_dir = scratch("guard-mcp-put");
    let dir: &Path = &scratch_dir;
    let build = dir.join("build");
    std::fs::create_dir(&build).unwrap();
    let gap = old_gap(&build, false);
    let bytes = std::fs::read(&gap).unwrap();
    let root = dir.join("root");
    std::fs::create_dir(&root).unwrap();
    use base64::Engine as _;
    let content = base64::engine::general_purpose::STANDARD.encode(&bytes);
    let put = mcp_call(
        &root,
        "hwp_put_file",
        json!({"name":root.join("upload.hwpx"),"content":content}),
    );
    assert_ne!(put["result"]["isError"], true, "hwp_put_file: {put}");
    let stored = root.join("upload.hwpx");
    assert_eq!(
        std::fs::read(&stored).unwrap(),
        bytes,
        "the upload is stored byte for byte"
    );
    let validated = mcp_call(
        &root,
        "hwp_validate",
        json!({"path":root.join("upload.hwpx")}),
    );
    assert!(
        validated.to_string().contains("rowCnt"),
        "hwp_validate reports the covered row: {validated}"
    );
    let converted = mcp_call(
        &root,
        "hwp_convert",
        json!({"input":root.join("upload.hwpx"),"output":root.join("repaired.hwpx")}),
    );
    assert_ne!(
        converted["result"]["isError"], true,
        "hwp_convert repairs the upload: {converted}"
    );
    let (valid, errors) = validate(&root.join("repaired.hwpx"));
    assert!(valid, "the repaired copy validates: {errors}");
}

/// #904: a typed range (`--from`/`--to`, with `--source-sha256`) is told to reselect its anchors
/// on the new file and refresh the source hash, not the page-split layout step.
#[test]
fn split_range_refusal_reselects_anchors_and_refreshes_the_hash() {
    use sha2::Digest as _;
    let scratch_dir = scratch("guard-split-range");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let hash: String = sha2::Sha256::digest(std::fs::read(&gap).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let parts = dir.join("parts");
    let result = ahwp()
        .arg("split")
        .arg(&gap)
        .arg("--out-dir")
        .arg(&parts)
        .args(["--from", "at:0.0", "--source-sha256", &hash])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(
        stderr.contains("입력의 표에") && stderr.contains("앵커를 다시 고르세요"),
        "a range split reselects its anchors: {stderr}"
    );
    assert!(
        stderr.contains("--source-sha256") && !stderr.contains("줄 배치"),
        "it refreshes the hash and gets no page-split step: {stderr}"
    );
    assert!(!parts.exists(), "no fragment is written");
}

/// #904: form bindings keep their 64 MiB input limit first; the covered-row guard reads the
/// snapshot only after it.
#[test]
fn form_bindings_report_the_input_limit_before_the_covered_row() {
    let scratch_dir = scratch("guard-bindings-limit");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "{{ allocation }}");
    let large = dir.join("large.hwpx");
    let padding = vec![0u8; 65 * 1024 * 1024];
    rewrite_package(
        &gap,
        &large,
        |_, bytes| bytes,
        &[("BinData/pad.bin", &padding)],
    );
    let receipt = dir.join("receipt.json");
    let op = json!([{"op":"apply_form_bindings","plan":{
        "version":1,"source_sha256":"0".repeat(64),"structural_sha256":"0".repeat(64),
        "bindings":[],"repeats":[],"constraints":[]},
        "values":{},"receipt":receipt}]);
    let ops = dir.join("ops.json");
    std::fs::write(&ops, serde_json::to_vec(&op).unwrap()).unwrap();
    let out = dir.join("bound.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&large)
        .arg("--ops")
        .arg(&ops)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(
        stderr.contains("제한을 초과") && !stderr.contains("입력의 표에"),
        "the input limit is reported first: {stderr}"
    );
    assert!(!out.exists() && !receipt.exists());
}

/// #904: the early protection check of an in-place edit reads no content, so the package limits
/// come before a full read. The file is sparse: hashing its 64 GiB would use up the CPU limit.
#[cfg(unix)]
#[test]
fn in_place_edit_reports_the_entry_limit_before_reading_the_content() {
    use std::io::{Seek, SeekFrom};
    let scratch_dir = scratch("guard-in-place-limit");
    let input = scratch_dir.join("many.hwpx");
    let mut end = b"PK\x05\x06".to_vec();
    end.extend([0; 4]);
    end.extend(5_000u16.to_le_bytes());
    end.extend(5_000u16.to_le_bytes());
    end.extend([0; 10]);
    let mut file = std::fs::File::create(&input).unwrap();
    file.write_all(b"PK\x03\x04").unwrap();
    file.seek(SeekFrom::Start(64 << 30)).unwrap();
    file.write_all(&end).unwrap();
    drop(file);
    let result = std::process::Command::new("sh")
        .args(["-c", "ulimit -t 5; exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_ahwp"))
        .arg("edit")
        .arg(&input)
        .arg("-o")
        .arg(&input)
        .args(["--set-meta", "title=probe"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("엔트리 수가 제한을 초과합니다"),
        "refused for the entry limit, not stopped while reading ({}): {stderr}",
        result.status
    );
}

/// #904: an in-place edit of a signature-marked HWPX is refused for its protection, as before the
/// guard, even when the input also holds a covered row.
#[test]
fn in_place_edit_of_a_signed_input_keeps_its_protection_verdict() {
    let scratch_dir = scratch("guard-signed");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let signed = dir.join("signed.hwpx");
    rewrite_package(
        &gap,
        &signed,
        |name, bytes| {
            if name != "META-INF/manifest.xml" {
                return bytes;
            }
            let _ = bytes;
            concat!(
                r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                r#"<odf:manifest xmlns:odf="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">"#,
                r#"<ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#"/>"#,
                r#"</odf:manifest>"#
            )
            .as_bytes()
            .to_vec()
        },
        &[],
    );
    let before = std::fs::read(&signed).unwrap();
    let report = dir.join("signed-report.json");
    let result = ahwp()
        .arg("edit")
        .arg(&signed)
        .arg("-o")
        .arg(&signed)
        .args(["--set-meta", "title=probe", "--report"])
        .arg(&report)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(
        stderr.contains("문서 보호 신호") && stderr.contains("signed"),
        "the protection verdict comes first: {stderr}"
    );
    assert!(!stderr.contains("입력의 표에"), "{stderr}");
    assert_eq!(
        std::fs::read(&signed).unwrap(),
        before,
        "the input is unchanged"
    );
    // The edit report carries the same typed protection refusal and its signed reason.
    let value: Value = serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
    let refusal = &value["refusal"];
    assert_eq!(
        refusal["code"], "HWP_DOCUMENT_NOT_WRITABLE",
        "the report's refusal is the protection verdict: {value}"
    );
    assert!(
        refusal.to_string().contains("signed"),
        "the report names the signed reason: {value}"
    );
}

#[path = "common/hwpx_encrypt.rs"]
mod hwpx_encrypt;

/// #904: an encrypted input is refused with the password route for the repair (`--password-stdin`
/// or the per-call MCP password) and a warning that the new file is plaintext.
#[test]
fn encrypted_covered_row_input_names_the_password_route() {
    let scratch_dir = scratch("guard-password");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let protected = dir.join("protected.hwpx");
    hwpx_encrypt::encrypt_hwpx(&gap, &protected, "covered-secret");
    let other = new_from(dir, "Other.\n", "other.hwpx");
    let out = dir.join("merged.hwpx");
    let mut child = ahwp()
        .arg("merge")
        .arg(&other)
        .arg(&protected)
        .arg("-o")
        .arg(&out)
        .arg("--password-stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"covered-secret\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(
        stderr.contains("입력의 표에"),
        "the guard refuses: {stderr}"
    );
    assert!(
        stderr.contains("`--password-stdin`"),
        "the repair says how the password is given: {stderr}"
    );
    assert!(
        stderr.contains("평문"),
        "the new file is plaintext: {stderr}"
    );
    assert!(!out.exists());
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
        !errors.contains("`convert`") && errors.contains("원본에서 다시 만들어"),
        "validate gives the rebuild advice, not convert, for a grid convert leaves alone: {errors}"
    );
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

/// #904: an encrypted input whose covered-row table holds a formula gets the password route for
/// the `.hwp` copy that the formula route starts from, never a direct `.hwpx` repair, which
/// `convert` refuses for that table.
#[test]
fn encrypted_formula_input_names_the_password_route_for_the_hwp_copy() {
    let scratch_dir = scratch("guard-password-formula");
    let dir: &Path = &scratch_dir;
    let gap = gap_formula(dir);
    let protected = dir.join("protected-formula.hwpx");
    hwpx_encrypt::encrypt_hwpx(&gap, &protected, "covered-secret");
    let other = new_from(dir, "Other.\n", "other.hwpx");
    let out = dir.join("merged.hwpx");
    let mut child = ahwp()
        .arg("merge")
        .arg(&other)
        .arg(&protected)
        .arg("-o")
        .arg(&out)
        .arg("--password-stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"covered-secret\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert!(
        stderr.contains("새 .hwp 파일") && stderr.contains("`--password-stdin`"),
        "the .hwp route, and how the password is given: {stderr}"
    );
    assert!(!out.exists());
}

/// #904: a refused edit never writes its report over the input (or the output); the report path
/// is checked against both before any report is written.
#[test]
fn refused_edit_report_cannot_replace_the_input() {
    let scratch_dir = scratch("guard-report-alias");
    let dir: &Path = &scratch_dir;
    let gap = old_gap(dir, false);
    let before = std::fs::read(&gap).unwrap();
    let out = dir.join("out.hwpx");
    let result = ahwp()
        .arg("edit")
        .arg(&gap)
        .arg("-o")
        .arg(&out)
        .args(["--set-meta", "title=probe", "--report"])
        .arg(&gap)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert_eq!(
        std::fs::read(&gap).unwrap(),
        before,
        "the input keeps its bytes: {stderr}"
    );
    assert!(!out.exists(), "no output is published");
}

/// A valid in-place edit whose `--report` names the document is refused before the edit runs, so
/// the document keeps its bytes (CLI and MCP `hwp_edit`); before, the edit published and then the
/// report check failed.
#[test]
fn report_alias_is_refused_before_a_valid_edit_publishes() {
    let scratch_dir = scratch("guard-report-alias-valid");
    let dir: &Path = &scratch_dir;
    let doc = new_from(dir, "# Title\n\nbody\n", "doc.hwpx");
    let before = std::fs::read(&doc).unwrap();
    let result = ahwp()
        .arg("edit")
        .arg(&doc)
        .arg("-o")
        .arg(&doc)
        .args(["--set-meta", "title=probe", "--report"])
        .arg(&doc)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{stderr}");
    assert_eq!(
        std::fs::read(&doc).unwrap(),
        before,
        "CLI: the document keeps its bytes: {stderr}"
    );
    let response = mcp_call(
        dir,
        "hwp_edit",
        json!({"input":doc,"output":doc,"set_meta":[{"key":"title","value":"probe"}],"report":doc}),
    );
    assert_eq!(response["result"]["isError"], true, "hwp_edit: {response}");
    assert_eq!(
        std::fs::read(&doc).unwrap(),
        before,
        "MCP: the document keeps its bytes: {response}"
    );
}

/// `fill --forms` (`execute_forms`) refuses a covered-row input at the input, even with an
/// unmatched field and `--allow-partial`, and leaves an existing destination untouched.
#[test]
fn fill_forms_refuses_a_covered_row_input() {
    let scratch_dir = scratch("guard-fill-forms");
    let dir: &Path = &scratch_dir;
    let gap = old_gap_with(dir, false, "Name:");
    let out = dir.join("forms.hwpx");
    let args = os(&[
        &"fill",
        &gap,
        &"--forms",
        &"--set",
        &"Name=Kim",
        &"--set",
        &"NoSuchField=x",
        &"--allow-partial",
        &"-o",
        &out,
    ]);
    assert_refused(&refs(&args), &out, "fill --forms --allow-partial");
    std::fs::write(&out, b"existing").unwrap();
    let result = ahwp().args(refs(&args)).output().unwrap();
    assert!(!result.status.success(), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("입력의 표에"),
        "{result:?}"
    );
    assert_eq!(
        std::fs::read(&out).unwrap(),
        b"existing",
        "the existing destination is untouched"
    );
}

/// With a formula table the repair goes through an `.hwp` copy, so the split retry hints name
/// the document their anchor, hash and layout steps apply to: the new file
/// made from that copy.
#[test]
fn split_formula_refusal_names_the_repaired_document() {
    let scratch_dir = scratch("guard-split-formula");
    let dir: &Path = &scratch_dir;
    let src = gap_formula(dir);
    let run = |extra: &[&str]| {
        let result = ahwp()
            .arg("split")
            .arg(&src)
            .arg("--out-dir")
            .arg(dir.join("parts"))
            .args(extra)
            .output()
            .unwrap();
        assert!(!result.status.success());
        String::from_utf8_lossy(&result.stderr).into_owned()
    };
    for (what, stderr) in [
        ("--pages", run(&["--pages", "1"])),
        ("range", run(&["--from", "at:0.0"])),
    ] {
        assert!(
            stderr.contains("새 .hwp 파일") && stderr.contains("새 .hwpx 파일"),
            "split {what} says how the new file is made on the formula route: {stderr}"
        );
    }
}

/// An out-of-place placeholder fill reads a symlinked template, as before the snapshot binding.
#[cfg(unix)]
#[test]
fn placeholder_fill_reads_a_symlinked_template() {
    let scratch_dir = scratch("fill-symlink-template");
    let dir: &Path = &scratch_dir;
    let template = new_from(dir, "# Title\n\nHello {{name}}\n", "template.hwpx");
    let link = dir.join("link.hwpx");
    std::os::unix::fs::symlink(&template, &link).unwrap();
    let out = dir.join("filled.hwpx");
    let result = ahwp()
        .arg("fill")
        .arg(&link)
        .args(["--set", "name=Kim", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "a symlinked template fills: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(out.exists(), "the filled document is published");
}

/// Every table cell of `path` as (row, row span), with the table's row count.
fn hwp_grid(path: &Path) -> (u16, Vec<(u16, u16)>) {
    let doc = hwp5::read_document(path).unwrap().document;
    let table = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("a table");
    let cells = table.cells.iter().map(|c| (c.row, c.row_span)).collect();
    (table.rows, cells)
}

/// #913: Hangul opens an `.hwpx` whose cell spans past `rowCnt`, and refuses the `.hwp` of the
/// same table. `validate` warns about the first, and every `.hwp` output ends the span at the
/// last row.
#[test]
fn a_row_span_past_the_table_is_cut_in_hwp_output() {
    let scratch_dir = scratch("overlong");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, TWO_ROWS_ONE_COL, "fresh.hwpx");
    let overlong = dir.join("overlong.hwpx");
    rewrite_section(&fresh, &overlong, |xml| {
        let at = xml.rfind("rowSpan=\"1\"").unwrap();
        format!("{}rowSpan=\"3\"{}", &xml[..at], &xml[at + 11..])
    });
    for (command, extra) in [
        ("convert", &[][..]),
        ("edit", &["--set-meta", "title=probe", "--verify"][..]),
    ] {
        let out = dir.join(format!("{command}.hwp"));
        let result = ahwp()
            .arg(command)
            .arg(&overlong)
            .arg("-o")
            .arg(&out)
            .args(extra)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(result.status.success(), "{command}: {stderr}");
        assert_eq!(hwp_grid(&out), (2, vec![(0, 1), (1, 1)]), "{command}");
        assert!(stderr.contains("행 병합"), "{command} reports it: {stderr}");
        let (valid, errors) = validate(&out);
        assert!(valid, "{command}: {errors}");
    }
    let result = ahwp()
        .args(["validate", "--json"])
        .arg(&overlong)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["valid"], true, "Hangul opens it: {report}");
    assert!(
        report["warnings"].to_string().contains("행 병합"),
        "validate warns about the span: {report}"
    );
}

/// #913: Hangul opens a `.hwp` with a cell that starts past the last row and drops that cell.
/// `validate` says so, and does not take the cell for a damaged caption.
#[test]
fn validate_describes_a_stray_cell_in_hwp_as_lost() {
    let scratch_dir = scratch("stray-hwp");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, TWO_ROWS_ONE_COL, "fresh.hwpx");
    let stray = dir.join("stray.hwpx");
    rewrite_section(&fresh, &stray, |xml| {
        xml.replace("rowAddr=\"1\"", "rowAddr=\"5\"")
    });
    let out = dir.join("stray.hwp");
    let result = ahwp()
        .arg("convert")
        .arg(&stray)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    let (valid, errors) = validate(&out);
    assert!(!valid, "the cell is lost in Hangul");
    assert!(
        errors.contains("셀을 버립니다") && !errors.contains("캡션") && !errors.contains("손상"),
        "{errors}"
    );
    assert_eq!(hwp_grid(&out), (2, vec![(0, 1), (5, 1)]));
}

/// #913: Hangul drops a table without cells from a `.hwp`, so `validate` keeps the rebuild advice
/// and offers no `.hwp` route.
#[test]
fn validate_offers_no_hwp_route_for_a_table_without_cells() {
    let scratch_dir = scratch("empty-grid");
    let dir: &Path = &scratch_dir;
    let fresh = new_from(dir, TWO_ROWS_ONE_COL, "fresh.hwpx");
    let empty = dir.join("empty.hwpx");
    rewrite_section(&fresh, &empty, |xml| {
        let (start, end) = (xml.find("<hp:tr>").unwrap(), xml.rfind("</hp:tr>").unwrap());
        format!("{}<hp:tr></hp:tr><hp:tr>{}", &xml[..start], &xml[end..])
    });
    let (valid, errors) = validate(&empty);
    assert!(!valid);
    assert!(
        errors.contains("원본에서 다시 만들어") && !errors.contains(".hwp 파일"),
        "{errors}"
    );
}
