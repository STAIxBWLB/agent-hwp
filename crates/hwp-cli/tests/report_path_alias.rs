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
    mcp_tool(root, "hwp_edit", arguments)
}

fn mcp_tool(root: &Path, tool: &str, arguments: Value) -> Value {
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
            "name":tool,"arguments":arguments}}),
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

/// One name in two Unicode spellings. APFS treats them as one file; ext4 and NTFS as two.
const NFC_NAME: &str = "\u{d55c}\u{ae00}";
const NFD_NAME: &str = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}";

fn volume_folds_normalization(fixture: &Fixture) -> bool {
    let probe = fixture.path(&format!("probe-{NFC_NAME}"));
    std::fs::write(&probe, "x").unwrap();
    let folds = fixture.path(&format!("probe-{NFD_NAME}")).exists();
    std::fs::remove_file(probe).unwrap();
    folds
}

/// Runs `args` with `{o}` as a new output and `{r}` as its report, the same name in NFC and NFD.
/// Neither exists, so no path comparison can tell that the volume makes them one file: the output
/// must never hold the JSON report, and the run must fail with both names. Where the volume keeps
/// them apart, both files are written.
fn normalization_case(args: &[&str], extension: &str, names: [&str; 2]) {
    let fixture = Fixture::new(&format!("nfc-{}-{extension}{}", args[0], names[0]));
    let folds = volume_folds_normalization(&fixture);
    let output = format!("{NFC_NAME}.{extension}");
    let report = format!("{NFD_NAME}.{extension}");
    let args: Vec<&str> = args
        .iter()
        .map(|arg| match *arg {
            "{o}" => output.as_str(),
            "{r}" => report.as_str(),
            other => other,
        })
        .collect();
    let run = fixture.run(&args);
    fixture.assert_documents_unchanged();
    check_document(&fixture.path(&output), folds);
    let stderr = String::from_utf8_lossy(&run.stderr);
    if folds {
        assert!(!run.status.success(), "{args:?} succeeded");
        for name in names {
            assert!(stderr.contains(name), "{args:?} must name {name}: {stderr}");
        }
    } else {
        assert!(run.status.success(), "{args:?}: {stderr}");
        assert!(
            std::fs::read(fixture.path(&report))
                .unwrap()
                .starts_with(b"{")
        );
    }
}

#[test]
fn edit_keeps_a_new_output_the_volume_folds_with_the_report() {
    normalization_case(
        &[
            "edit",
            "in.hwpx",
            "-o",
            "{o}",
            "--set-meta",
            "title=x",
            "--report",
            "{r}",
        ],
        "hwpx",
        ["--report", "-o"],
    );
}

#[test]
fn redact_keeps_a_new_output_the_volume_folds_with_the_report() {
    normalization_case(
        &["redact", "in.hwpx", "-o", "{o}", "--report", "{r}"],
        "hwpx",
        ["--report", "-o"],
    );
}

#[test]
fn render_keeps_a_new_output_the_volume_folds_with_a_side_file() {
    for flag in ["--report", "--layout-json"] {
        for extension in ["svg", "png", "pdf"] {
            normalization_case(
                &["render", "in.hwpx", "-o", "{o}", flag, "{r}"],
                extension,
                [flag, "-o"],
            );
        }
    }
}

#[test]
fn convert_and_merge_keep_a_new_output_the_volume_folds_with_the_loss_report() {
    for extension in ["hwp", "hwpx", "md"] {
        normalization_case(
            &["convert", "in.hwpx", "-o", "{o}", "--loss-report", "{r}"],
            extension,
            ["--loss-report", "-o"],
        );
    }
    normalization_case(
        &[
            "merge",
            "in.hwpx",
            "out.hwpx",
            "-o",
            "{o}",
            "--loss-report",
            "{r}",
        ],
        "hwpx",
        ["--loss-report", "-o"],
    );
}

