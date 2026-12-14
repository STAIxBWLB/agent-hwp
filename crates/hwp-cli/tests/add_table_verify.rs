use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use hwp_model::{Control, Document};
use serde_json::{Value, json};

fn hwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "hwp871-add-table-verify-{}-{label}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn source_document() -> Document {
    hwp_convert::from_markdown("First anchor.\n\nSecond anchor.\n")
}

fn write_input(document: &Document, path: &Path) {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("hwp") => {
            hwp5::write_document(document, path, &hwp5::WriteOptions::default()).unwrap();
        }
        Some("hwpx") => {
            hwpx::write_document(document, path).unwrap();
        }
        extension => panic!("unexpected input extension: {extension:?}"),
    }
}

fn add_two_tables(input: &Path, output: &Path, verify: bool) -> Output {
    let mut command = hwp();
    command.arg("edit").arg(input).arg("-o").arg(output).args([
        "--add-table",
        r#"First anchor.=>[["A","B"],["1","2"]]"#,
        "--add-table",
        r#"Second anchor.=>[["C","D"],["3","4"]]"#,
    ]);
    if verify {
        command.arg("--verify");
    }
    command.output().unwrap()
}

fn assert_two_tables(path: &Path) {
    let document = hwp5::read_document(path).unwrap().document;
    let count = document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter(|control| matches!(control, Control::Table(_)))
        .count();
    assert_eq!(count, 2, "both requested tables must be written");
}

fn assert_add_table_verify(input_extension: &str, label: &str) {
    let temp = TempDir::new(label);
    let input = temp.path(&format!("input.{input_extension}"));
    write_input(&source_document(), &input);
    let without_verify = temp.path("without-verify.hwp");
    let with_verify = temp.path("with-verify.hwp");

    let baseline = add_two_tables(&input, &without_verify, false);
    assert!(
        baseline.status.success(),
        "add-table without verify failed: {}",
        String::from_utf8_lossy(&baseline.stderr)
    );
    let verified = add_two_tables(&input, &with_verify, true);
    assert!(
        verified.status.success(),
        "add-table --verify must accept the HWP writer's own table placement from {input_extension} input: {}",
        String::from_utf8_lossy(&verified.stderr)
    );
    assert_eq!(
        std::fs::read(&without_verify).unwrap(),
        std::fs::read(&with_verify).unwrap(),
        "--verify must not change the written HWP bytes"
    );
    assert_two_tables(&with_verify);
}

#[test]
fn add_table_verify_accepts_hwp_input_and_preserves_bytes() {
    assert_add_table_verify("hwp", "hwp-input");
}

#[test]
fn add_table_verify_accepts_hwpx_input_and_preserves_bytes() {
    assert_add_table_verify("hwpx", "hwpx-input");
}

#[test]
fn mcp_hwp_edit_verify_accepts_added_tables_and_preserves_bytes() {
    let temp = TempDir::new("mcp");
    let input = temp.path("input.hwp");
    let cli_output = temp.path("cli-output.hwp");
    let mcp_output = temp.path("mcp-output.hwp");
    write_input(&source_document(), &input);

    let baseline = add_two_tables(&input, &cli_output, false);
    assert!(
        baseline.status.success(),
        "CLI baseline failed: {}",
        String::from_utf8_lossy(&baseline.stderr)
    );

    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "hwp_edit",
            "arguments": {
                "input": input,
                "output": mcp_output,
                "add_table": [
                    {"anchor": "First anchor.", "rows": [["A", "B"], ["1", "2"]]},
                    {"anchor": "Second anchor.", "rows": [["C", "D"], ["3", "4"]]}
                ],
                "verify": true
            }
        }
    });
    let mut child = hwp()
        .arg("mcp")
        .arg("--root")
        .arg(&temp.0)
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
    assert!(
        response.status.success(),
        "MCP server exited unsuccessfully: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    let response: Value = serde_json::from_slice(&response.stdout).unwrap();
    assert_eq!(
        response["result"]["isError"], false,
        "MCP hwp_edit --verify must accept its HWP output: {response}"
    );
    assert_eq!(
        std::fs::read(&cli_output).unwrap(),
        std::fs::read(&mcp_output).unwrap(),
        "MCP verification must not change the output bytes"
    );
    assert_two_tables(&mcp_output);
}
