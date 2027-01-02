//! #971: `ahwp render --receipt` binds one PDF to the layout and the report of the same run.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(bytes.as_ref());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[path = "common/temp_path.rs"]
mod temp_path;

const SCHEMA: &str = include_str!("../../../schemas/render-receipt-v1.schema.json");

struct Fixture(temp_path::TempPath);

impl Fixture {
    /// `a.hwpx` and `b.hwpx`: two documents of equal length with different text.
    fn new(name: &str) -> Self {
        let dir = temp_path::TempPath::new("hwp-cli-render-receipt", name);
        let _ = std::fs::remove_dir_all(&*dir);
        std::fs::create_dir_all(&*dir).unwrap();
        let fixture = Self(dir);
        for (document, text) in [("a", "first"), ("b", "second one")] {
            let markdown = format!("{document}.md");
            std::fs::write(fixture.path(&markdown), format!("# {text}\n\n{text}\n")).unwrap();
            let made = fixture.run(&[
                "new",
                "--from",
                &markdown,
                "-o",
                &format!("{document}.hwpx"),
            ]);
            assert!(made.status.success(), "{made:?}");
        }
        fixture
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&*self.0)
            .env("HWP_LANG", "en")
            .args(args)
            .output()
            .unwrap()
    }

    /// Renders `<name>.hwpx` to `<name>.pdf` with every companion file.
    fn render(&self, name: &str) -> Output {
        let file = |suffix: &str| format!("{name}{suffix}");
        self.run(&[
            "render",
            &file(".hwpx"),
            "-o",
            &file(".pdf"),
            "--layout-json",
            &file("-layout.json"),
            "--report",
            &file("-report.json"),
            "--receipt",
            &file("-receipt.json"),
            // One page each: the total page count depends on the fonts of the host.
            "--pages",
            "1",
        ])
    }

    /// A run whose password line is too long to accept, so reading it is an error of its own.
    fn run_with_long_password(&self, args: &[&str]) -> Output {
        let line = self.path("password.txt");
        std::fs::write(&line, "p".repeat(1 << 20)).unwrap();
        Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&*self.0)
            .args(args)
            .arg("--password-stdin")
            .stdin(std::fs::File::open(&line).unwrap())
            .output()
            .unwrap()
    }

    /// Every name in the directory of this fixture.
    fn names(&self) -> std::collections::BTreeSet<String> {
        std::fs::read_dir(&*self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_slice(&std::fs::read(self.path(name)).unwrap()).unwrap()
    }

    /// What a receipt must record for the file as it is on disk now.
    fn artifact(&self, name: &str) -> Value {
        let bytes = std::fs::read(self.path(name)).unwrap();
        json!({"bytes": bytes.len(), "sha256": sha256_hex(&bytes)})
    }

    /// The entries of `<name>-receipt.json` that do not match the files on disk.
    fn mismatches(&self, name: &str) -> Vec<&'static str> {
        let receipt = self.json(&format!("{name}-receipt.json"));
        [
            ("output", ".pdf"),
            ("layout", "-layout.json"),
            ("report", "-report.json"),
        ]
        .into_iter()
        .filter(|(field, suffix)| receipt[field] != self.artifact(&format!("{name}{suffix}")))
        .map(|(field, _)| field)
        .collect()
    }
}