/// The layout is published first, so the render report must not replace it.
#[test]
fn render_keeps_a_new_layout_the_volume_folds_with_the_report() {
    let fixture = Fixture::new("nfc-side-files");
    let folds = volume_folds_normalization(&fixture);
    let layout = format!("{NFC_NAME}.json");
    let report = format!("{NFD_NAME}.json");
    let run = fixture.run(&[
        "render",
        "in.hwpx",
        "-o",
        "new.svg",
        "--layout-json",
        &layout,
        "--report",
        &report,
    ]);
    let written: Value =
        serde_json::from_slice(&std::fs::read(fixture.path(&layout)).unwrap()).unwrap();
    assert_ne!(
        written["contract"], "hwp-render-report-v1",
        "the layout was replaced"
    );
    assert_eq!(run.status.success(), !folds, "{run:?}");
    if folds {
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains("--layout-json") && stderr.contains("--report"),
            "{stderr}"
        );
    }
}

#[test]
fn mcp_edit_keeps_a_new_output_the_volume_folds_with_the_report() {
    let fixture = Fixture::new("nfc-mcp");
    let folds = volume_folds_normalization(&fixture);
    let output = fixture.path(&format!("{NFC_NAME}.hwpx"));
    let reply = mcp_edit(
        &fixture.dir,
        json!({
            "input": fixture.path("in.hwpx"), "output": output,
            "report": fixture.path(&format!("{NFD_NAME}.hwpx")),
            "set_meta": [{"key": "title", "value": "x"}],
        }),
    );
    assert!(
        std::fs::read(&output).unwrap().starts_with(b"PK"),
        "the output holds the report"
    );
    if folds {
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("report 경로가 output"), "{text}");
    } else {
        assert_ne!(reply["result"]["isError"], true, "{reply}");
    }
}

// On a folding volume a refusal may leave no document. Distinct names
// require a readable result, even if the report itself was written correctly.
fn check_document(output: &Path, folds: bool) {
    if folds && !output.try_exists().unwrap() {
        return;
    }
    let bytes = std::fs::read(output).expect("missing document");
    assert!(
        !bytes.is_empty() && !bytes.starts_with(b"{"),
        "{} holds no document",
        output.display()
    );
    match output.extension().and_then(|ext| ext.to_str()) {
        Some("hwpx") => {
            hwpx::read_document(output).unwrap();
        }
        Some("hwp") => {
            hwp5::read_document(output).unwrap();
        }
        Some("png") => assert!(bytes.starts_with(&[137, 80, 78, 71])),
        Some("pdf") => assert!(bytes.starts_with(b"%PDF")),
        Some("svg") => assert!(String::from_utf8(bytes).unwrap().contains("<svg")),
        Some("md") => assert!(String::from_utf8(bytes).unwrap().contains("010-2468-1357")),
        _ => panic!("unexpected extension"),
    }
}

#[test]
#[should_panic(expected = "missing document")]
fn distinct_names_require_a_published_document() {
    let fixture = Fixture::new("missing-output");
    check_document(&fixture.path("missing.hwpx"), false);
}

