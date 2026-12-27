//! Compare venue reference checks on Markdown and the paper it produces.
#[path = "common/temp_path.rs"]
mod temp_path;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use temp_path::TempPath;

const CAPTIONS: &str = "![Architecture](missing.png){#fig:arch}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\nTable: Comparison {#tbl:t}\n";

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn case(name: &str, body: &str, rules: Value) -> TempPath {
    let dir = TempPath::new("venue-references", name);
    fs::create_dir_all(&*dir).unwrap();
    fs::write(
        dir.join("paper.md"),
        format!("---\ntitle: T\nauthors:\n  - name: Example\n---\n\n{body}"),
    )
    .unwrap();
    let mut profile = json!({"contract":"venue-profile-v1","id":"fixture","source":{"url":"https://example.org/rules","read_date":"2026-12-11"}});
    profile
        .as_object_mut()
        .unwrap()
        .extend(rules.as_object().unwrap().clone());
    fs::write(dir.join("profile.json"), profile.to_string()).unwrap();
    dir
}

fn lint(dir: &Path, profile: &Path, built: bool) -> Output {
    let mut command = cli();
    command
        .current_dir(dir)
        .args(["lint", "--json", "--venue"])
        .arg(profile);
    if built {
        command.args(["--map", "map.json", "paper.hwp"]);
    } else {
        command.arg("paper.md");
    }
    command.output().unwrap()
}

#[track_caller]
fn report(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn bundled_profiles_resolve_figures_and_tables() {
    let dir = case(
        "profiles",
        &format!("# One\n\nSee @fig:arch and @tbl:t.\n\n{CAPTIONS}"),
        json!({}),
    );
    for name in ["a", "b", "c"] {
        let profile = root().join(format!("examples/venue-profiles/profile-{name}.json"));
        assert!(report(lint(&dir, &profile, false))["findings"].is_array());
    }
}

#[test]
fn undefined_label_still_fails() {
    let dir = case(
        "undefined",
        "Intro.\nSee @fig:unknown.",
        json!({"reference_format":{"max_count":1}}),
    );
    let source = dir.join("paper.md");
    // Keep body text immediately after the delimiter so a trailing CR cannot
    // pair with the blank line's LF and change the number of physical lines.
    let manuscript = fs::read_to_string(&source)
        .unwrap()
        .replace("---\n\nIntro.", "---\nIntro.");
    for ending in ["\n", "\r\n", "\r"] {
        fs::write(&source, manuscript.replacen('\n', ending, 5)).unwrap();
        let out = lint(&dir, &dir.join("profile.json"), false);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(
            error.contains("undefined reference @fig:unknown at source line 7;"),
            "{ending:?}: {error}"
        );
    }
}

#[test]
fn captions_do_not_supply_entries() {
    let dir = case(
        "captions",
        &format!("# References\n\n{CAPTIONS}"),
        json!({"required_blocks":{"all":["references"]}}),
    );
    assert!(
        report(lint(&dir, &dir.join("profile.json"), false))["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule_id"] == "paper/required-block")
    );
}

fn compare(dir: &Path, entry: &str) {
    let template = root().join("fixtures/samples/journal-template.hwp");
    let out = cli()
        .current_dir(dir)
        .args(["paper", "inspect"])
        .arg(&template)
        .args(["-o", "map.json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = cli()
        .current_dir(dir)
        .args(["paper", "build", "--template"])
        .arg(template)
        .args([
            "--map",
            "map.json",
            "--from",
            "paper.md",
            "--variant",
            "review",
            "--math",
            "latex",
            "-o",
            "paper.hwp",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let built = hwp5::read_document(&dir.join("paper.hwp"))
        .unwrap()
        .document;
    assert!(
        built
            .sections
            .iter()
            .flat_map(|s| &s.paragraphs)
            .any(|p| p.own_text().trim() == entry),
        "missing built entry: {entry}"
    );
    for built in [true, false] {
        let result = report(lint(dir, &dir.join("profile.json"), built));
        assert!(
            !result["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["rule_id"] == "paper/reference-format"),
            "built={built}: {result}"
        );
    }
}

#[test]
fn formula_only_paragraph_matches_built_count() {
    let dir = case(
        "math",
        "# References\n\nStudy 2024\n\n$R^2$\n",
        json!({"reference_format":{"max_count":1}}),
    );
    compare(&dir, "Study 2024");
}

#[test]
fn deep_heading_references_match_built_author_year() {
    for h in ["#####", "######"] {
        let dir = case(
            h,
            &format!(
                "# Methods\n\n{h} Cohort 2024 {{#sec:cohort}}\n\n# References\n\n{h} Studies for @sec:cohort\n"
            ),
            json!({"reference_format":{"style":"author_year"}}),
        );
        compare(&dir, "Studies for Cohort 2024");
    }
}

#[test]
fn relative_html_image_keeps_entries_in_the_same_block() {
    let dir = case(
        "html-image",
        "# References\n\n<p>Study A</p>\n<img src=\"local.png\">\n<p>Study B</p>\n",
        json!({"reference_format":{"max_count":1}}),
    );
    image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 255]))
        .save(dir.join("local.png"))
        .unwrap();
    assert_reference_limit(&dir);
}

#[test]
fn literal_display_block_does_not_abort_reference_lint() {
    let dir = case(
        "literal-math",
        "$$\nx\n\ny\n$$ {#eq:one}\n\n# References\n\nStudy A\n\nStudy B\n",
        json!({"reference_format":{"max_count":1}}),
    );
    assert_reference_limit(&dir);
}

#[track_caller]
fn assert_reference_limit(dir: &Path) {
    let out = lint(dir, &dir.join("profile.json"), false);
    let result = report(out);
    assert!(
        result["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["rule_id"] == "paper/reference-format"),
        "{result}"
    );
}

#[test]
fn undefined_figure_caption_reference_names_its_manuscript_line() {
    let dir = case(
        "caption-label",
        "Intro.\n\n![See @fig:unknown](missing.png){#fig:arch}",
        json!({"reference_format":{"max_count":1}}),
    );
    let out = lint(&dir, &dir.join("profile.json"), false);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "undefined reference in caption passed lint"
    );
    assert!(
        error.contains("undefined reference @fig:unknown at source line 9;"),
        "{error}"
    );
}
