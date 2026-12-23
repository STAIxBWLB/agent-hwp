//! #904: the repair a covered-row refusal prints works on the input it was printed for.
//!
//! Every test takes the steps from the refusal itself, fills the named placeholders, runs each
//! command and repeats the refused operation on the result. Saving in Hangul is the one manual
//! step. `save_in_hangul` stands in for it by giving the empty row a cell in the `.hwp` copy.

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

#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// `ahwp <arguments>`, printed in backquotes.
    Command(String),
    /// An MCP tool call, printed in backquotes as `<tool> <JSON arguments>`.
    Tool(String, String),
    /// Saving in Hangul.
    Manual,
}

/// The steps of a refusal in printed order. A command name without arguments is a mention.
fn steps(refusal: &str) -> Vec<Step> {
    // The text before the repair explains why; it may name Hancom and saving too.
    let refusal = ["해결:", "Repair:"]
        .iter()
        .find_map(|start| refusal.split_once(start))
        .map_or(refusal, |(_, repair)| repair);
    let mut steps = Vec::new();
    for (index, part) in refusal.split('`').enumerate() {
        if index % 2 == 0 {
            let korean = part.contains("한글에서") && part.contains("저장");
            let english = part.contains("in Hancom") && part.contains("save");
            if korean || english {
                steps.push(Step::Manual);
            }
        } else if let Some(arguments) = part.strip_prefix("ahwp ") {
            if arguments.contains(' ') {
                steps.push(Step::Command(arguments.to_owned()));
            }
        } else if part.starts_with("hwp_")
            && let Some((tool, arguments)) = part.split_once(' ')
        {
            steps.push(Step::Tool(tool.to_owned(), arguments.to_owned()));
        }
    }
    steps
}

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

fn output_of(arguments: &[String]) -> Option<String> {
    let at = arguments.iter().position(|argument| argument == "-o")?;
    arguments.get(at + 1).cloned()
}

/// What Hangul does in the manual step, as far as the table is concerned: every row owns a cell.
fn save_in_hangul(dir: &Path, name: &str) {
    assert!(
        name.ends_with(".hwp"),
        "Hangul opens the .hwp form of such a table only: {name}"
    );
    let arguments = words(&[
        &"edit",
        &name,
        &"-o",
        &"saved.hwp",
        &"--split-cell",
        &"0:0:0",
    ]);
    succeeds(dir, &arguments);
    std::fs::rename(dir.join("saved.hwp"), dir.join(name)).unwrap();
}

/// Runs every printed step on `input` and returns the file the last command wrote. The steps may
/// name the input, the copy and nothing else: the caller's own options are never a placeholder.
fn repair(dir: &Path, refusal: &str, input: &Path) -> PathBuf {
    let steps = steps(refusal);
    let mut result: Option<String> = None;
    for (index, step) in steps.iter().enumerate() {
        match step {
            Step::Command(line) => {
                let mut arguments = Vec::new();
                for word in line.split_whitespace() {
                    if ["<입력>", "<input>", "<reference>"].contains(&word) {
                        arguments.push(input.to_str().unwrap().to_owned());
                    } else if ["<사본>.hwp", "<copy>.hwp"].contains(&word) {
                        arguments.push("copy.hwp".to_owned());
                    } else {
                        arguments.push(word.to_owned());
                    }
                }
                let left = arguments
                    .iter()
                    .find(|argument| argument.contains('<') || argument.contains("..."));
                assert_eq!(left, None, "every placeholder has a value: `ahwp {line}`");
                succeeds(dir, &arguments);
                result = output_of(&arguments).or(result);
            }
            // The last manual step (line layout) leaves the repaired file as the result.
            Step::Manual if index + 1 == steps.len() => {}
            Step::Manual => save_in_hangul(dir, result.as_deref().expect("a copy to save")),
            Step::Tool(..) => panic!("the CLI prints CLI commands: {step:?}"),
        }
    }
    let result = result.unwrap_or_else(|| panic!("the refusal prints a command: {refusal}"));
    assert!(
        result.ends_with(".hwpx"),
        "the repair ends in .hwpx: {result}"
    );
    let path = dir.join(result);
    let (ok, report) = validated(&path);
    assert!(ok, "the repaired file validates: {report}");
    path
}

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
                if ["repaired.hwpx", "<사본>", "<copy>"]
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