fn report_only(name: &str, command: &[&str], refusal: bool) {
    let f = Fixture::new(name);
    let folds = volume_folds_normalization(&f);
    let output = format!("{NFC_NAME}.hwpx");
    let report = format!("{NFD_NAME}.hwpx");
    let flag = if command[0] == "convert" {
        // The same omitted legacy equation as hml.rs::legacy_reader_losses_reach_strict_and_the_loss_report.
        std::fs::write(f.path("in.hml"), r#"<HWPML Version="2.8"><HEAD SecCnt="1"/><BODY><SECTION Id="0"><P><TEXT><SECDEF/><EQUATION/><CHAR>Text</CHAR></TEXT></P></SECTION></BODY></HWPML>"#).unwrap();
        "--loss-report"
    } else {
        "--report"
    };
    std::fs::write(f.path("bad.json"), "not json").unwrap();
    let mut args = command.to_vec();
    args.extend(["-o", &output]);
    let baseline = f.run(&args);
    assert_eq!(baseline.status.success(), !refusal, "{baseline:?}");
    args.extend([flag, &report]);
    let run = f.run(&args);
    let message = String::from_utf8_lossy(&run.stderr);
    f.assert_documents_unchanged();
    assert!(
        !f.path(&output).exists(),
        "{name}: report published as output"
    );
    assert_eq!(run.status.success(), !folds && !refusal, "{message}");
    if folds {
        assert!(
            message.contains(flag) && message.contains("-o"),
            "{message}"
        );
    } else {
        assert!(serde_json::from_slice::<Value>(&std::fs::read(f.path(&report)).unwrap()).is_ok());
    }
    if refusal && command[0] == "edit" {
        let original = String::from_utf8_lossy(&baseline.stderr);
        // The CLI inserts the alias warning between the operation trace and the error.
        let retained: Vec<_> = message
            .lines()
            .filter(|line| !(folds && line.contains("--report") && line.contains("-o")))
            .collect();
        assert!(!original.trim().is_empty());
        assert_eq!(retained, original.lines().collect::<Vec<_>>(), "{message}");
    }
}

#[test]
fn dry_edit_withdraws_report() {
    report_only(
        "dry-edit",
        &["edit", "in.hwpx", "--set-meta", "title=x", "--dry-run"],
        false,
    );
}
#[test]
fn refused_edit_withdraws_report() {
    report_only(
        "refused-edit",
        &["edit", "in.hwpx", "--set-cell", "9:0:0=x"],
        true,
    );
}
#[test]
fn invalid_ops_withdraws_report() {
    report_only(
        "invalid-ops",
        &["edit", "in.hwpx", "--ops", "bad.json"],
        true,
    );
}
#[test]
fn dry_redact_withdraws_report() {
    report_only("dry-redact", &["redact", "in.hwpx", "--dry-run"], false);
}
#[test]
fn strict_legacy_withdraws_ledger() {
    report_only("legacy", &["convert", "in.hml", "--strict"], true);
}

fn mcp_report_only(name: &str, tool: &str, mut args: Value, refused: bool) {
    let f = Fixture::new(name);
    let folds = volume_folds_normalization(&f);
    let output = f.path(&format!("{NFC_NAME}.hwpx"));
    let report = f.path(&format!("{NFD_NAME}.hwpx"));
    args["input"] = json!(f.path("in.hwpx"));
    args["output"] = json!(output);
    let baseline = mcp_tool(&f.dir, tool, args.clone());
    assert_eq!(baseline["result"]["isError"] == true, refused, "{baseline}");
    args["report"] = json!(report);
    let reply = mcp_tool(&f.dir, tool, args);
    f.assert_documents_unchanged();
    assert!(!output.exists(), "{name}: JSON left under output");
    assert_eq!(
        reply["result"]["isError"] == true,
        folds || refused,
        "{reply}"
    );
    if folds {
        let message = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            message.contains("report") && (message.contains("output") || message.contains("-o")),
            "{message}"
        );
        if tool == "hwp_edit" {
            assert!(
                message.contains("report 경로가 output 경로")
                    && !message.contains("--report")
                    && !message.contains("-o 경로"),
                "{message}"
            );
        }
        if refused {
            let original = baseline["result"]["content"][0]["text"].as_str().unwrap();
            assert!(message.contains(original), "{message} lost {original}");
        }
    } else {
        assert!(serde_json::from_slice::<Value>(&std::fs::read(report).unwrap()).is_ok());
    }
}
#[test]
fn mcp_dry_edit_withdraws_report() {
    mcp_report_only(
        "mcp-dry-edit",
        "hwp_edit",
        json!({"dry_run":true,"set_meta":[{"key":"title","value":"x"}]}),
        false,
    );
}
#[test]
fn mcp_refused_edit_withdraws_report() {
    mcp_report_only(
        "mcp-refusal",
        "hwp_edit",
        json!({"set_cell":[{"table":9,"row":0,"col":0,"text":"x"}]}),
        true,
    );
}
#[test]
fn mcp_dry_redact_withdraws_report() {
    mcp_report_only(
        "mcp-dry-redact",
        "hwp_redact",
        json!({"dry_run":true}),
        false,
    );
}

fn picture_fixture(name: &str) -> (Fixture, Vec<u8>) {
    let f = Fixture::new(name);
    image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
        .save(f.path("source.png"))
        .unwrap();
    let png = std::fs::read(f.path("source.png")).unwrap();
    std::fs::write(f.path("pic.md"), "![Picture](source.png)\n").unwrap();
    let made = f.run(&["new", "--from", "pic.md", "-o", "pic.hwpx"]);
    assert!(made.status.success(), "{made:?}");
    (f, png)
}

