//! `paper build` maps Markdown heading levels 1 to 4. Level 5 and 6 headings are written as body
//! text, and both the build and venue lint on the source name each one in a warning (#832).

#[path = "common/temp_path.rs"]
mod temp_path;

#[path = "common/paper_template.rs"]
mod paper_template;

use std::path::Path;
use std::process::Command;

const DEEP_HEADINGS: &str = "---\ntitle: Heading levels\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\nBody text.\n\n# References\n\n##### Domestic\n\nKim, A. (2020). Title here.\n\n###### Foreign\n\nLee, B. (2021). Another title.\n";

const SHALLOW_HEADINGS: &str = "---\ntitle: Heading levels\nauthors:\n  - name: Test Author\n---\n\n# One\n\n## Two\n\n### Three\n\n#### Four\n\nBody text.\n";

fn build(template: &Path, map: &Path, manuscript: &Path, output: &Path, lang: &str) -> String {
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["--lang", lang, "paper", "build", "--template"])
        .arg(template)
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(manuscript)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
    assert!(run.status.success(), "{stderr}");
    stderr
}

#[test]
fn paper_build_warns_for_each_level_5_and_6_heading() {
    let prefix = "ahwp-paper-heading-deep";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(&manuscript, DEEP_HEADINGS).unwrap();

    let output = temp_path::TempPath::new(prefix, "en.hwp");
    let stderr = build(&template, &map, &manuscript, &output, "en");
    for expected in [
        "Level 5 heading \"Domestic\" is written as body text; paper build supports heading levels 1 to 4",
        "Level 6 heading \"Foreign\" is written as body text; paper build supports heading levels 1 to 4",
    ] {
        assert_eq!(stderr.matches(expected).count(), 1, "{expected}: {stderr}");
    }
    let texts: Vec<String> = hwp5::read_document(&output)
        .unwrap()
        .document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .map(|paragraph| paragraph.own_text())
        .collect();
    assert!(
        texts.iter().any(|text| text.trim() == "Domestic"),
        "{texts:?}"
    );

    let output = temp_path::TempPath::new(prefix, "ko.hwp");
    let stderr = build(&template, &map, &manuscript, &output, "ko");
    for expected in [
        "5단계 제목 \"Domestic\"은(는) 본문 텍스트로 작성합니다. paper build는 1~4단계 제목만 지원합니다",
        "6단계 제목 \"Foreign\"은(는) 본문 텍스트로 작성합니다. paper build는 1~4단계 제목만 지원합니다",
    ] {
        assert_eq!(stderr.matches(expected).count(), 1, "{expected}: {stderr}");
    }
}

#[test]
fn paper_build_does_not_warn_for_levels_1_to_4() {
    let prefix = "ahwp-paper-heading-shallow";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(&manuscript, SHALLOW_HEADINGS).unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let stderr = build(&template, &map, &manuscript, &output, "en");
    assert!(!stderr.contains("heading levels 1 to 4"), "{stderr}");
}

#[test]
fn venue_lint_on_source_warns_for_level_5_and_6_headings() {
    let prefix = "ahwp-paper-heading-lint";
    let profile = temp_path::TempPath::new(prefix, "venue.json");
    std::fs::write(
        &profile,
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-14"},
  "reference_format": {"style": "numeric", "max_count": 20}
}"#,
    )
    .unwrap();
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(&manuscript, DEEP_HEADINGS).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["--lang", "en", "lint", "--venue"])
        .arg(&*profile)
        .arg(&*manuscript)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    for expected in [
        "Level 5 heading \"Domestic\" is written as body text; paper build supports heading levels 1 to 4",
        "Level 6 heading \"Foreign\" is written as body text; paper build supports heading levels 1 to 4",
    ] {
        assert_eq!(stderr.matches(expected).count(), 1, "{expected}: {stderr}");
    }
}

fn lint_venue(profile: &Path, file: &Path, map: Option<&Path>) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["--lang", "en", "lint", "--venue"])
        .arg(profile);
    if let Some(map) = map {
        command.arg("--map").arg(map);
    }
    command.arg(file).output().unwrap()
}

fn write_profile(prefix: &str, body: &str) -> temp_path::TempPath {
    let profile = temp_path::TempPath::new(prefix, "venue.json");
    std::fs::write(
        &profile,
        format!(
            r#"{{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {{"url": "https://example.org/rules", "read_date": "2026-12-14"}},
  {body}
}}"#
        ),
    )
    .unwrap();
    profile
}