#[test]
fn a_receipt_records_the_files_of_one_render() {
    let fixture = Fixture::new("records");
    let run = fixture.render("a");
    assert!(run.status.success(), "{run:?}");

    let receipt = fixture.json("a-receipt.json");
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    let errors: Vec<_> = validator
        .iter_errors(&receipt)
        .map(|error| error.to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?}\n{receipt:#}");

    assert_eq!(fixture.mismatches("a"), Vec::<&str>::new());
    assert_eq!(receipt["renderer"]["version"], env!("CARGO_PKG_VERSION"));
    let report = fixture.json("a-report.json");
    for field in [
        "input",
        "dpi",
        "total_pages",
        "selected_pages",
        "font_coverage",
        "font_resolution_complete",
    ] {
        assert!(!report[field].is_null(), "the report has no {field}");
        assert_eq!(receipt[field], report[field], "{field}");
    }
    assert_eq!(
        receipt["input"]["sha256"],
        fixture.artifact("a.hwpx")["sha256"]
    );
}

/// The rename can succeed in a directory that cannot be opened for the subsequent sync.
#[cfg(unix)]
#[test]
fn a_broken_warning_sink_cannot_fail_a_published_receipt() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new("warning");
    let dir = fixture.path("receipts");
    std::fs::create_dir(&dir).unwrap();
    let permissions = dir.metadata().unwrap().permissions();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o300)).unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*fixture.0)
        .args([
            "render",
            "a.hwpx",
            "-o",
            "a.pdf",
            "--layout-json",
            "a-layout.json",
            "--report",
            "a-report.json",
            "--receipt",
            "receipts/a-receipt.json",
            "--pages",
            "1",
        ])
        .stderr(writer)
        .output();
    std::fs::set_permissions(&dir, permissions).unwrap();
    let run = run.unwrap();
    let receipt = fixture.json("receipts/a-receipt.json");
    assert_eq!(receipt["output"], fixture.artifact("a.pdf"));
    assert_eq!(receipt["layout"], fixture.artifact("a-layout.json"));
    assert_eq!(receipt["report"], fixture.artifact("a-report.json"));
    assert!(run.status.success(), "failed after publication: {run:?}");
}

#[test]
fn a_layout_from_another_render_does_not_match_the_receipt() {
    let fixture = Fixture::new("swap");
    for name in ["a", "b"] {
        let run = fixture.render(name);
        assert!(run.status.success(), "{run:?}");
    }
    // The control: page counts alone do not tell the two renders apart.
    for name in ["a", "b"] {
        let receipt = fixture.json(&format!("{name}-receipt.json"));
        assert_eq!(receipt["selected_pages"], json!([1]), "{name}");
    }

    std::fs::copy(fixture.path("b-layout.json"), fixture.path("a-layout.json")).unwrap();
    assert_eq!(fixture.mismatches("a"), ["layout"]);
}

#[test]
fn a_receipt_that_cannot_bind_all_three_files_is_refused_before_writing() {
    let fixture = Fixture::new("refused");
    let document = std::fs::read(fixture.path("a.hwpx")).unwrap();
    let all = |output: &'static str| {
        [
            "-o",
            output,
            "--format",
            "pdf",
            "--layout-json",
            "l.json",
            "--report",
            "r.json",
            "--receipt",
            "c.json",
        ]
    };
    let replacing = |flag: &str, path: &'static str| {
        let mut options = all("o.pdf");
        let at = options.iter().position(|option| *option == flag).unwrap();
        options[at + 1] = path;
        options
    };
    let cases: [(&[&str], &str); 14] = [
        (&all("a.hwpx"), "INPUT"),
        (&all("./a.hwpx"), "INPUT"),
        (&replacing("-o", "missing/o.pdf"), "-o"),
        (
            &replacing("--layout-json", "missing/l.json"),
            "--layout-json",
        ),
        (&replacing("--report", "missing/r.json"), "--report"),
        (&replacing("--receipt", "missing/c.json"), "--receipt"),
        (
            &["-o", "o.pdf", "--report", "r.json", "--receipt", "c.json"],
            "--layout-json",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--receipt",
                "c.json",
            ],
            "--report",
        ),
        (
            &[
                "-o",
                "o.svg",
                "--layout-json",
                "l.json",
                "--report",
                "r.json",
                "--receipt",
                "c.json",
            ],
            "--format pdf",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--report",
                "r.json",
                "--receipt",
                "a.hwpx",
            ],
            "INPUT",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--report",
                "r.json",
                "--receipt",
                "./o.pdf",
            ],
            "-o",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--report",
                "r.json",
                "--receipt",
                "l.json",
            ],
            "--layout-json",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--report",
                "r.json",
                "--receipt",
                "r.json",
            ],
            "--report",
        ),
        (
            &[
                "-o",
                "o.pdf",
                "--layout-json",
                "l.json",
                "--report",
                "l.json",
                "--receipt",
                "c.json",
            ],
            "--layout-json",
        ),
    ];
    for (options, named) in cases {
        let mut args = vec!["render", "a.hwpx"];
        args.extend(options);
        let run = fixture.run(&args);
        assert!(!run.status.success(), "{options:?} succeeded");
        assert_eq!(
            std::fs::read(fixture.path("a.hwpx")).unwrap(),
            document,
            "{options:?} replaced the input"
        );
        for name in ["o.pdf", "o.svg", "l.json", "r.json", "c.json"] {
            assert!(!fixture.path(name).exists(), "{options:?} wrote {name}");
        }
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(
            stderr.contains(named),
            "{options:?} must name {named}: {stderr}"
        );
    }
}

