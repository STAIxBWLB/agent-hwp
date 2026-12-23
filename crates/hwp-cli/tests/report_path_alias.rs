//! #900: a report path that names the input or the output is refused before anything is written.
//!
//! Every test compares the bytes of the files on disk first: that is the assertion that fails
//! without the check, because the report replaces the document.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

#[path = "common/temp_path.rs"]
mod temp_path;

struct Fixture {
    dir: temp_path::TempPath,
    document: Vec<u8>,
}

impl Fixture {
    /// `in.hwpx` and an existing `out.hwpx`, both holding the same document.
    fn new(name: &str) -> Self {
        let dir = temp_path::TempPath::new("hwp-cli-report-alias", name);
        let _ = std::fs::remove_dir_all(&*dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("in.md"), "# 제목\n\n본문 010-2468-1357\n").unwrap();
        let made = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&*dir)
            .args(["new", "--from", "in.md", "-o", "in.hwpx"])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        std::fs::copy(dir.join("in.hwpx"), dir.join("out.hwpx")).unwrap();
        let document = std::fs::read(dir.join("in.hwpx")).unwrap();
        Self { dir, document }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&*self.dir)
            .args(args)
            .output()
            .unwrap()
    }

    fn assert_documents_unchanged(&self) {
        for name in ["in.hwpx", "out.hwpx"] {
            assert!(
                std::fs::read(self.path(name)).unwrap() == self.document,
                "{name} was replaced"
            );
        }
    }

    /// Runs `args`, which must be refused with both argument names and no file changed.
    /// `absent` names the files the run may not create.
    fn refuses(&self, args: &[&str], names: [&str; 2], absent: &[&str]) {
        let run = self.run(args);
        self.assert_documents_unchanged();
        for name in absent {
            assert!(!self.path(name).exists(), "{args:?} wrote {name}");
        }
        assert!(!run.status.success(), "{args:?} succeeded");
        let stderr = String::from_utf8_lossy(&run.stderr);
        for name in names {
            assert!(stderr.contains(name), "{args:?} must name {name}: {stderr}");
        }
    }
}

#[test]
fn edit_success_refuses_a_report_on_the_output() {
    Fixture::new("edit-success").refuses(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "out.hwpx",
            "--set-meta",
            "title=x",
            "--report",
            "out.hwpx",
        ],
        ["--report", "-o"],
        &[],
    );
}

#[test]
fn edit_refusal_refuses_a_report_on_the_output() {
    Fixture::new("edit-refusal").refuses(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "out.hwpx",
            "--set-cell",
            "9:0:0=x",
            "--report",
            "out.hwpx",
        ],
        ["--report", "-o"],
        &[],
    );
}

#[test]
fn edit_refuses_a_report_on_the_input() {
    Fixture::new("edit-input").refuses(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "other.hwpx",
            "--set-meta",
            "title=x",
            "--report",
            "in.hwpx",
        ],
        ["--report", "INPUT"],
        &["other.hwpx"],
    );
}

#[test]
fn edit_compares_resolved_paths() {
    let fixture = Fixture::new("edit-spelling");
    let absolute = fixture.path("in.hwpx");
    for report in [absolute.to_str().unwrap(), "./in.hwpx", "sub/../in.hwpx"] {
        fixture.refuses(
            &[
                "edit",
                "in.hwpx",
                "-o",
                "other.hwpx",
                "--set-meta",
                "title=x",
                "--report",
                report,
            ],
            ["--report", "INPUT"],
            &["other.hwpx"],
        );
    }
    // Neither spelling exists yet.
    fixture.refuses(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "new.hwpx",
            "--set-meta",
            "title=x",
            "--report",
            "sub/../new.hwpx",
        ],
        ["--report", "-o"],
        &["new.hwpx"],
    );
}

#[cfg(unix)]
#[test]
fn edit_follows_a_symlinked_directory() {
    let fixture = Fixture::new("edit-symlink");
    std::os::unix::fs::symlink(&*fixture.dir, fixture.path("link")).unwrap();
    fixture.refuses(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "new.hwpx",
            "--set-meta",
            "title=x",
            "--report",
            "link/new.hwpx",
        ],
        ["--report", "-o"],
        &["new.hwpx"],
    );
}

#[test]
fn edit_dry_run_refuses_a_report_on_a_document() {
    let fixture = Fixture::new("edit-dry-run");
    for (report, name) in [("in.hwpx", "INPUT"), ("out.hwpx", "-o")] {
        fixture.refuses(
            &[
                "edit",
                "in.hwpx",
                "-o",
                "out.hwpx",
                "--set-meta",
                "title=x",
                "--dry-run",
                "--report",
                report,
            ],
            ["--report", name],
            &[],
        );
    }
}

/// A valid ops file, and one that is refused while loading, before a plan exists.
#[test]
fn edit_ops_refuses_a_report_on_a_document_or_the_ops_file() {
    let fixture = Fixture::new("edit-ops");
    let valid = r#"[{"op":"set_meta","key":"title","value":"x"}]"#;
    for ops in [valid, "not json"] {
        std::fs::write(fixture.path("ops.json"), ops).unwrap();
        for (report, name) in [
            ("in.hwpx", "INPUT"),
            ("out.hwpx", "-o"),
            ("ops.json", "--ops"),
        ] {
            let args = [
                "edit", "in.hwpx", "-o", "out.hwpx", "--ops", "ops.json", "--report", report,
            ];
            let run = fixture.run(&args);
            fixture.assert_documents_unchanged();
            assert_eq!(
                std::fs::read_to_string(fixture.path("ops.json")).unwrap(),
                ops
            );
            assert!(!run.status.success(), "{args:?}");
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(
                stderr.contains("--report") && stderr.contains(name),
                "{stderr}"
            );
        }
    }
}

