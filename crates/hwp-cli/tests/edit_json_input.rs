//! #955: JSON IR edits can produce JSON or Markdown, never native output.
#[path = "common/temp_path.rs"]
mod temp_path;

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use temp_path::TempPath;

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}

fn fixture(name: &str) -> TempPath {
    let dir = TempPath::new("edit-json-input", name);
    fs::create_dir_all(&*dir).unwrap();
    let doc = hwp_convert::from_markdown("anchor\n\n| Name |\n| --- |\n| original |\n");
    hwpx::write_document(&doc, &dir.join("source.hwpx")).unwrap();
    let out = run(&dir, &["convert", "source.hwpx", "-o", "input.json"]);
    assert!(out.status.success(), "{out:?}");
    let ops = json!([{"op":"replace","address":{"at":{"section":0,"paragraph":0}},"from":"anchor","to":"edited"}]);
    fs::write(dir.join("ops.json"), ops.to_string()).unwrap();
    dir
}

fn assert_refused_report(dir: &Path) {
    let file = dir.join("report.json");
    let report: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(report["applied_count"], 0, "{report}");
    assert_eq!(report["ops"], json!([]), "{report}");
    assert!(report["refusal"].is_object(), "{report}");
    fs::remove_file(file).unwrap();
}

const EDITS: [[&str; 2]; 3] = [
    ["--replace", "anchor=>edited"],
    ["--set-cell", "0:0:0=edited"],
    ["--ops", "ops.json"],
];

#[test]
fn native_output_refused_before_any_edit() {
    let dir = fixture("native");
    let mut missed = Vec::new();
    for file in ["out.hwpx", "out.hwp"] {
        for edit in EDITS {
            for extra in [None, Some("--dry-run"), Some("--verify")] {
                for exists in [false, true] {
                    let dest = dir.join(file);
                    if exists {
                        fs::write(&dest, b"existing").unwrap();
                    }
                    let mut args =
                        vec!["edit", "input.json", "-o", file, "--report", "report.json"];
                    args.extend(edit);
                    args.extend(extra);
                    let out = run(&dir, &args);
                    let msg = String::from_utf8_lossy(&out.stderr);
                    if out.status.success()
                        || !msg.contains("JSON IR")
                        || !msg.contains("new --from")
                    {
                        missed.push(format!("{args:?} existing={exists}: {msg}"));
                    } else {
                        assert_refused_report(&dir);
                        if exists {
                            assert_eq!(fs::read(&dest).unwrap(), b"existing");
                        } else {
                            assert!(!dest.exists());
                        }
                    }
                    if dest.exists() {
                        fs::remove_file(dest).unwrap();
                    }
                }
            }
        }
    }
    assert!(
        missed.is_empty(),
        "missing native refusal: {}",
        missed.join("\n")
    );
}

#[test]
fn json_and_markdown_remain_editable() {
    let dir = fixture("text");
    for edit in EDITS {
        for file in ["out.json", "out.md", "out.markdown"] {
            let out = run(&dir, &["edit", "input.json", "-o", file, edit[0], edit[1]]);
            assert!(out.status.success(), "{edit:?} {file}: {out:?}");
            let text = fs::read_to_string(dir.join(file)).unwrap();
            let md = if file.ends_with(".json") {
                hwp_convert::to_markdown(&hwp_convert::from_json(&text).unwrap())
            } else {
                text
            };
            assert!(md.contains("edited"), "{edit:?} {file}: {md}");
        }
    }
}

#[test]
fn native_bytes_with_json_name_do_not_get_the_ir_refusal() {
    let dir = fixture("renamed");
    for file in ["source.hwpx", "source.hwp"] {
        if file.ends_with(".hwp") {
            let out = run(&dir, &["convert", "source.hwpx", "-o", file]);
            assert!(out.status.success(), "{out:?}");
        }
        fs::copy(dir.join(file), dir.join("renamed.json")).unwrap();
        for dest in ["out.hwpx", "out.hwp"] {
            let out = run(
                &dir,
                &[
                    "edit",
                    "renamed.json",
                    "-o",
                    dest,
                    "--replace",
                    "anchor=>edited",
                ],
            );
            assert!(
                !String::from_utf8_lossy(&out.stderr).contains("new --from"),
                "{out:?}"
            );
        }
    }
}

#[test]
fn mcp_names_its_own_creation_tool() {
    let dir = fixture("mcp");
    for file in ["out.hwpx", "out.hwp"] {
        let dest = dir.join(file);
        fs::write(&dest, b"existing").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["mcp", "--root"])
            .arg(&*dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"hwp_edit","arguments":{
                "input":dir.join("input.json"),"output":dest,"report":dir.join("report.json"),
                "set_cell":[{"table":0,"row":0,"col":0,"text":"edited"}]
            }}}),
        ] {
            writeln!(stdin, "{message}").unwrap();
        }
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        let reply = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap())
            .find(|r| r["id"] == 2)
            .unwrap();
        let result = &reply["result"];
        assert_eq!(result["isError"], true, "{reply}");
        let msg = result["content"][0]["text"].as_str().unwrap();
        assert!(
            msg.contains("JSON IR") && msg.contains("hwp_new") && !msg.contains("--from"),
            "{msg}"
        );
        assert_refused_report(&dir);
        assert_eq!(fs::read(dest).unwrap(), b"existing");
    }
}