/// The input can also be reached through a link, whose own path differs.
#[cfg(unix)]
#[test]
fn a_receipt_run_does_not_write_the_output_over_the_linked_input() {
    let fixture = Fixture::new("linked");
    let document = std::fs::read(fixture.path("a.hwpx")).unwrap();
    std::os::unix::fs::symlink(fixture.path("a.hwpx"), fixture.path("a.pdf")).unwrap();
    let run = fixture.render("a");
    assert!(!run.status.success(), "{run:?}");
    assert_eq!(std::fs::read(fixture.path("a.hwpx")).unwrap(), document);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("INPUT"), "{stderr}");
}

#[test]
fn a_failed_render_leaves_no_receipt() {
    let fixture = Fixture::new("failed");
    // A valid file name with no room for the suffix of its temporary file: the checks before the
    // first write accept it, and its write fails after the PDF and the layout.
    let report = "n".repeat(240);
    let run = fixture.run(&[
        "render",
        "a.hwpx",
        "-o",
        "a.pdf",
        "--layout-json",
        "a-layout.json",
        "--report",
        &report,
        "--receipt",
        "a-receipt.json",
        "--pages",
        "1",
    ]);
    assert!(!run.status.success(), "{run:?}");
    assert!(
        fixture.path("a.pdf").exists(),
        "the failure came too early to test a partial run"
    );
    assert!(!fixture.path("a-receipt.json").exists());
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("--report") && stderr.contains(&report),
        "{stderr}"
    );
}

#[test]
fn the_input_format_comes_from_the_content() {
    let fixture = Fixture::new("format");
    std::fs::copy(fixture.path("a.hwpx"), fixture.path("a.hwp")).unwrap();
    let run = fixture.run(&[
        "render",
        "a.hwp",
        "-o",
        "a.pdf",
        "--layout-json",
        "a-layout.json",
        "--report",
        "a-report.json",
        "--receipt",
        "a-receipt.json",
    ]);
    assert!(run.status.success(), "{run:?}");
    for name in ["a-receipt.json", "a-report.json"] {
        assert_eq!(fixture.json(name)["input"]["format"], "hwpx", "{name}");
    }
}

#[test]
fn a_receipt_counts_the_font_outcomes_of_its_report() {
    let fixture = Fixture::new("outcomes");
    let run = fixture.render("a");
    assert!(run.status.success(), "{run:?}");
    let report = fixture.json("a-report.json");
    let fonts = report["fonts"].as_array().unwrap();
    let receipt = fixture.json("a-receipt.json");
    let counts = receipt["font_outcomes"].as_object().unwrap();
    for (outcome, count) in counts {
        let listed = fonts
            .iter()
            .filter(|font| font["outcome"] == outcome.as_str());
        assert_eq!(count, listed.count(), "{outcome}");
    }
    let counted: u64 = counts.values().map(|count| count.as_u64().unwrap()).sum();
    assert_eq!(counted, fonts.len() as u64);
}

#[test]
fn receipt_options_and_identical_names_are_checked_before_the_password_is_read() {
    let fixture = Fixture::new("password");
    let read_first = fixture.run_with_long_password(&["render", "a.hwpx", "-o", "o.pdf"]);
    let password_error = String::from_utf8_lossy(&read_first.stderr).into_owned();
    assert!(!read_first.status.success(), "{password_error}");
    for (options, expected) in [
        (&["--report", "r.json"][..], "--layout-json"),
        (&["--layout-json", "l.json", "--report", "c.json"], "c.json"),
    ] {
        let mut args = vec!["render", "a.hwpx", "-o", "o.pdf", "--receipt", "c.json"];
        args.extend(options);
        let run = fixture.run_with_long_password(&args);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{stderr}");
        assert!(stderr.contains(expected), "{stderr}");
        assert_ne!(stderr, password_error);
    }
}

