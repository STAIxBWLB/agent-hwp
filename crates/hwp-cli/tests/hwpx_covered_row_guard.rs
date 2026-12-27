//! #904: the repair a covered-row refusal describes works on the input it was given for.
//!
//! Each test makes the refusal, checks that it names the command or tool of its route and prints
//! nothing to copy, performs that route with calls of its own and repeats the refused operation on
//! the new file. A document is always copied to a new regular file with its real extension first. Saving in Hangul is simulated by [`fix_in_hangul`] and [`save_layout`].

#[path = "common/covered_row_input.rs"]
mod covered_row_input;
#[path = "common/hwp5_encrypt.rs"]
mod hwp5_encrypt;
#[path = "common/hwpx_encrypt.rs"]
mod hwpx_encrypt;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use covered_row_input::*;
use serde_json::{Value, json};
use sha2::Digest as _;

const PASSWORD: &str = "covered-secret";

fn run_in(dir: &Path, arguments: &[String]) -> Output {
    let mut child = ahwp()
        .current_dir(dir)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if arguments
        .iter()
        .any(|argument| argument == "--password-stdin")
    {
        // A command that refuses before it reads the password closes the pipe.
        let _ = stdin.write_all(format!("{PASSWORD}\n").as_bytes());
    }
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn words(items: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<String> {
    items
        .iter()
        .map(|item| item.as_ref().to_str().unwrap().to_owned())
        .collect()
}

/// Runs an operation that must be refused for the table, and returns the refusal.
fn refused(dir: &Path, arguments: &[String]) -> String {
    let result = run_in(dir, arguments);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!result.status.success(), "{arguments:?} is refused: {text}");
    assert!(
        text.contains("rowCnt"),
        "{arguments:?} names the table: {text}"
    );
    text
}

fn succeeds(dir: &Path, arguments: &[String]) {
    let result = run_in(dir, arguments);
    assert!(
        result.status.success(),
        "`ahwp {}` runs: {}",
        arguments.join(" "),
        String::from_utf8_lossy(&result.stderr)
    );
}

/// Fixing the merge of the `.hwp` file in Hangul, as far as the table is concerned: cell `A` is
/// split, so every row owns a cell, and `B` stays merged.
fn fix_in_hangul(dir: &Path, copy: &str) {
    let arguments = words(&[
        &"edit",
        &copy,
        &"-o",
        &"saved.hwp",
        &"--split-cell",
        &"0:0:0",
    ]);
    succeeds(dir, &arguments);
    std::fs::rename(dir.join("saved.hwp"), dir.join(copy)).unwrap();
}

/// Saving `path` in Hangul so that it holds a line layout: `convert` lays out the `.hwp` form, and
/// the first line gets the page-start flag that Hangul saves (one page here).
fn save_layout(dir: &Path, path: &Path) {
    let laid_out = dir.join("laid-out.hwp");
    succeeds(dir, &words(&[&"convert", &path, &"-o", &laid_out]));
    let mut doc = hwp5::read_document(&laid_out).unwrap().document;
    doc.sections[0].paragraphs[0].line_segs[0].flags |= 1;
    hwpx::write_document_with(
        &doc,
        path,
        &hwpx::HwpxWriteOptions {
            preserve_linesegs: true,
        },
    )
    .unwrap();
}

/// The repair names every part of `route` and holds nothing to copy.
fn assert_describes(refusal: &str, route: &[&str]) {
    let repair = ["해결:", "Repair:"]
        .iter()
        .find_map(|start| refusal.split_once(start))
        // The template envelope is JSON; the repair ends its message there.
        .map(|(_, repair)| repair.split('"').next().unwrap_or(repair))
        .unwrap_or_else(|| panic!("the refusal holds a repair: {refusal}"));
    for part in route {
        assert!(repair.contains(part), "the repair names {part}: {repair}");
    }
    for printed in [
        "ahwp ",
        "repaired",
        "<",
        ">",
        "{",
        "}",
        "--split-cell",
        "split_cell",
    ] {
        assert!(
            !repair.contains(printed),
            "the repair holds no {printed}: {repair}"
        );
    }
}

const NEW: &str = "new-document.hwpx";

/// The first step of every document route: a new regular file with the extension of its real
/// format, whatever the input is called and whether it is a link.
fn regular_copy(dir: &Path, input: &Path) -> PathBuf {
    let bytes = std::fs::read(input).unwrap();
    let extension = if bytes.starts_with(b"PK") {
        "hwpx"
    } else {
        "hwp"
    };
    let copy = dir.join(format!("input-copy.{extension}"));
    std::fs::write(&copy, bytes).unwrap();
    copy
}

/// The converting route: `command` writes the new file from a copy of `input`.
fn new_file(dir: &Path, input: &Path, protected: bool) -> PathBuf {
    write_from(dir, &regular_copy(dir, input), NEW, protected);
    checked(dir)
}

/// The manual route: an `.hwp` file from the copy, the merge fixed in Hangul, that file converted.
fn new_file_by_hand(dir: &Path, input: &Path, protected: bool) -> PathBuf {
    write_from(dir, &regular_copy(dir, input), "manual.hwp", protected);
    fixed_by_hand(dir)
}

fn fixed_by_hand(dir: &Path) -> PathBuf {
    fix_in_hangul(dir, "manual.hwp");
    write_from(dir, Path::new("manual.hwp"), NEW, false);
    checked(dir)
}

fn write_from(dir: &Path, input: &Path, output: &str, protected: bool) {
    let mut arguments = words(&[&"convert", &input, &"-o", &output]);
    if protected {
        arguments.push("--password-stdin".into());
    }
    succeeds(dir, &arguments);
}

fn checked(dir: &Path) -> PathBuf {
    let path = dir.join(NEW);
    let (ok, report) = validated(&path);
    assert!(ok, "the new file validates: {report}");
    path
}

/// The first sentence of every document route.
const COPY: &str =
    "먼저 입력 문서를 실제 형식의 확장자(.hwpx나 .hwp 등)를 붙인 새 일반 파일로 복사";

/// The routes, as the refusals name them.
const CONVERT: &[&str] = &[COPY, "`convert`", "새 .hwpx 파일", "새 파일"];
const BY_HAND: &[&str] = &[
    COPY,
    "`convert`",
    "새 .hwp 파일",
    "한글에서",
    "새 .hwpx 파일",
    "새 파일",
];
const JSON_IR: &[&str] = &[
    "`new --from`",
    "이 JSON IR",
    "새 .hwp 파일",
    "한글에서",
    "새 .hwpx 파일",
];
const PASSWORD_STDIN: &[&str] = &["`--password-stdin`", "평문"];

/// The repair is spelled in one module only.
#[test]
fn one_module_spells_the_repair() {
    fn visit(dir: &Path, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, hits);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                // Phrases of every route: a second copy of one is found by its words.
                if [
                    "repaired.hwpx",
                    "새 .hwpx 파일",
                    "새 .hwp 파일",
                    "새 일반 파일",
                    "모든 행에 셀이 시작하도록",
                    "원본에서 다시 만들어",
                    "원본에서 표를 고쳐",
                    "a cell starts in every row",
                    "new .hwp file",
                    "new regular file",
                ]
                .iter()
                .any(|mark| text.contains(mark))
                {
                    hits.push(path.file_name().unwrap().to_str().unwrap().to_owned());
                }
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut hits = Vec::new();
    visit(&crates.join("hwp-cli/src"), &mut hits);
    visit(&crates.join("hwpx/src"), &mut hits);
    assert_eq!(hits, ["covered_row_repair.rs"]);
}

fn validated(path: &Path) -> (bool, String) {
    let result = ahwp().arg("validate").arg(path).output().unwrap();
    (
        result.status.success(),
        String::from_utf8_lossy(&result.stdout).into_owned(),
    )
}

fn protect(dir: &Path, plain: &Path) -> PathBuf {
    let protected = dir.join("protected.hwpx");
    hwpx_encrypt::encrypt_hwpx(plain, &protected, PASSWORD);
    protected
}

/// The JSON IR of `source`.
fn json_ir(dir: &Path, source: &Path) -> PathBuf {
    let json = dir.join("ir.json");
    succeeds(
        dir,
        &words(&[&"edit", &source, &"-o", &json, &"--set-meta", &"title=dump"]),
    );
    json
}

fn retitle(input: &Path) -> Vec<String> {
    words(&[
        &"edit",
        &input,
        &"-o",
        &"out.hwpx",
        &"--set-meta",
        &"title=probe",
        &"--verify",
    ])
}

fn split(input: &Path, extra: &[&str]) -> Vec<String> {
    let mut arguments = words(&[&"split", &input, &"--out-dir", &"parts"]);
    arguments.extend(extra.iter().map(|word| (*word).to_owned()));
    arguments
}

fn sha256(path: &Path) -> String {
    sha2::Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn repair_of_a_plain_input_works() {
    let dir = scratch("repair-plain");
    let input = old_gap(&dir, false);
    let refusal = refused(&dir, &retitle(&input));
    assert!(!dir.join("out.hwpx").exists());
    assert_describes(&refusal, CONVERT);
    succeeds(&dir, &retitle(&new_file(&dir, &input, false)));
}

#[test]
fn repair_of_a_password_protected_input_works() {
    for formula in [false, true] {
        let dir = scratch(&format!("repair-password-{formula}"));
        let plain = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = protect(&dir, &plain);
        let refusal = refused(&dir, &split(&input, &["--password-stdin"]));
        assert_describes(&refusal, PASSWORD_STDIN);
        let repaired = if formula {
            assert_describes(&refusal, BY_HAND);
            new_file_by_hand(&dir, &input, true)
        } else {
            assert_describes(&refusal, CONVERT);
            new_file(&dir, &input, true)
        };
        succeeds(&dir, &split(&repaired, &[]));
    }
}

#[test]
fn repair_of_a_formula_input_works() {
    let dir = scratch("repair-formula");
    let input = gap_formula(&dir);
    let refusal = refused(&dir, &retitle(&input));
    assert_describes(&refusal, BY_HAND);
    succeeds(&dir, &retitle(&new_file_by_hand(&dir, &input, false)));
}

/// The guard of a cross-format parts fill reads a private snapshot, which does not keep the name of
/// the input.
#[test]
fn repair_of_a_cross_format_parts_fill_of_a_file_named_json_works() {
    let dir = scratch("repair-misnamed-parts");
    let gap = old_gap_with(&dir, false, "{{name}}");
    let marked = dir.join("marked.hwpx");
    rewrite_section(&gap, &marked, |xml| {
        assert!(xml.contains(">Body.</hp:t>"), "the anchor paragraph");
        xml.replacen(">Body.</hp:t>", ">{{part}}</hp:t>", 1)
    });
    let native = dir.join("form.hwp");
    succeeds(&dir, &words(&[&"convert", &marked, &"-o", &native]));
    let input = dir.join("form.json");
    std::fs::rename(&native, &input).unwrap();
    std::fs::write(dir.join("part.md"), "Inserted part.\n").unwrap();
    let fill = |input: &Path| {
        words(&[
            &"fill",
            &input,
            &"-o",
            &"out.hwpx",
            &"--set",
            &"part=@part.md",
        ])
    };
    let refusal = refused(&dir, &fill(&input));
    assert_describes(&refusal, CONVERT);
    assert!(!dir.join("out.hwpx").exists());
    succeeds(&dir, &fill(&new_file(&dir, &input, false)));
    assert!(section0(&dir.join("out.hwpx")).contains("Inserted part."));
}

/// An `.hwp` input written to `.hwpx` is refused as well, `merge` of a protected one included.
#[test]
fn repair_of_an_hwp_input_works() {
    for formula in [false, true] {
        for protected in [false, true] {
            let dir = scratch(&format!("repair-hwp-{formula}-{protected}"));
            let source = if formula {
                gap_formula(&dir)
            } else {
                old_gap(&dir, false)
            };
            let input = dir.join("in.hwp");
            succeeds(&dir, &words(&[&"convert", &source, &"-o", &input]));
            let other = new_from(&dir, "Other.\n", "other.hwpx");
            let merge = |input: &Path| words(&[&"merge", &other, &input, &"-o", &"out.hwpx"]);
            let mut arguments = merge(&input);
            if protected {
                hwp5_encrypt::encrypt_hwp5(&input, PASSWORD);
                arguments.push("--password-stdin".into());
            }
            let refusal = refused(&dir, &arguments);
            if protected {
                assert_describes(&refusal, PASSWORD_STDIN);
            }
            let repaired = if formula {
                assert_describes(&refusal, BY_HAND);
                new_file_by_hand(&dir, &input, protected)
            } else {
                assert_describes(&refusal, CONVERT);
                new_file(&dir, &input, protected)
            };
            succeeds(&dir, &merge(&repaired));
        }
    }
}

/// The repair part of a refusal.
fn repair_text(refusal: &str) -> String {
    let (_, repair) = refusal.split_once("해결:").expect("a repair");
    repair.trim().to_owned()
}

/// Every way to name the input of a refused merge: its own extension or `.json`, as a regular file
/// or as a link to a file with either name.
fn named_inputs(dir: &Path, document: &Path) -> Vec<PathBuf> {
    let real = document.extension().unwrap().to_str().unwrap().to_owned();
    let mut inputs = Vec::new();
    for name in [real.as_str(), "json"] {
        let plain = dir.join(format!("plain-{name}.{name}"));
        std::fs::copy(document, &plain).unwrap();
        #[cfg(unix)]
        for shown in [real.as_str(), "json"] {
            let link = dir.join(format!("link-to-{name}.{shown}"));
            std::os::unix::fs::symlink(&plain, &link).unwrap();
            inputs.push(link);
        }
        inputs.push(plain);
    }
    inputs
}

/// One instruction covers every document: its text does not depend on the name of the input or on
/// a link, and following it works for each of them, in the CLI and over MCP. The refused operation
/// is `edit`, whose check reads the bytes; `merge` cannot load a native file named `.json` at all.
#[test]
fn repair_does_not_depend_on_the_name_or_a_link() {
    for format in ["hwpx", "hwp"] {
        for formula in [false, true] {
            let dir = scratch(&format!("repair-names-{format}-{formula}"));
            let source = if formula {
                gap_formula(&dir)
            } else {
                old_gap(&dir, false)
            };
            let document = dir.join(format!("document.{format}"));
            if format == "hwp" {
                succeeds(&dir, &words(&[&"convert", &source, &"-o", &document]));
            } else {
                std::fs::copy(&source, &document).unwrap();
            }
            let route = if formula { BY_HAND } else { CONVERT };
            let expected = repair_text(&refused(&dir, &retitle(&document)));
            assert_describes(&format!("해결: {expected}"), route);
            let mcp_expected =
                repair_text(&mcp_refused(&dir, "hwp_edit", mcp_retitle(&dir, &document)));
            assert_describes(&format!("해결: {mcp_expected}"), MCP_CONVERT);
            for input in named_inputs(&dir, &document) {
                let refusal = refused(&dir, &retitle(&input));
                assert_eq!(repair_text(&refusal), expected, "{input:?}");
                let refusal = mcp_refused(&dir, "hwp_edit", mcp_retitle(&dir, &input));
                assert_eq!(repair_text(&refusal), mcp_expected, "{input:?}");

                let repaired = if formula {
                    new_file_by_hand(&dir, &input, false)
                } else {
                    new_file(&dir, &input, false)
                };
                succeeds(&dir, &retitle(&repaired));
                for made in ["out.hwpx", NEW, "manual.hwp"] {
                    let _ = std::fs::remove_file(dir.join(made));
                }

                // The same route with MCP tools; the copy may also be uploaded.
                let copy = regular_copy(&dir, &input);
                let first = if formula { "manual.hwp" } else { NEW };
                mcp_succeeds(
                    &dir,
                    "hwp_convert",
                    json!({"input": copy, "output": dir.join(first), "strict": false}),
                );
                if formula {
                    fix_in_hangul(&dir, "manual.hwp");
                    mcp_succeeds(
                        &dir,
                        "hwp_convert",
                        json!({"input": dir.join("manual.hwp"), "output": dir.join(NEW),
                            "strict": false}),
                    );
                }
                mcp_succeeds(&dir, "hwp_edit", mcp_retitle(&dir, &checked(&dir)));
                for made in ["out.hwpx", NEW, "manual.hwp"] {
                    let _ = std::fs::remove_file(dir.join(made));
                }
            }
        }
    }
}

/// `convert` and `new --from` refuse a formula table themselves; their repair is the same one.
#[test]
fn repair_described_by_convert_and_new_works() {
    let dir = scratch("repair-convert");
    let input = gap_formula(&dir);
    let convert = |input: &Path| words(&[&"convert", &input, &"-o", &"out.hwpx"]);
    let refusal = convert_refusal(&dir, &convert(&input));
    assert_describes(&refusal, BY_HAND);
    succeeds(&dir, &convert(&new_file_by_hand(&dir, &input, false)));

    let dir = scratch("repair-new");
    let input = json_ir(&dir, &gap_formula(&dir));
    let new = words(&[&"new", &"--from", &input, &"-o", &"out.hwpx"]);
    let refusal = convert_refusal(&dir, &new);
    assert_describes(&refusal, JSON_IR);
    assert!(!refusal.contains(COPY), "JSON IR is no document: {refusal}");
    // #913: `convert` reads JSON IR for Markdown and other text output.
    assert!(!refusal.contains("읽지 않습니다"), "{refusal}");
    succeeds(
        &dir,
        &words(&[&"new", &"--from", &input, &"-o", &"manual.hwp"]),
    );
    fixed_by_hand(&dir);

    // The same JSON IR over MCP.
    let dir = scratch("mcp-json");
    let text = std::fs::read_to_string(json_ir(&dir, &gap_formula(&dir))).unwrap();
    let new = |output: &str| json!({"json": text, "output": dir.join(output)});
    let refusal = mcp_refused(&dir, "hwp_new", new("out.hwpx"));
    assert_describes(
        &refusal,
        &["`hwp_new`", "`json`", "새 .hwp 파일", "한글에서"],
    );
    mcp_succeeds(&dir, "hwp_new", new("manual.hwp"));
    fixed_by_hand(&dir);
}

/// `convert` and `fill` do not read JSON IR for native output. A covered-row table in it does not
/// change that answer into a document repair, which would fail on the same signature.
#[test]
fn json_ir_with_a_covered_row_gets_the_signature_error() {
    let mut wrong = Vec::new();
    for (name, formula) in [("plain", false), ("formula", true)] {
        let dir = scratch(&format!("json-signature-{name}"));
        let source = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = json_ir(&dir, &source);
        let data = dir.join("data.json");
        std::fs::write(
            &data,
            json!({"tables": [{"table": 0, "start_row": 0, "rows": [["x"]]}]}).to_string(),
        )
        .unwrap();
        let mut check = |case: &str, failed: bool, text: String| {
            let rejected = failed && text.contains("시그니처 불일치") && !text.contains("해결:");
            if !rejected || dir.join("out.hwpx").exists() || dir.join("batch/ir.hwpx").exists() {
                wrong.push(format!("{name} {case}: {text}"));
            }
        };
        for (case, arguments) in [
            ("convert", words(&[&"convert", &input, &"-o", &"out.hwpx"])),
            (
                "batch convert",
                words(&[&"convert", &input, &"--to", &"hwpx", &"--out-dir", &"batch"]),
            ),
            (
                "fill tables",
                words(&[&"fill", &input, &"-o", &"out.hwpx", &"--data", &data]),
            ),
            (
                "fill --forms",
                words(&[
                    &"fill",
                    &input,
                    &"-o",
                    &"out.hwpx",
                    &"--forms",
                    &"--set",
                    &"a=b",
                ]),
            ),
        ] {
            let result = run_in(&dir, &arguments);
            let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
            check(case, !result.status.success(), stderr);
        }
        let out = dir.join("out.hwpx");
        for (tool, arguments) in [
            (
                "hwp_convert",
                json!({"input": input, "output": out, "strict": false}),
            ),
            (
                "hwp_fill",
                json!({"input": input, "output": out, "values": {"a": "b"}, "forms": true}),
            ),
        ] {
            let response = mcp_call(&dir, tool, arguments);
            let failed = response["result"]["isError"] == true;
            check(tool, failed, tool_text(&response));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn convert_refusal(dir: &Path, arguments: &[String]) -> String {
    let result = run_in(dir, arguments);
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(!result.status.success(), "{stderr}");
    assert!(stderr.contains("계산식 필드"), "{stderr}");
    stderr
}

/// Page mode reads the saved line layout, so the new file is saved in Hangul first.
#[test]
fn repair_of_a_page_split_works() {
    let dir = scratch("repair-pages");
    let input = old_gap(&dir, false);
    let refusal = refused(&dir, &split(&input, &["--pages", "1"]));
    assert_describes(&refusal, CONVERT);
    assert_describes(&refusal, &["줄 배치", "한글에서 열어 저장", "쪽 범위"]);
    let repaired = new_file(&dir, &input, false);
    save_layout(&dir, &repaired);
    succeeds(&dir, &split(&repaired, &["--pages", "1"]));
}

#[test]
fn repair_of_a_range_split_works() {
    let dir = scratch("repair-range");
    let input = old_gap(&dir, false);
    let range = |input: &Path| {
        split(
            input,
            &["--from", "at:0.0", "--source-sha256", &sha256(input)],
        )
    };
    let refusal = refused(&dir, &range(&input));
    assert_describes(&refusal, CONVERT);
    assert_describes(&refusal, &["앵커", "`--source-sha256`"]);
    succeeds(&dir, &range(&new_file(&dir, &input, false)));
}

#[test]
fn repair_of_a_template_reference_works() {
    for mode in ["reference_hwpx", "reference_regenerate"] {
        let dir = scratch(&format!("repair-template-{mode}"));
        let (template, data) = template_reference(&dir, mode);
        let fill = words(&[&"template", &template, &"--data", &data, &"-o", &"out.hwpx"]);
        let refusal = refused(&dir, &fill);
        assert_describes(&refusal, &["`convert`", "new .hwpx file", "the new file"]);
        new_file(&dir, &dir.join("reference.hwpx"), false);
        let pointed = std::fs::read_to_string(&template)
            .unwrap()
            .replace("reference.hwpx", NEW);
        std::fs::write(&template, pointed).unwrap();
        succeeds(&dir, &fill);
    }
}

/// An edit that makes the gap itself: every row gets a cell, or the output is `.hwp`.
#[test]
fn repair_of_an_edit_that_makes_the_gap_works() {
    let dir = scratch("repair-created");
    let input = new_from(
        &dir,
        "<table><tr><td>A</td></tr><tr><td>B</td></tr></table>\n",
        "in.hwpx",
    );
    let merge = |output: &str, range: &str| {
        words(&[&"edit", &input, &"-o", &output, &"--merge-cells", &range])
    };
    let refusal = refused(&dir, &merge("out.hwpx", "0:0:0:1:0"));
    assert_describes(&refusal, &["모든 행에 셀이 시작하도록", ".hwp로"]);
    assert!(!refusal.contains("`convert`"), "{refusal}");
    succeeds(&dir, &merge("out.hwp", "0:0:0:1:0"));
}

/// The (row, column) address of the cell that holds `text`, read from the file.
fn address_of(path: &Path, text: &str) -> (u32, u32) {
    let xml = section0(path);
    let at = xml
        .find(&format!(">{text}</hp:t>"))
        .unwrap_or_else(|| panic!("a cell holds {text}"));
    let end = xml[at..].find("<hp:cellSpan").unwrap() + at;
    let cell = &xml[at..end];
    (
        attr_values(cell, "rowAddr")[0],
        attr_values(cell, "colAddr")[0],
    )
}

fn cell(path: &Path, text: &str) -> String {
    let (row, col) = address_of(path, text);
    format!("0:{row}:{col}")
}

fn row_span(path: &Path, text: &str) -> u32 {
    let xml = section0(path);
    let at = xml.find(&format!(">{text}</hp:t>")).unwrap();
    attr_values(&xml[at..], "rowSpan")[0]
}

fn edit_with(input: &Path, options: &[&str]) -> Vec<String> {
    let mut arguments = words(&[&"edit", &input, &"-o", &"out.hwpx", &"--verify"]);
    arguments.extend(options.iter().map(|word| (*word).to_owned()));
    arguments
}

/// The repair of an edit batch that splits a cell: the manual `.hwp` route.
fn assert_split_route(refusal: &str) {
    assert_describes(refusal, BY_HAND);
    assert_describes(
        refusal,
        &["병합도 줄어", "이미 나눈 셀", "아직 필요한 편집만"],
    );
}

/// [`fix_in_hangul`] makes the split of `A`, so nothing of that batch is left. A batch that splits
/// `B` is still needed whole.
#[test]
fn repair_of_a_split_cell_edit_works() {
    let dir = scratch("repair-split-cell");
    let input = old_gap(&dir, false);
    for text in ["A", "B"] {
        let options = ["--split-cell", &cell(&input, text)];
        assert_split_route(&refused(&dir, &edit_with(&input, &options)));
    }
    let repaired = new_file_by_hand(&dir, &input, false);
    assert_eq!(row_span(&repaired, "A"), 1, "the split is made");
    assert_eq!(row_span(&repaired, "B"), 2, "the merge is still there");
    succeeds(
        &dir,
        &edit_with(&repaired, &["--split-cell", &cell(&repaired, "B")]),
    );
    assert_eq!(row_span(&dir.join("out.hwpx"), "B"), 1);
}

#[test]
fn repair_of_a_merge_then_split_edit_works() {
    let dir = scratch("repair-merge-split");
    let input = old_gap(&dir, false);
    let batch = |input: &Path| {
        let (row, left) = address_of(input, "c");
        let (_, right) = address_of(input, "d");
        edit_with(
            input,
            &[
                "--merge-cells",
                &format!("0:{row}:{left}:{row}:{right}"),
                "--split-cell",
                &format!("0:{row}:{left}"),
            ],
        )
    };
    assert_split_route(&refused(&dir, &batch(&input)));
    succeeds(&dir, &batch(&new_file_by_hand(&dir, &input, false)));
}

#[test]
fn repair_of_a_split_cell_ops_edit_works() {
    let dir = scratch("repair-split-ops");
    let input = old_gap(&dir, false);
    let title = json!({"op": "set_meta", "key": "title", "value": "probe"});
    let batch = |input: &Path, operations: Value| {
        std::fs::write(dir.join("ops.json"), operations.to_string()).unwrap();
        edit_with(input, &["--ops", "ops.json"])
    };
    let (row, col) = address_of(&input, "A");
    let split = json!({"op": "split_cell", "table": 0, "row": row, "col": col});
    assert_split_route(&refused(&dir, &batch(&input, json!([split, title]))));
    let repaired = new_file_by_hand(&dir, &input, false);
    assert_eq!(row_span(&repaired, "A"), 1, "the split is made");
    succeeds(&dir, &batch(&repaired, json!([title])));
}

#[test]
fn repair_described_by_validate_works() {
    for formula in [false, true] {
        let dir = scratch(&format!("repair-validate-{formula}"));
        let input = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let (ok, report) = validated(&input);
        assert!(!ok, "{report}");
        let error = report
            .lines()
            .find(|line| line.contains("rowCnt"))
            .unwrap_or_else(|| panic!("the table is reported: {report}"));
        if formula {
            assert_describes(error, BY_HAND);
            new_file_by_hand(&dir, &input, false);
        } else {
            assert_describes(error, CONVERT);
            new_file(&dir, &input, false);
        }
    }
}

/// The staged-output check covers what the HWPX writer emitted. A DOCX or ODT is not one, whatever
/// its name.
#[test]
fn docx_and_odt_with_an_hwpx_name_are_published() {
    let dir = scratch("foreign-package");
    new_from(&dir, "Body.\n", "in.hwpx");
    succeeds(&dir, &words(&[&"convert", &"in.hwpx", &"-o", &"in.hwp"]));
    for format in ["docx", "odt"] {
        let out = format!("out-{format}.hwpx");
        succeeds(
            &dir,
            &words(&[&"convert", &"in.hwp", &"--to", &format, &"-o", &out]),
        );
        assert!(dir.join(out).exists());
    }
}

fn tool_text(response: &Value) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("a tool result: {response}"))
        .to_owned()
}

fn mcp_succeeds(dir: &Path, tool: &str, arguments: Value) {
    let response = mcp_call(dir, tool, arguments);
    assert_eq!(response["result"]["isError"], false, "{tool}: {response}");
}

fn mcp_refused(dir: &Path, tool: &str, arguments: Value) -> String {
    let response = mcp_call(dir, tool, arguments);
    assert_eq!(response["result"]["isError"], true, "{tool}: {response}");
    let refusal = tool_text(&response);
    assert!(
        !refusal.contains("`convert`") && !refusal.contains("`new --from`"),
        "an MCP client runs tools, not CLI commands: {refusal}"
    );
    refusal
}

const MCP_CONVERT: &[&str] = &[
    COPY,
    "`hwp_put_file`",
    "`hwp_convert`",
    "`strict`",
    "새 .hwpx 파일",
    "새 파일",
];

fn mcp_retitle(dir: &Path, input: &Path) -> Value {
    json!({"input": input, "output": dir.join("out.hwpx"),
        "set_meta": [{"key": "title", "value": "probe"}]})
}

#[test]
fn mcp_repair_of_a_plain_input_works() {
    let dir = scratch("mcp-plain");
    let input = old_gap(&dir, false);
    let refusal = mcp_refused(&dir, "hwp_edit", mcp_retitle(&dir, &input));
    assert_describes(&refusal, MCP_CONVERT);
    let copy = regular_copy(&dir, &input);
    let convert = json!({"input": copy, "output": dir.join(NEW), "strict": false});
    mcp_succeeds(&dir, "hwp_convert", convert);
    mcp_succeeds(&dir, "hwp_edit", mcp_retitle(&dir, &checked(&dir)));
}

/// The refusal names the table, and `allow_partial` does not get past it.
#[test]
fn mcp_fill_with_allow_partial_refuses_a_covered_row_input() {
    let dir = scratch("mcp-fill");
    let input = old_gap_with(&dir, false, "{{name}}");
    let output = dir.join("out.hwpx");
    for forms in [false, true] {
        std::fs::write(&output, b"existing destination").unwrap();
        let refusal = mcp_refused(
            &dir,
            "hwp_fill",
            json!({"input": input, "output": output, "forms": forms, "allow_partial": true,
                "values": {"name": "Kim", "missing": "x"}}),
        );
        assert!(refusal.contains("구역 0 문단 1"), "the table: {refusal}");
        assert_describes(&refusal, MCP_CONVERT);
        assert_eq!(std::fs::read(&output).unwrap(), b"existing destination");
    }
}

/// The second input is damaged: the refusal names that input, and neither the output nor the
/// preservation ledger changes.
#[test]
fn mcp_merge_refuses_a_covered_row_second_input() {
    let dir = scratch("mcp-merge");
    let damaged = old_gap(&dir, false);
    let sound = new_from(&dir, "Sound.\n", "sound.hwpx");
    let output = dir.join("out.hwpx");
    let ledger = dir.join("loss.json");
    std::fs::write(&output, b"existing destination").unwrap();
    std::fs::write(&ledger, b"existing ledger").unwrap();
    let refusal = mcp_refused(
        &dir,
        "hwp_merge",
        json!({"inputs": [sound, damaged], "output": output, "loss_report": ledger}),
    );
    assert!(
        refusal.contains("입력 2: 구역 0 문단 1"),
        "the damaged input and its table: {refusal}"
    );
    assert_describes(&refusal, MCP_CONVERT);
    assert_eq!(std::fs::read(&output).unwrap(), b"existing destination");
    assert_eq!(std::fs::read(&ledger).unwrap(), b"existing ledger");
}

#[test]
fn mcp_repair_of_a_password_protected_input_works() {
    for formula in [false, true] {
        let dir = scratch(&format!("mcp-password-{formula}"));
        let plain = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = protect(&dir, &plain);
        let parts = dir.join("parts");
        let refusal = mcp_refused(
            &dir,
            "hwp_split",
            json!({"input": input, "out_dir": parts, "password": PASSWORD}),
        );
        assert_describes(&refusal, MCP_CONVERT);
        assert_describes(&refusal, &["`password`", "평문"]);
        let copy = regular_copy(&dir, &input);
        let from_input = |output: &str| {
            json!({"input": copy, "output": dir.join(output), "strict": false,
                "password": PASSWORD})
        };
        if formula {
            assert_describes(&refusal, &["새 .hwp 파일", "한글에서"]);
            mcp_succeeds(&dir, "hwp_convert", from_input("manual.hwp"));
            fix_in_hangul(&dir, "manual.hwp");
            let copy = json!({"input": dir.join("manual.hwp"), "output": dir.join(NEW),
                "strict": false});
            mcp_succeeds(&dir, "hwp_convert", copy);
        } else {
            mcp_succeeds(&dir, "hwp_convert", from_input(NEW));
        }
        mcp_succeeds(
            &dir,
            "hwp_split",
            json!({"input": checked(&dir), "out_dir": parts}),
        );
    }
}
