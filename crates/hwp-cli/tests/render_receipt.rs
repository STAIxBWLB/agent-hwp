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
    let pages = |name: &str| fixture.json(&format!("{name}-receipt.json"))["total_pages"].clone();
    assert_eq!(pages("a"), pages("b"));

    std::fs::copy(fixture.path("b-layout.json"), fixture.path("a-layout.json")).unwrap();
    assert_eq!(fixture.mismatches("a"), ["layout"]);
}

#[test]
fn a_receipt_that_cannot_bind_all_three_files_is_refused_before_writing() {
    let fixture = Fixture::new("refused");
    let document = std::fs::read(fixture.path("a.hwpx")).unwrap();
    let cases: [(&[&str], &str); 8] = [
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

#[test]
fn a_failed_render_leaves_no_receipt_that_matches() {
    let fixture = Fixture::new("failed");
    // The report cannot be written, so the PDF and the layout stand alone.
    let run = fixture.run(&[
        "render",
        "a.hwpx",
        "-o",
        "a.pdf",
        "--layout-json",
        "a-layout.json",
        "--report",
        "missing/report.json",
        "--receipt",
        "a-receipt.json",
    ]);
    assert!(!run.status.success(), "{run:?}");
    assert!(!fixture.path("a-receipt.json").exists());

    // An earlier receipt stays on disk but no longer matches what a later run replaced.
    let run = fixture.render("a");
    assert!(run.status.success(), "{run:?}");
    std::fs::copy(fixture.path("b.hwpx"), fixture.path("a.hwpx")).unwrap();
    let run = fixture.run(&[
        "render",
        "a.hwpx",
        "-o",
        "a.pdf",
        "--layout-json",
        "a-layout.json",
        "--report",
        "missing/report.json",
        "--receipt",
        "a-receipt.json",
    ]);
    assert!(!run.status.success(), "{run:?}");
    if fixture.path("a-receipt.json").exists() {
        assert!(fixture.mismatches("a").contains(&"output"));
    }
}

#[test]
fn the_receipt_schema_is_pinned() {
    // Published contract: a change to v1 needs a new schema version, not a new digest.
    assert_eq!(
        sha256_hex(SCHEMA),
        "080c368062c1a424535947eb306fac10809113217796d40bc92724ebb31787f3"
    );
}