/// The same paths again, with nothing wrong but the earlier receipt: every file stays as it was.
#[test]
fn a_rerun_over_an_earlier_receipt_is_refused_and_changes_nothing() {
    let fixture = Fixture::new("rerun");
    assert!(fixture.render("a").status.success());
    // Another document at the input path, so a run that went on would change the files.
    std::fs::copy(fixture.path("b.hwpx"), fixture.path("a.hwpx")).unwrap();
    let files = ["a.pdf", "a-layout.json", "a-report.json", "a-receipt.json"];
    let read = || files.map(|name| std::fs::read(fixture.path(name)).unwrap());
    let before = read();
    let run = fixture.render("a");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains("--receipt") && stderr.contains("a-receipt.json"),
        "{stderr}"
    );
    assert!(read() == before, "{stderr}");

    std::fs::remove_file(fixture.path("a-receipt.json")).unwrap();
    let run = fixture.render("a");
    assert!(run.status.success(), "{run:?}");
    assert_eq!(fixture.mismatches("a"), Vec::<&str>::new());
}

#[test]
fn a_run_that_fails_before_it_draws_leaves_no_receipt() {
    let fixture = Fixture::new("early");
    std::fs::write(fixture.path("broken.hwpx"), b"not a document").unwrap();
    for (input, pages) in [
        ("a.hwpx", "99999"),
        ("broken.hwpx", "1"),
        ("none.hwpx", "1"),
    ] {
        let run = fixture.run(&[
            "render",
            input,
            "-o",
            "a.pdf",
            "--layout-json",
            "a-layout.json",
            "--report",
            "a-report.json",
            "--receipt",
            "a-receipt.json",
            "--pages",
            pages,
        ]);
        assert!(!run.status.success(), "{input} {pages}: {run:?}");
        assert!(
            !fixture.path("a-receipt.json").exists(),
            "{input} {pages} left a receipt"
        );
    }
}

/// Whatever is at the receipt path stays: no content makes a file the run may replace.
#[test]
fn nothing_at_the_receipt_path_is_replaced() {
    let fixture = Fixture::new("occupied");
    assert!(fixture.render("b").status.success());
    let receipt = std::fs::read(fixture.path("b-receipt.json")).unwrap();
    // A job template with every field of the contract and no values yet.
    let mut template = fixture.json("b-receipt.json");
    template["output"] = json!({"bytes": 0, "sha256": ""});
    let template = serde_json::to_vec(&template).unwrap();
    let path = fixture.path("a-receipt.json");
    let refused = |what: &str| {
        let run = fixture.render("a");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{what}: {stderr}");
        assert!(
            stderr.contains("--receipt") && stderr.contains("a-receipt.json"),
            "{what}: {stderr}"
        );
        for name in ["a.pdf", "a-layout.json", "a-report.json"] {
            assert!(!fixture.path(name).exists(), "{what} wrote {name}");
        }
    };
    for (what, content) in [
        ("a template", template.as_slice()),
        ("a receipt", &receipt),
        ("notes", b"plain notes"),
        ("an empty file", b""),
    ] {
        std::fs::write(&path, content).unwrap();
        refused(what);
        assert_eq!(std::fs::read(&path).unwrap(), content, "{what}");
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    refused("a directory");
    assert!(path.is_dir());
}

#[cfg(unix)]
#[test]
fn a_link_at_the_receipt_path_is_refused() {
    let fixture = Fixture::new("link");
    let kept = fixture.path("kept.json");
    std::fs::write(&kept, b"mine").unwrap();
    for target in ["kept.json", "nowhere.json"] {
        let link = fixture.path("a-receipt.json");
        std::os::unix::fs::symlink(target, &link).unwrap();
        let run = fixture.render("a");
        assert!(!run.status.success(), "{target}: {run:?}");
        assert_eq!(std::fs::read(&kept).unwrap(), b"mine");
        assert!(!fixture.path("nowhere.json").exists());
        assert!(!fixture.path("a.pdf").exists(), "{target}");
        assert_eq!(std::fs::read_link(&link).unwrap(), PathBuf::from(target));
        std::fs::remove_file(&link).unwrap();
    }
}

/// One name in two Unicode spellings. APFS treats them as one file; ext4 and NTFS as two.
const NFC_NAME: &str = "\u{d55c}\u{ae00}.json";
const NFD_NAME: &str = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}.json";