fn has_manual_step(refusal: &str) -> bool {
    steps(refusal).contains(&Step::Manual)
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
fn repair_of_a_plain_input_runs() {
    let dir = scratch("repair-plain");
    let input = old_gap(&dir, false);
    let refusal = refused(&dir, &retitle(&input));
    assert!(!dir.join("out.hwpx").exists());
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &retitle(&repaired));
}

#[test]
fn repair_of_a_password_protected_input_runs() {
    let dir = scratch("repair-password");
    let input = protect(&dir, &old_gap(&dir, false));
    let refusal = refused(&dir, &split(&input, &["--password-stdin"]));
    assert!(refusal.contains("평문"), "the copy is plaintext: {refusal}");
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &split(&repaired, &[]));
}

#[test]
fn repair_of_a_formula_input_runs() {
    let dir = scratch("repair-formula");
    let input = gap_formula(&dir);
    let refusal = refused(&dir, &retitle(&input));
    assert!(has_manual_step(&refusal), "{refusal}");
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &retitle(&repaired));
}

#[test]
fn repair_of_a_password_protected_formula_input_runs() {
    let dir = scratch("repair-password-formula");
    let input = protect(&dir, &gap_formula(&dir));
    let refusal = refused(&dir, &split(&input, &["--password-stdin"]));
    assert!(has_manual_step(&refusal), "{refusal}");
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &split(&repaired, &[]));
}

#[test]
fn repair_of_a_json_ir_input_runs() {
    let dir = scratch("repair-json");
    let input = json_ir(&dir, &old_gap(&dir, false));
    let refusal = refused(&dir, &retitle(&input));
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &retitle(&repaired));
}

#[test]
fn repair_of_a_json_ir_formula_input_runs() {
    let dir = scratch("repair-json-formula");
    let input = json_ir(&dir, &gap_formula(&dir));
    let refusal = refused(&dir, &retitle(&input));
    assert!(has_manual_step(&refusal), "{refusal}");
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &retitle(&repaired));
}

/// An `.hwp` input written to `.hwpx` is refused as well.
#[test]
fn repair_of_an_hwp_input_runs() {
    for formula in [false, true] {
        let dir = scratch(&format!("repair-hwp-{formula}"));
        let source = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = dir.join("in.hwp");
        succeeds(&dir, &words(&[&"convert", &source, &"-o", &input]));
        let refusal = refused(&dir, &retitle(&input));
        assert_eq!(has_manual_step(&refusal), formula, "{refusal}");
        let repaired = repair(&dir, &refusal, &input);
        succeeds(&dir, &retitle(&repaired));
    }
}

/// A protected `.hwp`: `merge` refuses either table, `convert` the one with a formula.
#[test]
fn repair_of_a_password_protected_hwp_input_runs() {
    for formula in [false, true] {
        let dir = scratch(&format!("repair-hwp-password-{formula}"));
        let source = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = dir.join("in.hwp");
        succeeds(&dir, &words(&[&"convert", &source, &"-o", &input]));
        hwp5_encrypt::encrypt_hwp5(&input, PASSWORD);
        let other = new_from(&dir, "Other.\n", "other.hwpx");
        let merge = |input: &Path| words(&[&"merge", &other, &input, &"-o", &"out.hwpx"]);
        let mut arguments = merge(&input);
        arguments.push("--password-stdin".into());
        let refusal = refused(&dir, &arguments);
        let repaired = repair(&dir, &refusal, &input);
        succeeds(&dir, &merge(&repaired));
    }
}

/// `convert` and `new --from` refuse a formula table themselves; their repair is the same one.
#[test]
fn repair_printed_by_convert_and_new_runs() {
    let dir = scratch("repair-convert");
    let input = gap_formula(&dir);
    let convert = |input: &Path| words(&[&"convert", &input, &"-o", &"out.hwpx"]);
    let refusal = convert_refusal(&dir, &convert(&input));
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &convert(&repaired));

    let dir = scratch("repair-new");
    let input = json_ir(&dir, &gap_formula(&dir));
    let new = words(&[&"new", &"--from", &input, &"-o", &"out.hwpx"]);
    let refusal = convert_refusal(&dir, &new);
    repair(&dir, &refusal, &input);

    let dir = scratch("repair-convert-password");
    let input = protect(&dir, &gap_formula(&dir));
    let mut arguments = convert(&input);
    arguments.push("--password-stdin".into());
    let refusal = convert_refusal(&dir, &arguments);
    repair(&dir, &refusal, &input);
}