/// A `lint --strict --json` venue run: the exit status and each `paper/` finding as
/// `rule_id:severity`.
fn venue_count(profile: &Path, file: &Path, map: Option<&Path>) -> (Option<i32>, Vec<String>) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["lint", "--strict", "--json", "--venue"])
        .arg(profile);
    if let Some(map) = map {
        command.arg("--map").arg(map);
    }
    let run = command.arg(file).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&run.stdout)
        .unwrap_or_else(|_| panic!("no JSON report: {}", String::from_utf8_lossy(&run.stderr)));
    let rules = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|finding| {
            let rule = finding["rule_id"].as_str()?;
            rule.starts_with("paper/")
                .then(|| format!("{rule}:{}", finding["severity"].as_str().unwrap_or("?")))
        })
        .collect();
    (run.status.code(), rules)
}

/// Source and built venue lint count the level 5 and 6 text headings under References as
/// entries alike: two reference paragraphs and two headings are four entries, so `max_count` 4
/// passes (exit 0) and 3 reports the `paper/reference-format` error (exit 1 with `--strict`), on
/// both sides.
#[test]
fn venue_lint_counts_deep_headings_under_references_alike_for_source_and_built() {
    let prefix = "ahwp-paper-heading-count";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(&manuscript, DEEP_HEADINGS).unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    build(&template, &map, &manuscript, &output, "en");
    for (max_count, expected) in [
        (4, (Some(0), Vec::<String>::new())),
        (
            3,
            (Some(1), vec!["paper/reference-format:error".to_owned()]),
        ),
    ] {
        let profile = write_profile(
            prefix,
            &format!(r#""reference_format": {{"max_count": {max_count}}}"#),
        );
        assert_eq!(
            venue_count(&profile, &manuscript, None),
            expected,
            "source, max_count {max_count}"
        );
        assert_eq!(
            venue_count(&profile, &output, Some(&map)),
            expected,
            "built, max_count {max_count}"
        );
    }
}

/// The heading check reads the Markdown source only: a figure cross-reference, which needs the
/// whole import to resolve, no longer stops venue lint on a valid manuscript.
#[test]
fn venue_lint_on_source_accepts_a_figure_cross_reference() {
    let prefix = "ahwp-paper-heading-xref";
    let dir = temp_path::TempPath::new(prefix, "dir");
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]))
        .save(dir.join("figure.png"))
        .unwrap();
    let manuscript = dir.join("manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Cross reference\n---\n\n# Methods\n\nSee @fig:arch.\n\n![Architecture](figure.png){#fig:arch}\n",
    )
    .unwrap();
    let profile = write_profile(prefix, r#""caption_language": "english""#);
    let run = lint_venue(&profile, &manuscript, None);
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

/// A heading with inline math is named as written, with or without `--math`.
#[test]
fn paper_build_names_a_math_heading_as_written() {
    let prefix = "ahwp-paper-heading-math";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Math heading\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n##### $R^2$\n\nBody.\n\n##### Fit of $R^2$ value\n\nBody.\n",
    )
    .unwrap();
    for math in [None, Some("hwp"), Some("latex")] {
        let output = temp_path::TempPath::new(prefix, "built.hwp");
        let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
        command
            .args(["--lang", "en", "paper", "build", "--template"])
            .arg(&*template)
            .arg("--map")
            .arg(&*map)
            .arg("--from")
            .arg(&*manuscript);
        if let Some(math) = math {
            command.args(["--math", math]);
        }
        let run = command.arg("-o").arg(&*output).output().unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{math:?}: {stderr}");
        for expected in [
            "Level 5 heading \"$R^2$\" is written as body text",
            "Level 5 heading \"Fit of $R^2$ value\" is written as body text",
        ] {
            assert_eq!(
                stderr.matches(expected).count(),
                1,
                "{math:?}: {expected}: {stderr}"
            );
        }
    }
}

/// The `Level N heading "..."` warnings in a stderr, in order.
fn heading_warnings(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter_map(|line| {
            let start = line.find("Level ")?;
            let line = &line[start..];
            let end = line.find(" is written as body text")?;
            Some(line[..end].to_owned())
        })
        .collect()
}