/// Where the volume makes the receipt and a file that this run replaces one name, the run stops
/// before it writes: another process could put a file there while the page is drawn.
#[test]
fn a_receipt_name_the_volume_folds_with_another_file_is_refused_before_writing() {
    let fixture = Fixture::new("folded");
    std::fs::write(fixture.path(NFC_NAME), "x").unwrap();
    let folds = fixture.path(NFD_NAME).exists();
    std::fs::remove_file(fixture.path(NFC_NAME)).unwrap();
    let before = fixture.names();
    for (flag, [pdf, layout, report]) in [
        ("-o", [NFC_NAME, "l.json", "r.json"]),
        ("--layout-json", ["o.pdf", NFC_NAME, "r.json"]),
        ("--report", ["o.pdf", "l.json", NFC_NAME]),
    ] {
        let run = fixture.run(&[
            "render",
            "a.hwpx",
            "-o",
            pdf,
            "--format",
            "pdf",
            "--layout-json",
            layout,
            "--report",
            report,
            "--receipt",
            NFD_NAME,
            "--pages",
            "1",
        ]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        if folds {
            assert!(!run.status.success(), "{flag}: {stderr}");
            assert!(
                stderr.contains("--receipt") && stderr.contains(flag),
                "{flag}: {stderr}"
            );
            assert_eq!(fixture.names(), before, "{flag}: {stderr}");
        } else {
            assert!(run.status.success(), "{flag}: {stderr}");
            for name in [pdf, layout, report, NFD_NAME] {
                std::fs::remove_file(fixture.path(name)).unwrap();
            }
        }
    }

    // With a distinct receipt name the other two names may first coincide once the
    // layout exists. A late refusal must preserve the layout and leave no receipt.
    let run = fixture.run(&[
        "render",
        "a.hwpx",
        "-o",
        "a.pdf",
        "--layout-json",
        NFC_NAME,
        "--report",
        NFD_NAME,
        "--receipt",
        "fresh.json",
    ]);
    if folds {
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{stderr}");
        assert!(
            stderr.contains("--layout-json") && stderr.contains("--report"),
            "{stderr}"
        );
        assert!(!fixture.path("fresh.json").exists());
        if fixture.path(NFC_NAME).exists() {
            assert_eq!(fixture.json(NFC_NAME)["contract"], "hwp-render-layout-v1");
        }
    } else {
        assert!(run.status.success(), "{run:?}");
        let receipt = fixture.json("fresh.json");
        assert_eq!(receipt["layout"], fixture.artifact(NFC_NAME));
        assert_eq!(receipt["report"], fixture.artifact(NFD_NAME));
    }
}

/// A metadata check can report the occupied name even when the content cannot be opened.
#[test]
fn an_unreadable_receipt_is_refused_by_name() {
    let fixture = Fixture::new("unreadable");
    let path = fixture.path("a-receipt.json");
    std::fs::write(&path, b"keep").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    #[cfg(windows)]
    let _exclusive = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap()
    };
    let run = fixture.render("a");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(
        stderr.contains("--receipt 경로에 이미") && stderr.contains("a-receipt.json"),
        "{stderr}"
    );
    assert!(!fixture.path("a.pdf").exists());
}

#[test]
fn a_run_leaves_only_the_files_it_names() {
    let fixture = Fixture::new("names");
    let mut expected = fixture.names();
    assert!(fixture.render("a").status.success());
    expected
        .extend(["a.pdf", "a-layout.json", "a-report.json", "a-receipt.json"].map(String::from));
    assert_eq!(fixture.names(), expected);
}