fn convert_refusal(dir: &Path, arguments: &[String]) -> String {
    let result = run_in(dir, arguments);
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    assert!(!result.status.success(), "{stderr}");
    assert!(stderr.contains("계산식 필드"), "{stderr}");
    stderr
}

/// Page mode reads the saved line layout, so the repair ends with a save in Hangul. After the
/// commands before it, the table no longer blocks the split.
#[test]
fn repair_of_a_page_split_runs() {
    let dir = scratch("repair-pages");
    let input = old_gap(&dir, false);
    let refusal = refused(&dir, &split(&input, &["--pages", "1"]));
    assert_eq!(steps(&refusal).last(), Some(&Step::Manual), "{refusal}");
    let repaired = repair(&dir, &refusal, &input);
    let retry = run_in(&dir, &split(&repaired, &["--pages", "1"]));
    let stderr = String::from_utf8_lossy(&retry.stderr);
    assert!(!stderr.contains("rowCnt"), "{stderr}");
}

#[test]
fn repair_of_a_range_split_runs() {
    let dir = scratch("repair-range");
    let input = old_gap(&dir, false);
    let range = |input: &Path| {
        split(
            input,
            &["--from", "at:0.0", "--source-sha256", &sha256(input)],
        )
    };
    let refusal = refused(&dir, &range(&input));
    assert!(
        refusal.contains("--source-sha256") && refusal.contains("앵커"),
        "{refusal}"
    );
    let repaired = repair(&dir, &refusal, &input);
    succeeds(&dir, &range(&repaired));
}

#[test]
fn repair_of_a_template_reference_runs() {
    for mode in ["reference_hwpx", "reference_regenerate"] {
        let dir = scratch(&format!("repair-template-{mode}"));
        let (template, data) = template_reference(&dir, mode);
        let fill = words(&[&"template", &template, &"--data", &data, &"-o", &"out.hwpx"]);
        let refusal = refused(&dir, &fill);
        let reference = dir.join("reference.hwpx");
        let repaired = repair(&dir, &refusal, &reference);
        std::fs::rename(repaired, &reference).unwrap();
        succeeds(&dir, &fill);
    }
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

/// The repair of an edit batch that splits a cell: the manual `.hwp` copy route, without the
/// caller's options. [`save_in_hangul`] splits cell `A` of the copy and leaves `B` merged, so a
/// batch that splits `A` has that split already and any other batch is rerun whole.
fn assert_split_route(refusal: &str) {
    for option in ["--split-cell", "split_cell", "--ops", "셀나누기"] {
        assert!(!refusal.contains(option), "{option} is printed: {refusal}");
    }
    let steps = steps(refusal);
    assert!(
        matches!(steps.as_slice(), [_, Step::Manual, _]),
        "write a copy, save it in Hangul, convert it: {steps:?}"
    );
    assert!(
        refusal.contains("이미 나눈 셀"),
        "the refusal says to leave out a split that is made: {refusal}"
    );
}

#[test]
fn repair_of_a_split_cell_edit_runs() {
    let dir = scratch("repair-split-cell");
    let input = old_gap(&dir, false);
    // The save in Hangul made the only split: nothing of the batch is left to run.
    let refusal = refused(
        &dir,
        &edit_with(&input, &["--split-cell", &cell(&input, "A")]),
    );
    let repaired = repair(&dir, &refusal, &input);
    assert_split_route(&refusal);
    assert_eq!(row_span(&repaired, "A"), 1, "the split is made");
    // It did not make this one: the batch is rerun whole.
    let refusal = refused(
        &dir,
        &edit_with(&input, &["--split-cell", &cell(&input, "B")]),
    );
    let repaired = repair(&dir, &refusal, &input);
    assert_eq!(row_span(&repaired, "B"), 2, "the merge is still there");
    succeeds(
        &dir,
        &edit_with(&repaired, &["--split-cell", &cell(&repaired, "B")]),
    );
    assert_eq!(row_span(&dir.join("out.hwpx"), "B"), 1);
}

#[test]
fn repair_of_a_merge_then_split_edit_runs() {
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
    let refusal = refused(&dir, &batch(&input));
    let repaired = repair(&dir, &refusal, &input);
    assert_split_route(&refusal);
    succeeds(&dir, &batch(&repaired));
}

#[test]
fn repair_of_a_split_cell_ops_edit_runs() {
    let dir = scratch("repair-split-ops");
    let input = old_gap(&dir, false);
    let title = json!({"op": "set_meta", "key": "title", "value": "probe"});
    let batch = |input: &Path, operations: Value| {
        std::fs::write(dir.join("ops.json"), operations.to_string()).unwrap();
        edit_with(input, &["--ops", "ops.json"])
    };
    let (row, col) = address_of(&input, "A");
    let split = json!({"op": "split_cell", "table": 0, "row": row, "col": col});
    let refusal = refused(&dir, &batch(&input, json!([split, title])));
    let repaired = repair(&dir, &refusal, &input);
    assert_split_route(&refusal);
    assert_eq!(row_span(&repaired, "A"), 1, "the split is made");
    succeeds(&dir, &batch(&repaired, json!([title])));
}

/// `edit` takes no password, so an encrypted input is refused before its tables are read. The
/// plaintext `.hwp` copy the user makes to edit it keeps the row and gets the same route.
#[test]
fn repair_of_a_split_cell_edit_of_a_protected_input_runs() {
    let dir = scratch("repair-split-password");
    let source = old_gap(&dir, false);
    let protected = protect(&dir, &source);
    let options = ["--split-cell", &cell(&source, "B")];
    let result = run_in(&dir, &edit_with(&protected, &options));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && stderr.contains("HWP_PASSWORD_REQUIRED_OR_INVALID"),
        "{stderr}"
    );
    assert!(!stderr.contains("해결:"), "no repair is printed: {stderr}");
    let input = dir.join("opened.hwp");
    let open = words(&[&"convert", &protected, &"-o", &input, &"--password-stdin"]);
    succeeds(&dir, &open);
    let refusal = refused(&dir, &edit_with(&input, &options));
    let repaired = repair(&dir, &refusal, &input);
    assert_split_route(&refusal);
    succeeds(
        &dir,
        &edit_with(&repaired, &["--split-cell", &cell(&repaired, "B")]),
    );
}