fn media_case(directory: &str, custom: bool) {
    let (f, png) = picture_fixture(directory);
    let ledger = format!("{directory}/image1.png");
    let mut args = vec![
        "convert",
        "pic.hwpx",
        "-o",
        "out.md",
        "--loss-report",
        &ledger,
    ];
    if custom {
        args.extend(["--media-dir", directory]);
    }
    let result = f.run(&args);
    let message = String::from_utf8_lossy(&result.stderr);
    assert_eq!(
        std::fs::read(f.path(&ledger)).unwrap(),
        png,
        "ledger replaced media"
    );
    assert!(
        !result.status.success() && message.contains("--loss-report") && message.contains(&ledger),
        "{message}"
    );
}
#[test]
fn markdown_loss_report_cannot_replace_media() {
    media_case("out.media", false);
}
#[test]
fn custom_markdown_loss_report_cannot_replace_media() {
    media_case("custom", true);
}

#[test]
fn markdown_ledger_can_replace_an_unrelated_file_in_the_media_directory() {
    let (f, png) = picture_fixture("media-sibling");
    std::fs::create_dir(f.path("out.media")).unwrap();
    let ledger = "out.media/previous.json";
    std::fs::write(f.path(ledger), "old ledger").unwrap();
    let result = f.run(&[
        "convert",
        "pic.hwpx",
        "-o",
        "out.md",
        "--loss-report",
        ledger,
    ]);
    assert!(result.status.success(), "{result:?}");
    assert!(
        serde_json::from_slice::<Value>(&std::fs::read(f.path(ledger)).unwrap())
            .unwrap()
            .is_object()
    );
    assert_eq!(std::fs::read(f.path("out.media/image1.png")).unwrap(), png);
}

fn append_part(input: &std::path::Path, entry: &str) {
    use std::io::Write;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(input)
        .unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    zip.start_file(entry, zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"<synthetic/>").unwrap();
    drop(zip.finish().unwrap());
}

#[test]
fn mcp_redact_staged_refusal_retains_reason_and_report_hint() {
    let f = Fixture::new("staged-redact");
    let input = f.path("second.hwpx");
    std::fs::copy(f.path("in.hwpx"), &input).unwrap();
    // A second package document is detected during the staged metadata scan.
    append_part(&input, "Contents/other.hpf");
    let output = f.path(&format!("{NFC_NAME}.hwpx"));
    let report = f.path(&format!("{NFD_NAME}.hwpx"));
    let mut args = json!({"input":input,"output":output,"metadata_only":true});
    let baseline = mcp_tool(&f.dir, "hwp_redact", args.clone());
    let original = baseline["result"]["content"][0]["text"].as_str().unwrap();
    assert!(original.contains("unrecognized_metadata"), "{original}");
    args["report"] = json!(report);
    let reply = mcp_tool(&f.dir, "hwp_redact", args);
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains(original), "{text} lost {original}");
    assert!(!output.exists(), "JSON left under output");
    if volume_folds_normalization(&f) {
        assert!(
            text.contains(
                "보고서를 저장하지 못했습니다. --report에 -o와 다른 쓰기 가능한 경로를 지정하세요."
            ),
            "{text}"
        );
        assert!(!report.exists());
    } else {
        assert_eq!(text, original);
        assert!(report.is_file());
    }
}

#[test]
fn mcp_redact_keeps_protection_and_names_the_report_conflict() {
    let f = Fixture::new("protected-redact");
    let input = f.path("signed.hwpx");
    std::fs::copy(f.path("in.hwpx"), &input).unwrap();
    append_part(&input, "META-INF/documentsignatures.xml");
    let output = f.path(&format!("{NFC_NAME}.hwpx"));
    let report = f.path(&format!("{NFD_NAME}.hwpx"));
    let reply = mcp_tool(
        &f.dir,
        "hwp_redact",
        json!({"input":input,"output":output,"report":report}),
    );
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("HWP_DOCUMENT_NOT_WRITABLE"), "{text}");
    assert!(!output.exists());
    if volume_folds_normalization(&f) {
        assert!(text.contains("--report") && text.contains("-o"), "{text}");
    } else {
        assert!(report.is_file());
    }
}
