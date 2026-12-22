use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "agent-hwp-markdown-math-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn equations(path: &Path) -> Vec<(String, bool)> {
    let document = match path.extension().and_then(|extension| extension.to_str()) {
        Some("hwp") => hwp5::read_document(path).unwrap().document,
        Some("hwpx") => hwpx::read_document(path).unwrap().document,
        extension => panic!("unexpected output extension: {extension:?}"),
    };
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            hwp_model::Control::Generic(generic) => generic.equation.as_deref().map(|equation| {
                (
                    equation.script.clone(),
                    equation
                        .placement
                        .as_ref()
                        .is_some_and(|placement| placement.treat_as_char),
                )
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn new_latex_flag_writes_inline_and_block_equations_anchored_in_both_formats() {
    let scratch = Scratch::new();
    let markdown = scratch.path("equations.md");
    std::fs::write(&markdown, "Inline $x^2$.\n\n$$\\frac{a}{b}$$\n").unwrap();

    for extension in ["hwp", "hwpx"] {
        let output = scratch.path(&format!("equations.{extension}"));
        let result = ahwp()
            .args(["new", "--from"])
            .arg(&markdown)
            .args(["--math", "latex", "-o"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "new --math latex failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(
            equations(&output),
            [
                ("x^{2}".to_owned(), true),
                ("{a} over {b}".to_owned(), true)
            ]
        );
    }
}

#[test]
fn new_without_math_flag_preserves_currency_dollars_as_literal_text() {
    let scratch = Scratch::new();
    let markdown = scratch.path("currency.md");
    let output = scratch.path("currency.hwpx");
    std::fs::write(&markdown, "The fee is US$5-$10.\n").unwrap();

    let result = ahwp()
        .args(["new", "--from"])
        .arg(&markdown)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "new --from without --math failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let document = hwpx::read_document(&output).unwrap().document;
    assert!(document.plain_text().contains("US$5-$10."));
    assert!(equations(&output).is_empty());
}

#[test]
fn new_latex_flag_fails_with_unsupported_command_and_source_line() {
    let scratch = Scratch::new();
    let markdown = scratch.path("unsupported.md");
    let output = scratch.path("unsupported.hwpx");
    std::fs::write(
        &markdown,
        r#"# Title

$x + \unknown$
"#,
    )
    .unwrap();
    let result = ahwp()
        .args(["new", "--from"])
        .arg(&markdown)
        .args(["--math", "latex", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains(r"\unknown"), "{error}");
    assert!(error.contains("source line 3"), "{error}");
    assert!(error.contains("--math hwp"), "{error}");
    assert!(error.contains("docs/manual/authoring.md"), "{error}");
    assert!(!output.exists(), "failed imports must not publish a file");
}

#[test]
fn paper_build_keeps_math_literal_without_flag_and_reports_explicit_latex_conversions() {
    let scratch = Scratch::new();
    let template = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/journal-template.hwp");
    let inspect = ahwp()
        .args(["paper", "inspect"])
        .arg(&template)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        inspect.status.success(),
        "paper inspect failed: {}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let map = scratch.path("map.json");
    std::fs::write(&map, inspect.stdout).unwrap();

    let sample = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/samples/journal-manuscript.md"),
    )
    .unwrap();
    let manuscript = scratch.path("manuscript.md");
    let mut text = sample;
    text.push_str(
        "\n\n## Math\n\nInline $x^2$.\n\n$$\\frac{a}{b}$$ {#eq:energy}\n\nSee @eq:energy.\n",
    );
    std::fs::write(&manuscript, &text).unwrap();
    let output = scratch.path("paper-literal.hwp");
    let result = ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .args(["--map"])
        .arg(&map)
        .args(["--from"])
        .arg(&manuscript)
        .args(["-o"])
        .arg(&output)
        .arg("--report")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "paper build failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(report["math_conversions"].as_array().unwrap().is_empty());
    let literal_document = hwp5::read_document(&output).unwrap().document;
    let literal_text = literal_document.plain_text();
    assert!(literal_text.contains("$x^2$"), "{literal_text:?}");
    assert!(
        literal_text.contains(r"$$\frac{a}{b}$$"),
        "{literal_text:?}"
    );
    assert!(literal_text.contains("See (1)."), "{literal_text:?}");
    assert!(equations(&output).is_empty());

    let report_schema_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../schemas/paper-build-report-v1.schema.json");
    let report_schema: serde_json::Value =
        serde_json::from_slice(&std::fs::read(report_schema_path).unwrap()).unwrap();
    let required = report_schema["required"].as_array().unwrap();
    assert!(!required.iter().any(|field| field == "math_conversions"));
    let mut report_without_conversions = report.clone();
    report_without_conversions
        .as_object_mut()
        .unwrap()
        .remove("math_conversions");
    assert!(
        jsonschema::validator_for(&report_schema)
            .unwrap()
            .is_valid(&report_without_conversions)
    );

    let latex_output = scratch.path("paper-latex.hwp");
    let latex_result = ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .args(["--map"])
        .arg(&map)
        .args(["--from"])
        .arg(&manuscript)
        .args(["--math", "latex", "-o"])
        .arg(&latex_output)
        .arg("--report")
        .output()
        .unwrap();
    assert!(
        latex_result.status.success(),
        "paper build --math latex failed: {}",
        String::from_utf8_lossy(&latex_result.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&latex_result.stdout).unwrap();
    let conversions = report["math_conversions"].as_array().unwrap();
    assert_eq!(conversions.len(), 2, "{report}");
    assert_eq!(conversions[0]["source_latex"], "x^2");
    assert_eq!(conversions[0]["hwp_script"], "x^{2}");
    assert!(conversions[0]["inline"].as_bool().unwrap());
    assert_eq!(conversions[1]["source_latex"], r"\frac{a}{b}");
    assert_eq!(conversions[1]["hwp_script"], "{a} over {b}");
    assert!(!conversions[1]["inline"].as_bool().unwrap());
    assert!(
        report["roles_used"]["equation"]
            .as_u64()
            .unwrap_or_default()
            >= 1,
        "block math should use the map's equation role: {report}"
    );
    let rendered = equations(&latex_output);
    assert!(
        rendered.contains(&("x^{2}".to_owned(), true)),
        "{rendered:?}"
    );
    assert!(
        rendered.contains(&("{a} over {b}".to_owned(), true)),
        "{rendered:?}"
    );

    let hwp_output = scratch.path("paper-hwp-math.hwp");
    let hwp_result = ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .args(["--map"])
        .arg(&map)
        .args(["--from"])
        .arg(&manuscript)
        .args(["--math", "hwp", "-o"])
        .arg(&hwp_output)
        .arg("--report")
        .output()
        .unwrap();
    assert!(
        hwp_result.status.success(),
        "paper build --math hwp failed: {}",
        String::from_utf8_lossy(&hwp_result.stderr)
    );
    let hwp_report: serde_json::Value = serde_json::from_slice(&hwp_result.stdout).unwrap();
    assert!(
        hwp_report["math_conversions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let hwp_equations = equations(&hwp_output);
    assert!(
        hwp_equations.contains(&("x^2".to_owned(), true)),
        "{hwp_equations:?}"
    );
    assert!(
        hwp_equations.contains(&(r"\frac{a}{b}".to_owned(), true)),
        "{hwp_equations:?}"
    );

    let unsupported_manuscript = scratch.path("unsupported-paper.md");
    std::fs::write(
        &unsupported_manuscript,
        format!("{text}\n\n$x + \\unknown$\n"),
    )
    .unwrap();
    let unsupported_output = scratch.path("unsupported-paper.hwp");
    let unsupported = ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .args(["--map"])
        .arg(&map)
        .args(["--from"])
        .arg(&unsupported_manuscript)
        .args(["--math", "latex", "-o"])
        .arg(&unsupported_output)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    let error = String::from_utf8_lossy(&unsupported.stderr);
    assert!(error.contains(r"\unknown"), "{error}");
    assert!(error.contains("source line"), "{error}");
    assert!(error.contains("--math hwp"), "{error}");
    assert!(error.contains("docs/manual/authoring.md"), "{error}");
    assert!(
        !unsupported_output.exists(),
        "a rejected manuscript must not be published"
    );
}

#[test]
fn new_hwp_flag_keeps_hancom_equation_script() {
    let scratch = Scratch::new();
    let markdown = scratch.path("hwp-script.md");
    std::fs::write(&markdown, "$a over b$").unwrap();
    let output = scratch.path("hwp-script.hwpx");
    let result = ahwp()
        .args(["new", "--from"])
        .arg(&markdown)
        .args(["--math", "hwp", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(equations(&output), [("a over b".to_owned(), true)]);
}

#[test]
fn markdown_export_roundtrips_hancom_space_markers_with_hwp_math() {
    let scratch = Scratch::new();
    let markdown = scratch.path("latex-math.md");
    std::fs::write(
        &markdown,
        "Inline $\\text{when x > 0}$.\n\n$$\\text{block x y}$$\n",
    )
    .unwrap();

    let original = scratch.path("original.hwp");
    let created = ahwp()
        .args(["new", "--from"])
        .arg(&markdown)
        .args(["--math", "latex", "-o"])
        .arg(&original)
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "new --math latex failed: {}",
        String::from_utf8_lossy(&created.stderr)
    );
    let expected = vec![
        "rm \"when~x~>~0\" it".to_owned(),
        "rm \"block~x~y\" it".to_owned(),
    ];
    let original_scripts: Vec<_> = equations(&original)
        .into_iter()
        .map(|(script, _)| script)
        .collect();
    assert_eq!(original_scripts, expected);

    let exported = ahwp()
        .arg("cat")
        .arg(&original)
        .args(["--format", "markdown"])
        .output()
        .unwrap();
    assert!(
        exported.status.success(),
        "cat --format markdown failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let roundtrip_markdown = scratch.path("roundtrip.md");
    std::fs::write(&roundtrip_markdown, &exported.stdout).unwrap();

    let roundtrip = scratch.path("roundtrip.hwp");
    let rebuilt = ahwp()
        .args(["new", "--from"])
        .arg(&roundtrip_markdown)
        .args(["--math", "hwp", "-o"])
        .arg(&roundtrip)
        .output()
        .unwrap();
    assert!(
        rebuilt.status.success(),
        "new --math hwp failed: {}",
        String::from_utf8_lossy(&rebuilt.stderr)
    );
    let roundtrip_scripts: Vec<_> = equations(&roundtrip)
        .into_iter()
        .map(|(script, _)| script)
        .collect();
    assert_eq!(
        roundtrip_scripts, expected,
        "Markdown export followed by --math hwp must preserve Hancom space markers"
    );
}
