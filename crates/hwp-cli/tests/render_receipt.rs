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

    /// The same render with `path` in place of the report.
    fn render_with_report(&self, path: &str) -> Output {
        self.run(&[
            "render",
            "a.hwpx",
            "-o",
            "a.pdf",
            "--layout-json",
            "a-layout.json",
            "--report",
            path,
            "--receipt",
            "a-receipt.json",
            "--pages",
            "1",
        ])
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
    let check = |run: Output| {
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
    };
    check(fixture.render_with_report(&report));

    // The input is the same, so the receipt of the first run would still match the PDF and
    // the layout of the second.
    let run = fixture.render("a");
    assert!(run.status.success(), "{run:?}");
    check(fixture.render_with_report(&report));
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
fn receipt_options_and_paths_are_checked_before_the_password_is_read() {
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

#[test]
fn a_refused_retry_keeps_the_earlier_receipt() {
    let fixture = Fixture::new("retry");
    assert!(fixture.render("a").status.success());
    let before = std::fs::read(fixture.path("a-receipt.json")).unwrap();
    for (layout, report, named) in [
        ("x.json", "x.json", "--report"),
        ("a.pdf", "x.json", "--layout-json"),
        ("x.json", "a.hwpx", "--report"),
    ] {
        let run = fixture.run_with_long_password(&[
            "render",
            "a.hwpx",
            "-o",
            "a.pdf",
            "--receipt",
            "a-receipt.json",
            "--layout-json",
            layout,
            "--report",
            report,
        ]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{stderr}");
        assert!(stderr.contains(&format!("{named} 경로가")), "{stderr}");
        assert_eq!(
            std::fs::read(fixture.path("a-receipt.json")).ok(),
            Some(before.clone())
        );
        assert!(!fixture.path("x.json").exists());
    }
}

/// The name itself is valid; the staging name next to it is too long.
#[test]
fn a_receipt_that_cannot_be_written_leaves_nothing_at_its_path() {
    let fixture = Fixture::new("long-name");
    let long = "n".repeat(240);
    for earlier in [false, true] {
        if earlier {
            assert!(fixture.render("a").status.success());
            std::fs::rename(fixture.path("a-receipt.json"), fixture.path(&long)).unwrap();
            for file in ["a.pdf", "l.json", "r.json"] {
                let _ = std::fs::remove_file(fixture.path(file));
            }
        }
        let run = fixture.run(&[
            "render",
            "a.hwpx",
            "-o",
            "a.pdf",
            "--layout-json",
            "l.json",
            "--report",
            "r.json",
            "--receipt",
            &long,
        ]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{stderr}");
        assert!(stderr.contains("--receipt"), "{stderr}");
        assert!(stderr.contains(&long), "{stderr}");
        for file in ["a.pdf", "l.json", "r.json"] {
            assert!(fixture.path(file).exists(), "{file}: {stderr}");
        }
        assert!(std::fs::symlink_metadata(fixture.path(&long)).is_err());
    }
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
        assert!(fixture.render("a").status.success());
        assert!(fixture.path("a-receipt.json").exists());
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
            "{input} {pages} left the earlier receipt"
        );
    }
}

#[test]
fn only_an_earlier_receipt_or_an_empty_file_is_replaced() {
    let fixture = Fixture::new("foreign");
    let receipt = fixture.path("a-receipt.json");
    assert!(fixture.render("b").status.success());
    let mut extended = fixture.json("b-receipt.json");
    extended["notes"] = "mine".into();
    let extended = serde_json::to_vec(&extended).unwrap();
    let values = fixture.json("b-receipt.json");
    let values: Vec<_> = values.as_object().unwrap().values().collect();
    let values = serde_json::to_vec(&values).unwrap();
    for foreign in [
        &b"{\"contract\":\"something-else\"}"[..],
        b"plain notes",
        b"[]",
        b"{\"contract\":\"hwp-render-receipt-v1\",\"jobs\":[\"a\",\"b\"]}",
        b"[\"hwp-render-receipt-v1\"]",
        &extended,
        &values,
    ] {
        std::fs::write(&receipt, foreign).unwrap();
        let run = fixture.render("a");
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{stderr}");
        assert!(stderr.contains("a-receipt.json"), "{stderr}");
        assert_eq!(std::fs::read(&receipt).unwrap(), foreign);
        assert!(!fixture.path("a.pdf").exists());
    }
    std::fs::write(&receipt, b"").unwrap();
    assert!(fixture.render("a").status.success());
    assert_eq!(fixture.mismatches("a"), Vec::<&str>::new());
    assert!(fixture.render("a").status.success());
    assert_eq!(fixture.mismatches("a"), Vec::<&str>::new());
}

#[cfg(unix)]
#[test]
fn a_link_at_the_receipt_path_is_refused() {
    let fixture = Fixture::new("link");
    assert!(fixture.render("a").status.success());
    std::fs::rename(fixture.path("a-receipt.json"), fixture.path("kept.json")).unwrap();
    std::os::unix::fs::symlink("kept.json", fixture.path("a-receipt.json")).unwrap();
    let before = std::fs::read(fixture.path("kept.json")).unwrap();
    let run = fixture.render("a");
    assert!(!run.status.success(), "{run:?}");
    assert_eq!(std::fs::read(fixture.path("kept.json")).unwrap(), before);
    assert!(fixture.path("a-receipt.json").is_symlink());
}

#[cfg(unix)]
#[test]
fn a_replaced_receipt_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new("mode");
    let receipt = fixture.path("a-receipt.json");
    assert!(fixture.render("a").status.success());
    std::fs::set_permissions(&receipt, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(fixture.render("a").status.success());
    let mode = std::fs::metadata(&receipt).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_pdf_that_cannot_be_written_is_named_with_the_missing_receipt() {
    let fixture = Fixture::new("pdf");
    assert!(fixture.render("a").status.success());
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

#[test]
fn the_receipt_schema_is_pinned() {
    // Published contract: a change to v1 needs a new schema version, not a new digest.
    assert_eq!(
        sha256_hex(SCHEMA),
        "fdea2a13e4890bc96ec4b18aa0aeb9ecb330b03186c252c9114f1ad4f2429057"
    );
}