#[test]
fn a_pdf_that_cannot_be_written_is_named_with_the_missing_receipt() {
    let fixture = Fixture::new("pdf");
    // Longer than any file system accepts once the staged name is added.
    let output = format!("{}.pdf", "n".repeat(240));
    let run = fixture.run(&[
        "render",
        "a.hwpx",
        "-o",
        &output,
        "--layout-json",
        "a-layout.json",
        "--report",
        "a-report.json",
        "--receipt",
        "a-receipt.json",
        "--pages",
        "1",
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{stderr}");
    assert!(stderr.contains("-o "), "{stderr}");
    assert!(stderr.contains(&output), "{stderr}");
    assert!(stderr.contains("영수증"), "{stderr}");
    assert!(!fixture.path("a-receipt.json").exists());
}

/// The advice that every command gives for a path the file system refuses for its length (#1072).
const TOO_LONG: &str = "The path is too long. Use a shorter file name or directory.";

/// #1072: the private directory beside an output has a longer name than the output itself, so a
/// name the file system accepts can still be too long. The error names the option.
#[test]
fn a_name_too_long_to_stage_is_named_with_its_option() {
    let fixture = Fixture::new("long-name");
    let advice = |flag: &str| format!("{flag}에 더 짧은 파일 이름을 지정하세요");
    let pdf = ["-o", "--layout-json", "--report", "--receipt"];
    let png = ["-o", "--layout-json", "--report"];
    for (format, flags) in [
        ("pdf", &pdf[..]),
        ("pdf", &pdf[..3]),
        ("png", &png[..]),
        ("svg", &png[..]),
    ] {
        for (position, flag) in flags.iter().enumerate() {
            // The one file of a page image is named by the general message.
            let named = format == "pdf" || *flag != "-o";
            // The run with short names only is the same for every option.
            for long in [true, false]
                .into_iter()
                .take(if position == 0 { 2 } else { 1 })
            {
                let before = fixture.names();
                let files: Vec<String> = (flags.iter().enumerate())
                    .map(|(at, _)| {
                        let extension = if at == 0 { format } else { "json" };
                        let stem = if long && at == position {
                            "n".repeat(220)
                        } else {
                            format!("short{at}")
                        };
                        format!("{stem}.{extension}")
                    })
                    .collect();
                let long_path = fixture.path(&files[position]);
                std::fs::write(&long_path, b"").expect("the name itself is valid");
                std::fs::remove_file(&long_path).unwrap();
                let mut args = vec!["render", "a.hwpx", "--pages", "1"];
                for (flag, file) in flags.iter().zip(&files) {
                    args.extend([*flag, file.as_str()]);
                }
                let run = fixture.run(&args);
                let stderr = String::from_utf8_lossy(&run.stderr);
                let what = format!("{format} {flags:?} {flag} {long}: {stderr}");
                assert_eq!(run.status.success(), !long, "{what}");
                assert_eq!(stderr.contains(&advice(flag)), long && named, "{what}");
                assert_eq!(stderr.contains(TOO_LONG), long, "{what}");
                let path = format!(": {}", files[position]);
                assert!(!long || named || stderr.contains(&path), "{what}");
                assert!(!stderr.contains("남은 공간"), "{what}");
                let made: Vec<String> = fixture.names().difference(&before).cloned().collect();
                // The files of a run are published in this order, the receipt last. It is staged
                // before the others, so its name stops the run before any of them.
                let expected = match (long, *flag) {
                    (false, _) => &files[..],
                    (true, "--receipt") => &[],
                    (true, _) => &files[..position],
                };
                assert_eq!(
                    made,
                    {
                        let mut expected = expected.to_vec();
                        expected.sort();
                        expected
                    },
                    "{what}"
                );
                for name in made {
                    std::fs::remove_file(fixture.path(&name)).unwrap();
                }
            }
        }
    }
    // A file that already has the long name of the receipt is not replaced.
    let receipt = format!("{}.json", "n".repeat(220));
    std::fs::write(fixture.path(&receipt), b"kept").unwrap();
    let before = fixture.names();
    let args = |output: &'static str, receipt: &str| {
        let mut args: Vec<String> = ["render", "a.hwpx", "--pages", "1", "-o", output]
            .map(String::from)
            .into();
        for (flag, file) in [
            ("--layout-json", "l.json"),
            ("--report", "r.json"),
            ("--receipt", receipt),
        ] {
            args.extend([flag.to_string(), file.to_string()]);
        }
        args
    };
    let run = |args: Vec<String>| fixture.run(&args.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!run(args("a.pdf", &receipt)).status.success());
    assert_eq!(std::fs::read(fixture.path(&receipt)).unwrap(), b"kept");
    assert_eq!(fixture.names(), before);
}

/// #1072: the same advice in the commands that report their failures another way.
#[test]
fn other_commands_say_that_an_output_name_is_too_long() {
    let fixture = Fixture::new("long-name-commands");
    let long = "n".repeat(220);
    std::fs::write(
        fixture.path("t.json"),
        r#"{"version":"1.0","variables":{},"source":{"mode":"compose","document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{"type":"text","text":"A"}]}]}]}}}"#,
    )
    .unwrap();
    std::fs::write(fixture.path("d.json"), r#"{"version":"1.0","values":{}}"#).unwrap();
    let before = fixture.names();
    let output = format!("{long}.hwpx");
    let run = fixture.run(&["template", "t.json", "--data", "d.json", "-o", &output]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(stderr.contains("output_name_too_long"), "{stderr}");
    assert!(!stderr.contains("nnnn"), "{stderr}");
    let short = [
        "template",
        "t.json",
        "--data",
        "d.json",
        "-o",
        "t.hwpx",
        "--dry-run",
    ];
    let run = fixture.run(&short);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let args = ["convert", "a.hwpx", "-o", "a.md", "--media-dir", &long];
    let run = fixture.run(&args);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(stderr.contains(TOO_LONG), "{stderr}");
    let args = ["redact", "a.hwpx", "--metadata-only", "-o", &output];
    let run = fixture.run(&args);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(
        stderr.contains("더 짧은 파일 이름이나 디렉터리"),
        "{stderr}"
    );
    assert_eq!(fixture.names(), before);
    // The document is written before its report.
    let report = format!("{long}.json");
    let args = [
        "redact",
        "a.hwpx",
        "--metadata-only",
        "-o",
        "r.hwpx",
        "--report",
        &report,
    ];
    let run = fixture.run(&args);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    for text in [
        "이미 게시했습니다",
        "--report에 더 짧은 파일 이름이나 디렉터리",
    ] {
        assert!(stderr.contains(text), "{stderr}");
    }
    assert!(fixture.path("r.hwpx").exists());

    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*fixture.0)
        .env("HWP_LANG", "ko")
        .args(["convert", "a.hwpx", "-o", "a.md", "--media-dir", &long])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("경로가 너무 깁니다. 더 짧은 파일 이름"),
        "{stderr}"
    );
}

/// #1072: a command without an output name copies its input to the temporary directory. Where that copy
/// does not fit, the advice names that directory. A path that is only planned is not checked.
#[cfg(unix)]
#[test]
fn a_long_temporary_directory_is_told_where_the_copy_does_not_fit() {
    let fixture = Fixture::new("long-tmpdir");
    let root = fixture.path("t");
    let limit = if cfg!(target_os = "macos") {
        1024
    } else {
        4096
    };
    let slots = ["slots", "a.hwpx", "--forms", "--json", "--occurrences"];
    // The table of contents is laid out from a temporary file, whatever the output is called.
    std::fs::write(fixture.path("c.md"), "# A\n\n## B\n\nC\n").unwrap();
    let contents = ["new", "--from", "c.md", "--toc", "-o", "c.hwpx"];
    let mut results = [const { std::collections::BTreeSet::new() }; 3];
    for room in [20, 60, 84, 88, 92, 96, 100, 104, 108, 112, 130, 200] {
        let mut directory = root.join(room.to_string());
        while directory.as_os_str().len() + 1 < limit - room {
            let left = limit - room - directory.as_os_str().len() - 1;
            directory.push("d".repeat(left.min(200)));
        }
        std::fs::create_dir_all(&directory).unwrap();
        for (command, results) in [&["paper", "inspect", "a.hwpx"][..], &slots, &contents]
            .into_iter()
            .zip(&mut results)
        {
            let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                .current_dir(&*fixture.0)
                .env("TMPDIR", &directory)
                .env("HWP_LANG", "en")
                .args(command)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&run.stderr);
            let fits = run.status.success();
            assert_eq!(
                !fits,
                stderr.contains("(TMPDIR, on Windows TMP)"),
                "{command:?} {room}: {stderr}"
            );
            assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 0, "{room}");
            results.insert(fits);
            let _ = std::fs::remove_file(fixture.path("c.hwpx"));
            // The name that `slots` plans is 88 characters long and the copy of its input 14. Here
            // the copy fits, and the planned file, which is never written, would not.
            if room == 200 {
                assert!(fits, "{command:?}: {stderr}");
            }
        }
    }
    assert!(
        results.iter().all(|results| results.len() == 2),
        "{results:?}"
    );
}

