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

/// Source and built venue lint give the same reference-count result for level 5 and 6 headings
/// under References, including a formula-only one built with `--math latex`. `max_count` 2 sits
/// between the two reference paragraphs and the four entries the headings add.
#[test]
fn venue_lint_counts_deep_headings_under_references_alike_for_source_and_built() {
    let prefix = "ahwp-paper-heading-count";
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, false, |_| {});
    let manuscript = temp_path::TempPath::new(prefix, "manuscript.md");
    std::fs::write(
        &manuscript,
        DEEP_HEADINGS.replace("###### Foreign", "###### Foreign\n\n##### $R^2$"),
    )
    .unwrap();
    let output = temp_path::TempPath::new(prefix, "built.hwp");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["--lang", "en", "paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&*manuscript)
        .args(["--math", "latex", "-o"])
        .arg(&*output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let profile = write_profile(
        prefix,
        r#""reference_format": {"style": "numeric", "max_count": 2}"#,
    );
    let source = lint_venue(&profile, &manuscript, None);
    let built = lint_venue(&profile, &output, Some(&map));
    let count_finding = |run: &std::process::Output| {
        String::from_utf8_lossy(&run.stdout).contains("paper/reference-format")
    };
    assert_eq!(
        (source.status.code(), count_finding(&source)),
        (built.status.code(), count_finding(&built)),
        "source: {}\nbuilt: {}",
        String::from_utf8_lossy(&source.stdout),
        String::from_utf8_lossy(&built.stdout)
    );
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