const SAME_HEADINGS: &str = "---\ntitle: Same headings\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n##### {0,1}\n\n##### Set {a, b}\n\n##### Labelled {#sec:labelled}\n\n##### Accuracy ![Trend](figure.png)\n\n![Trend](figure.png) ##### Results\n\n##### Results [@study]\n\nBody.\n\n[^n]: ##### Draft\n";

/// What both commands must name for [`SAME_HEADINGS`]: a brace group stays in the title and only
/// a `{#sec:...}` label goes, image markup and a citation read as written, an image followed by
/// `#####` on one line is a paragraph, and a heading inside a footnote definition is never in the
/// body.
const SAME_EXPECTED: [&str; 5] = [
    "Level 5 heading \"{0,1}\"",
    "Level 5 heading \"Set {a, b}\"",
    "Level 5 heading \"Labelled\"",
    "Level 5 heading \"Accuracy ![Trend](figure.png)\"",
    "Level 5 heading \"Results [@study]\"",
];

/// A folder with [`SAME_HEADINGS`], its image and a bibliography.
fn same_headings_inputs(prefix: &str) -> (temp_path::TempPath, std::path::PathBuf) {
    let dir = temp_path::TempPath::new(prefix, "dir");
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]))
        .save(dir.join("figure.png"))
        .unwrap();
    std::fs::write(
        dir.join("refs.bib"),
        "@article{study, author={Kim, Alice}, title={A study}, journal={Journal}, year={2024}}",
    )
    .unwrap();
    let manuscript = dir.join("manuscript.md");
    std::fs::write(&manuscript, SAME_HEADINGS).unwrap();
    (dir, manuscript)
}

/// `paper build --bib` names the headings from the Markdown body before citations are resolved.
#[test]
fn paper_build_names_headings_from_the_source_text() {
    let prefix = "ahwp-paper-heading-same-build";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let (dir, manuscript) = same_headings_inputs(prefix);
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["--lang", "en", "paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&manuscript)
        .arg("--bib")
        .arg(dir.join("refs.bib"))
        .arg("-o")
        .arg(&*output)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert_eq!(heading_warnings(&stderr), SAME_EXPECTED, "build: {stderr}");
}

/// Venue lint on the source names the same headings as `paper build`, from the unstripped body.
#[test]
fn source_lint_names_the_same_headings_as_paper_build() {
    let prefix = "ahwp-paper-heading-same-lint";
    let (_dir, manuscript) = same_headings_inputs(prefix);
    let profile = write_profile(prefix, r#""caption_language": "english""#);
    let run = lint_venue(&profile, &manuscript, None);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert_eq!(heading_warnings(&stderr), SAME_EXPECTED, "lint: {stderr}");
}

/// A `{#sec:...}` label and a closing `#` sequence come off in the importer's order (label at the
/// end of the source line first, then the closing hashes), so the warning names the title the
/// build writes, in `paper build` and in source lint.
#[test]
fn heading_warnings_follow_the_importer_label_and_closer_order() {
    let prefix = "ahwp-paper-heading-closer";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(
        &manuscript,
        "---\ntitle: Closers\nauthors:\n  - name: Test Author\n---\n\n# Methods\n\n##### Results ### {#sec:results}\n\nBody.\n\n##### Second {#sec:two} ###\n\nBody.\n\n##### {#sec:x} ###\n\nBody.\n",
    )
    .unwrap();
    let titles = ["Results", "Second {#sec:two}", "{#sec:x}"];
    let expected: Vec<String> = titles
        .iter()
        .map(|title| format!("Level 5 heading \"{title}\""))
        .collect();

    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let stderr = build(&template, &map, &manuscript, &output, "en");
    assert_eq!(heading_warnings(&stderr), expected, "build: {stderr}");
    let written: Vec<String> = hwp5::read_document(&output)
        .unwrap()
        .document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .map(|paragraph| paragraph.own_text().trim().to_owned())
        .collect();
    for title in titles {
        assert!(
            written.iter().any(|text| text == title),
            "the build writes {title:?}: {written:?}"
        );
    }

    let profile = write_profile(prefix, r#""caption_language": "english""#);
    let run = lint_venue(&profile, &manuscript, None);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert_eq!(heading_warnings(&stderr), expected, "lint: {stderr}");
}