#[test]
fn edit_still_writes_a_separate_report() {
    let fixture = Fixture::new("edit-control");
    let run = fixture.run(&[
        "edit",
        "in.hwpx",
        "-o",
        "other.hwpx",
        "--set-meta",
        "title=x",
        "--report",
        "report.json",
    ]);
    assert!(run.status.success(), "{run:?}");
    let report: Value =
        serde_json::from_slice(&std::fs::read(fixture.path("report.json")).unwrap()).unwrap();
    assert_eq!(report["contract"], "hwp-edit-report-v1");
    assert!(fixture.path("other.hwpx").exists());
}

fn mcp_edit(root: &Path, arguments: Value) -> Value {
    use std::io::{BufRead as _, Write as _};
    let mut child = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("mcp")
        .arg("--root")
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2024-11-05","capabilities":{},
            "clientInfo":{"name":"t","version":"0"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
            "name":"hwp_edit","arguments":arguments}}),
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    stdin.flush().unwrap();
    let reply = std::io::BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|line| serde_json::from_str::<Value>(&line.unwrap()).unwrap())
        .find(|value| value["id"] == 2)
        .expect("a tools/call response");
    drop(stdin);
    let _ = child.wait();
    reply
}

#[test]
fn mcp_edit_refuses_a_report_on_a_document() {
    let fixture = Fixture::new("mcp-edit");
    // Without the check the first request succeeds and the second is refused by the edit itself
    // (table 9 does not exist); both write the report over the document.
    for request in [
        json!({"set_meta": [{"key": "title", "value": "x"}]}),
        json!({"set_cell": [{"table": 9, "row": 0, "col": 0, "text": "x"}]}),
    ] {
        for (report, name) in [("in.hwpx", "input"), ("out.hwpx", "output")] {
            let mut arguments = request.clone();
            arguments["input"] = json!(fixture.path("in.hwpx"));
            arguments["output"] = json!(fixture.path("out.hwpx"));
            arguments["report"] = json!(fixture.path(report));
            let reply = mcp_edit(&fixture.dir, arguments);
            fixture.assert_documents_unchanged();
            assert_eq!(reply["result"]["isError"], true, "{reply}");
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            assert!(
                text.contains("report 경로가") && text.contains(name),
                "{text}"
            );
        }
    }
}

/// The other commands with a report path share the check: on the input, and on an output that
/// does not exist yet and is spelled differently.
#[test]
fn redact_refuses_an_aliased_report() {
    let fixture = Fixture::new("redact");
    for (report, name) in [("in.hwpx", "INPUT"), ("sub/../new.hwpx", "-o")] {
        fixture.refuses(
            &["redact", "in.hwpx", "-o", "new.hwpx", "--report", report],
            ["--report", name],
            &["new.hwpx"],
        );
    }
}

#[test]
fn render_refuses_an_aliased_report_and_layout() {
    let fixture = Fixture::new("render");
    for flag in ["--report", "--layout-json"] {
        for (report, name) in [("in.hwpx", "INPUT"), ("sub/../new.svg", "-o")] {
            fixture.refuses(
                &["render", "in.hwpx", "-o", "new.svg", flag, report],
                [flag, name],
                &["new.svg"],
            );
        }
    }
    fixture.refuses(
        &[
            "render",
            "in.hwpx",
            "-o",
            "new.svg",
            "--report",
            "r.json",
            "--layout-json",
            "./r.json",
        ],
        ["--layout-json", "--report"],
        &["new.svg", "r.json"],
    );
}

#[cfg(unix)]
#[test]
fn render_follows_a_symlinked_directory() {
    let fixture = Fixture::new("render-symlink");
    std::os::unix::fs::symlink(&*fixture.dir, fixture.path("link")).unwrap();
    fixture.refuses(
        &[
            "render",
            "in.hwpx",
            "-o",
            "new.svg",
            "--report",
            "link/new.svg",
        ],
        ["--report", "-o"],
        &["new.svg"],
    );
}

#[test]
fn convert_refuses_an_aliased_loss_report() {
    let fixture = Fixture::new("convert");
    for (report, name) in [("in.hwpx", "INPUT"), ("sub/../new.hwp", "-o")] {
        fixture.refuses(
            &[
                "convert",
                "in.hwpx",
                "-o",
                "new.hwp",
                "--loss-report",
                report,
            ],
            ["--loss-report", name],
            &["new.hwp"],
        );
    }
}

#[test]
fn merge_refuses_an_aliased_loss_report() {
    let fixture = Fixture::new("merge");
    for (report, name) in [
        ("in.hwpx", "INPUT"),
        ("out.hwpx", "INPUT"),
        ("sub/../new.hwpx", "-o"),
    ] {
        fixture.refuses(
            &[
                "merge",
                "in.hwpx",
                "out.hwpx",
                "-o",
                "new.hwpx",
                "--loss-report",
                report,
            ],
            ["--loss-report", name],
            &["new.hwpx"],
        );
    }
}

#[test]
fn split_refuses_an_aliased_loss_report() {
    let fixture = Fixture::new("split");
    for (report, name) in [("in.hwpx", "INPUT"), ("sub/../parts", "--out-dir")] {
        fixture.refuses(
            &[
                "split",
                "in.hwpx",
                "--out-dir",
                "parts",
                "--loss-report",
                report,
            ],
            ["--loss-report", name],
            &["parts"],
        );
    }
}