#[test]
fn repair_of_a_json_ir_split_cell_edit_runs() {
    let dir = scratch("repair-split-json");
    let source = old_gap(&dir, false);
    let input = json_ir(&dir, &source);
    let refusal = refused(
        &dir,
        &edit_with(&input, &["--split-cell", &cell(&source, "B")]),
    );
    let repaired = repair(&dir, &refusal, &input);
    assert_split_route(&refusal);
    succeeds(
        &dir,
        &edit_with(&repaired, &["--split-cell", &cell(&repaired, "B")]),
    );
}

#[test]
fn repair_printed_by_validate_runs() {
    for (name, formula) in [
        ("repair-validate", false),
        ("repair-validate-formula", true),
    ] {
        let dir = scratch(name);
        let input = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let (ok, report) = validated(&input);
        assert!(!ok, "{report}");
        repair(&dir, &report, &input);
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

/// Runs the tool calls an MCP refusal prints, in the same workspace.
fn repair_over_mcp(dir: &Path, refusal: &str, input: &Path) -> PathBuf {
    let steps = steps(refusal);
    let mut result: Option<PathBuf> = None;
    for step in &steps {
        match step {
            Step::Tool(tool, arguments) => {
                let mut arguments: Value = serde_json::from_str(arguments)
                    .unwrap_or_else(|error| panic!("{error}: {arguments}"));
                for (key, value) in arguments.as_object_mut().unwrap() {
                    let Some(text) = value.as_str().map(str::to_owned) else {
                        continue;
                    };
                    *value = match text.as_str() {
                        "<입력>" => json!(input),
                        "<암호>" => json!(PASSWORD),
                        "<입력 파일의 내용>" => {
                            json!(std::fs::read_to_string(input).unwrap())
                        }
                        name if ["input", "output"].contains(&key.as_str()) => {
                            json!(dir.join(name.replace("<사본>", "copy")))
                        }
                        other => panic!("a placeholder without a value: {other}"),
                    };
                }
                let output = arguments["output"].as_str().unwrap().to_owned();
                let response = mcp_call(dir, tool, arguments);
                assert_eq!(response["result"]["isError"], false, "{step:?}: {response}");
                result = Some(output.into());
            }
            Step::Manual => {
                let copy = result.as_deref().expect("a copy to save");
                save_in_hangul(dir, copy.file_name().unwrap().to_str().unwrap());
            }
            Step::Command(line) => panic!("an MCP client cannot run `ahwp {line}`"),
        }
    }
    let result = result.unwrap_or_else(|| panic!("the refusal prints a tool call: {refusal}"));
    let (ok, report) = validated(&result);
    assert!(ok, "the repaired file validates: {report}");
    result
}

fn mcp_repair_runs(name: &str, input: impl Fn(&Path) -> PathBuf) {
    let dir = scratch(name);
    let input = input(&dir);
    let edit = |input: &Path, output: &str| {
        json!({"input": input, "output": dir.join(output),
            "set_meta": [{"key": "title", "value": "probe"}]})
    };
    let response = mcp_call(&dir, "hwp_edit", edit(&input, "out.hwpx"));
    assert_eq!(response["result"]["isError"], true, "{response}");
    let repaired = repair_over_mcp(&dir, &tool_text(&response), &input);
    let response = mcp_call(&dir, "hwp_edit", edit(&repaired, "out.hwpx"));
    assert_eq!(response["result"]["isError"], false, "{response}");
}

#[test]
fn mcp_repair_of_a_plain_input_runs() {
    mcp_repair_runs("mcp-plain", |dir| old_gap(dir, false));
}

#[test]
fn mcp_repair_of_a_formula_input_runs() {
    mcp_repair_runs("mcp-formula", gap_formula);
}

#[test]
fn mcp_repair_of_a_json_ir_input_runs() {
    mcp_repair_runs("mcp-json", |dir| json_ir(dir, &old_gap(dir, false)));
}

#[test]
fn mcp_repair_of_a_split_cell_edit_runs() {
    for (name, json_input) in [("mcp-split", false), ("mcp-split-json", true)] {
        let dir = scratch(name);
        let source = old_gap(&dir, false);
        let input = if json_input {
            json_ir(&dir, &source)
        } else {
            source.clone()
        };
        let batch = |input: &Path, addresses: &[(u32, u32)]| {
            let splits: Vec<Value> = addresses
                .iter()
                .map(|(row, col)| json!({"table": 0, "row": row, "col": col}))
                .collect();
            json!({"input": input, "output": dir.join("out.hwpx"), "split_cell": splits})
        };
        let both = [address_of(&source, "A"), address_of(&source, "B")];
        let response = mcp_call(&dir, "hwp_edit", batch(&input, &both));
        assert_eq!(response["result"]["isError"], true, "{response}");
        let refusal = tool_text(&response);
        let repaired = repair_over_mcp(&dir, &refusal, &input);
        assert_split_route(&refusal);
        // The save in Hangul made the split of A; the one of B is still needed.
        assert_eq!(row_span(&repaired, "A"), 1);
        let rest = [address_of(&repaired, "B")];
        let response = mcp_call(&dir, "hwp_edit", batch(&repaired, &rest));
        assert_eq!(response["result"]["isError"], false, "{response}");
        assert_eq!(row_span(&dir.join("out.hwpx"), "B"), 1);
    }
}

#[test]
fn mcp_repair_of_a_password_protected_input_runs() {
    for (name, formula) in [("mcp-password", false), ("mcp-password-formula", true)] {
        let dir = scratch(name);
        let plain = if formula {
            gap_formula(&dir)
        } else {
            old_gap(&dir, false)
        };
        let input = protect(&dir, &plain);
        let parts = dir.join("parts");
        let response = mcp_call(
            &dir,
            "hwp_split",
            json!({"input": input, "out_dir": parts, "password": PASSWORD}),
        );
        assert_eq!(response["result"]["isError"], true, "{response}");
        let refusal = tool_text(&response);
        assert!(refusal.contains("평문"), "{refusal}");
        let repaired = repair_over_mcp(&dir, &refusal, &input);
        let response = mcp_call(
            &dir,
            "hwp_split",
            json!({"input": repaired, "out_dir": parts}),
        );
        assert_eq!(response["result"]["isError"], false, "{response}");
    }
}