/// #1072: names up to the limit of the volume. A command writes other files beside its output, each
/// with its own addition to the name, and some steps keep only the text of a failure.
#[cfg(unix)]
#[test]
fn every_output_name_that_fails_for_its_length_gets_the_advice() {
    let fixture = Fixture::new("long-name-sweep");
    std::fs::write(fixture.path("f.md"), "# A\n\n{{name}}\n").unwrap();
    let made = fixture.run(&["new", "--from", "f.md", "-o", "f.hwpx"]);
    assert!(made.status.success(), "{made:?}");
    let fill = ["fill", "f.hwpx", "--set", "name=Kim", "-o"];
    let redact = ["redact", "a.hwpx", "--metadata-only", "-o"];
    let edit = ["edit", "a.hwpx", "--replace", "first=>last", "-o"];
    let short_report = ["--report", "r.json"];
    let commands: [(&[&str], &[&str]); 4] = [
        (&fill, &[]),
        (&redact, &[]),
        (&redact, &short_report),
        (&edit, &short_report),
    ];
    for (command, more) in commands {
        let mut results = std::collections::BTreeSet::new();
        for length in [
            100, 180, 188, 192, 196, 200, 204, 208, 212, 220, 250, 251, 260,
        ] {
            let output = format!("{}.hwpx", "n".repeat(length - 5));
            let before = fixture.names();
            let run = fixture.run(&[command, &[&output], more].concat());
            let stderr = String::from_utf8_lossy(&run.stderr);
            let fits = run.status.success();
            results.insert(fits);
            // A refused run writes its report too.
            let _ = std::fs::remove_file(fixture.path("r.json"));
            if fits {
                std::fs::remove_file(fixture.path(&output)).unwrap();
            } else {
                let advised = stderr.contains(TOO_LONG) || stderr.contains("더 짧은 파일 이름");
                assert!(advised, "{command:?} {length}: {stderr}");
                // The report has a short name, so nothing may ask for another one.
                assert!(!stderr.contains("--report"), "{length}: {stderr}");
            }
            assert_eq!(fixture.names(), before, "{command:?} {length}");
        }
        assert_eq!(results.len(), 2, "{command:?}");
    }
    // A refused edit keeps its refusal, and says why its report is missing.
    let report = format!("{}.json", "n".repeat(215));
    let run = fixture.run(&[
        "edit",
        "a.hwpx",
        "--replace",
        "missing=>last",
        "-o",
        "e.hwpx",
        "--report",
        &report,
    ]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success());
    assert!(stderr.contains("더 짧은 파일 이름"), "{stderr}");
    assert!(stderr.contains("missing"), "{stderr}");
}

/// #1072: a directory of an output can be too long to look up, which is not a missing directory.
#[cfg(unix)]
#[test]
fn a_directory_too_long_to_look_up_is_named_with_its_option() {
    let fixture = Fixture::new("long-parent");
    let before = fixture.names();
    let deep = format!("{}r.json", "d/".repeat(3000));
    for (parent, want) in [
        (&deep[..], "--receipt 경로가 너무 깁니다"),
        ("no/r.json", "디렉터리가 없습니다"),
    ] {
        let run = fixture.run(&[
            "render",
            "a.hwpx",
            "-o",
            "a.pdf",
            "--layout-json",
            "l.json",
            "--report",
            "p.json",
            "--receipt",
            parent,
        ]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success());
        assert!(stderr.contains(want), "{stderr}");
        assert_eq!(fixture.names(), before);
    }
}

#[test]
fn the_receipt_schema_is_pinned() {
    // Published contract: a change to v1 needs a new schema version, not a new digest.
    assert_eq!(
        sha256_hex(SCHEMA),
        "fdea2a13e4890bc96ec4b18aa0aeb9ecb330b03186c252c9114f1ad4f2429057"
    );
}
