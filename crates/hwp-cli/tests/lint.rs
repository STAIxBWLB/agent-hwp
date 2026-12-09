//! `hwp lint` integration suite — the ROADMAP SC1 acceptance harness (plan
//! 02.3-04). Every SC1 clause gets a named test: the full 10-rule table fires
//! on an all-violations fixture, the 8 embedded templates stay silent, exit
//! codes follow D-05, human output follows D-07, `--json` validates against the
//! published hwp-lint-report-v1 schema (D-06), stdin works (D-08), and binary
//! .hwpx input flows through the same engine with the D-02 note (D-01/D-02).
//! Generated preset documents are gated too (#141): linting a `--preset`
//! document must not flag the engine's own list numbering as typed marks.
//!
//! CI-safe by construction: text fixtures written to per-test tmp dirs, .hwpx
//! inputs generated via `hwp new --from` — no committed fixtures, no fonts, no
//! network.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[path = "common/child_io.rs"]
mod child_io;

fn hwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .args(["--lang", "en", "--ascii", "--color=never"])
        .env("COLUMNS", "80");
    command
}

fn repo(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative)
}

fn test_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("hwp-cli-lint-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// The full rule table (ROADMAP SC1 + D-05).
const ALL_RULES: [&str; 10] = [
    "notation-date",
    "notation-time",
    "notation-money",
    "notation-attach-colon",
    "notation-attach-number",
    "notation-end-dot",
    "notation-punctuation",
    "ai-style-marks",
    "struct-item-mark",
    "struct-roman-heading",
];

/// One §6-derived violation per rule ID, plus the sanctioned counter-examples
/// that must stay silent (adopted research Open Question 6: inline `const
/// &str`, no committed data file). The ASCII roman numeral is a paragraph, not
/// a `#` heading — a heading acquires the profile's auto-number prefix
/// (`**1. …**`) on the markdown→IR→markdown round-trip, which would mask the
/// numeral from `struct-roman-heading` on binary input.
const ALL_VIOLATIONS: &str = r"I. 사업 개요

시행: 2020.7.8

회의는 오후 3시 20분에 열립니다.

예산: 345천원

기간: 4. 23.~6. 15.

원장:김갑동

■ 주요 지시 사항

가. 항목 내용

**가. 항목**

□ 개최 결과
○ 참석 현황

# Ⅰ. 개요

제3.01.호에 따라 v2.05.1 기준을 적용합니다.

참고: https://example.com/2020.7.8/notice 및 [공지](https://example.com/1985.09.06/x)입니다.

| 항목 | 내용 |
| --- | --- |
| 날짜 | 2020.7.8 |
| 시각 | 오후 3시 20분 |

```
2020.7.8
오후 3시 20분
```

붙임: 계획서

붙임  1. 계획서 1부

끝
";

/// A warnings-only input (a single notation-date violation, no 공문서 marker,
/// no error-severity rule).
const WARNINGS_ONLY: &str = "날짜: 2020.7.8\n";

/// Parses the first line of each D-07 finding, skipping the report framing and continuations.
fn findings(stdout: &str) -> Vec<(u32, String)> {
    stdout
        .lines()
        .filter_map(|line| {
            line.strip_prefix("  x  error: ")
                .or_else(|| line.strip_prefix("  !  warning: "))
        })
        .map(|finding| {
            let (line, detail) = finding.split_once(": ").expect("line number");
            let (rule, message) = detail.split_once(": ").expect("rule and message");
            assert!(!message.is_empty(), "{finding}");
            (line.parse().expect("numeric line number"), rule.to_owned())
        })
        .collect()
}

fn rule_ids(stdout: &str) -> BTreeSet<String> {
    findings(stdout).into_iter().map(|(_, rule)| rule).collect()
}

fn all_rules() -> BTreeSet<String> {
    ALL_RULES.iter().map(|s| (*s).to_owned()).collect()
}

/// `hwp lint <file>`; asserts the run itself succeeded.
fn lint_ok(path: &Path) -> Output {
    let out = hwp().arg("lint").arg(path).output().expect("hwp lint");
    assert!(
        out.status.success(),
        "hwp lint {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// Writes `content` to `name` inside `dir` and returns the path.
fn write_md(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

/// Generates a .hwpx from markdown via `hwp new --from` (the in-test document
/// factory — no committed binary fixtures).
fn new_hwpx(md: &Path, out: &Path) {
    let made = hwp()
        .args(["new", "--from"])
        .arg(md)
        .arg("-o")
        .arg(out)
        .output()
        .expect("hwp new");
    assert!(
        made.status.success(),
        "hwp new --from {}: {}",
        md.display(),
        String::from_utf8_lossy(&made.stderr)
    );
}

/// Synthesizes an HWP and its reviewed role map with both passing and violating paper content.
fn new_venue_hwp(dir: &Path, stem: &str, failing: bool) -> (PathBuf, PathBuf) {
    use hwp_cli::paper_map::inspect;
    use hwp_model::{Caption, CaptionDirection, CaptionSide, Control, StyleId};

    let abstract_ko = if failing {
        "이것은초록이너무깁니다"
    } else {
        "초록"
    };
    let abstract_en = if failing { "one two three" } else { "one two" };
    let keywords = if failing {
        "one, two, three"
    } else {
        "one, two"
    };
    let reference = if failing {
        "한국어 문헌 (2021), DOI 없음"
    } else {
        "[1] Lee (2020), https://doi.org/10.1/a"
    };
    let title = if failing { "" } else { "Fixture\n\n" };
    let source = format!(
        "{title}{abstract_ko}\n\n{abstract_en}\n\n{keywords}\n\n{reference}\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n"
    );
    let mut document = hwp_convert::from_markdown(&source);
    document.metadata.title = (!failing).then(|| "Fixture".to_owned());
    document.metadata.author = failing.then(|| "Ada Lee".to_owned());

    let labels = [
        ("Title", if failing { "" } else { "Fixture" }),
        ("Abstract", abstract_ko),
        ("AbstractEn", abstract_en),
        ("Keywords", keywords),
        ("Reference", reference),
    ];
    let base_style = document.header.styles.first().cloned().unwrap_or_default();
    for (name, text) in labels {
        let style_id = document.header.styles.len();
        let mut style = base_style.clone();
        style.name = name.to_owned();
        style.english_name.clear();
        style.attr &= !7;
        style.kind_unknown = false;
        document.header.styles.push(style);
        if !text.is_empty() {
            for paragraph in document
                .sections
                .iter_mut()
                .flat_map(|section| &mut section.paragraphs)
            {
                if paragraph.own_text() == text {
                    paragraph.style = StyleId(style_id as u16);
                }
            }
        }
    }

    let caption_paragraphs = if failing {
        vec![hwp_convert::from_markdown("표 캡션").sections[0].paragraphs[0].clone()]
    } else {
        ["Table 1 결과", "English table caption"]
            .into_iter()
            .map(|text| hwp_convert::from_markdown(text).sections[0].paragraphs[0].clone())
            .collect()
    };
    let mut found_table = false;
    for paragraph in document
        .sections
        .iter_mut()
        .flat_map(|section| &mut section.paragraphs)
    {
        for control in &mut paragraph.controls {
            if let Control::Table(table) = control {
                table.caption = Some(Caption {
                    side: if failing {
                        CaptionSide::Bottom
                    } else {
                        CaptionSide::Top
                    },
                    direction: CaptionDirection::Horizontal,
                    gap: 0,
                    width: None,
                    last_width: 0,
                    paragraphs: caption_paragraphs.clone(),
                });
                found_table = true;
            }
        }
    }
    assert!(
        found_table,
        "synthetic manuscript contains its table object"
    );

    let map = inspect(&document, "fixture-template".to_owned());
    let binary = dir.join(format!("{stem}.hwp"));
    hwp5::write_document(&document, &binary, &hwp5::WriteOptions::default()).unwrap();
    let map_path = dir.join(format!("{stem}-map.json"));
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    (binary, map_path)
}

fn venue_map_with_caption_sides(dir: &Path, stem: &str, figure: &str, table: &str) -> PathBuf {
    let (_, map_path) = new_venue_hwp(dir, stem, false);
    let mut map: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    map["caption_placement"] = serde_json::json!({"figure": figure, "table": table});
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    map_path
}

/// The published hwp-lint-report-v1 schema as a compiled validator (D-06).
fn lint_report_validator() -> jsonschema::Validator {
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../../../schemas/lint-report-v1.schema.json")).unwrap();
    jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap()
}

#[test]
fn fires_every_rule() {
    let dir = test_dir("fires-every-rule");
    let md = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);

    let out = lint_ok(&md);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        rule_ids(&stdout),
        all_rules(),
        "every rule in the table fires on the all-violations fixture:\n{stdout}"
    );

    // Per-rule counts pin the sanctioned counter-examples silent: the URLs
    // (inline + bare), 제3.01.호, v2.05.1, the `| --- |` table and the fenced
    // code block add nothing; the `□ `/`○ ` ladder and the U+2160 heading add
    // nothing; the bold-wrapped `**가. 항목**` yields exactly one finding.
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for (_, rule) in findings(&stdout) {
        *counts.entry(rule).or_default() += 1;
    }
    let count = |rule: &str| counts.get(rule).copied().unwrap_or(0);
    assert_eq!(count("notation-date"), 1, "URL/ho-citation/version masks");
    assert_eq!(count("notation-time"), 1, "table/code blocks stay silent");
    assert_eq!(count("notation-money"), 1);
    assert_eq!(
        count("notation-punctuation"),
        2,
        "tilde range + tight colon"
    );
    assert_eq!(count("ai-style-marks"), 1, "□ /○ ladder stays silent");
    assert_eq!(
        count("struct-item-mark"),
        2,
        "typed mark + exactly one bold-wrapped mark"
    );
    assert_eq!(
        count("struct-roman-heading"),
        1,
        "U+2160 heading stays silent"
    );
    assert_eq!(count("notation-attach-colon"), 1);
    assert_eq!(
        count("notation-attach-number"),
        2,
        "typed `1.` + `1부` quantity"
    );
    assert_eq!(count("notation-end-dot"), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn silent_on_embedded_templates() {
    let templates_dir = repo("skills/hwp/templates");
    let mut templates: Vec<PathBuf> = std::fs::read_dir(&templates_dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    templates.sort();
    assert_eq!(
        templates.len(),
        8,
        "the embedded template corpus is exactly 8 files: {templates:?}"
    );
    for template in templates {
        let out = lint_ok(&template);
        assert!(
            findings(&String::from_utf8_lossy(&out.stdout)).is_empty(),
            "{}: zero findings expected, got:\n{}",
            template.display(),
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

#[test]
fn preset_generated_documents_lint_silent() {
    // #141 regression gate: a preset installs the eight-level engine
    // numbering, and the reconstruction re-emits each item's ordinal as a GFM
    // digit marker (`1. `) — never as literal text. Linting the generated
    // document must therefore not flag the engine's own numbering as typed
    // marks (the markdown-source gate in `silent_on_embedded_templates` does
    // not cover this path). `report` and `plan` are the affected presets.
    let dir = test_dir("preset-generated");
    for (template, preset) in [("report.md", "report"), ("plan.md", "plan")] {
        let hwpx = dir.join(format!("{preset}.hwpx"));
        let made = hwp()
            .args(["new", "--from"])
            .arg(repo(&format!("skills/hwp/templates/{template}")))
            .args(["--preset", preset, "--output"])
            .arg(&hwpx)
            .output()
            .expect("hwp new --preset");
        assert!(
            made.status.success(),
            "hwp new --preset {preset}: {}",
            String::from_utf8_lossy(&made.stderr)
        );
        let out = lint_ok(&hwpx);
        assert!(
            findings(&String::from_utf8_lossy(&out.stdout)).is_empty(),
            "preset-generated {preset} document must lint silent, got:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn typed_item_mark_in_generated_document_still_fires() {
    // #141 positive control: a hand-typed rung mark inside a list item
    // survives the markdown→IR→markdown round-trip as item text and must
    // still be caught when linting the generated binary document.
    let dir = test_dir("typed-mark-binary");
    let md = write_md(&dir, "typed-mark.md", "- 가. 직접 입력한 부호입니다\n");
    let hwpx = dir.join("typed-mark.hwpx");
    new_hwpx(&md, &hwpx);

    let out = lint_ok(&hwpx);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        rule_ids(&stdout),
        BTreeSet::from(["struct-item-mark".to_owned()]),
        "typed mark inside a list item fires on binary input:\n{stdout}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exit_code_policy() {
    let dir = test_dir("exit-code-policy");
    let all = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);
    let warnings = write_md(&dir, "warnings-only.md", WARNINGS_ONLY);

    // D-05: findings are advisory — the default run exits 0 even with
    // error-severity findings present.
    let default = hwp().arg("lint").arg(&all).output().unwrap();
    assert!(
        default.status.success(),
        "default exits 0 with findings present: {}",
        String::from_utf8_lossy(&default.stderr)
    );

    // --strict exits 1 only when an error-severity finding exists (the
    // fixture carries struct-item-mark and struct-roman-heading).
    let strict = hwp().args(["lint", "--strict"]).arg(&all).output().unwrap();
    assert!(
        !strict.status.success(),
        "--strict exits 1 on error-severity findings"
    );

    // --strict with warnings only still exits 0.
    let strict_warnings = hwp()
        .args(["lint", "--strict"])
        .arg(&warnings)
        .output()
        .unwrap();
    assert!(
        strict_warnings.status.success(),
        "--strict exits 0 on warnings-only input: {}",
        String::from_utf8_lossy(&strict_warnings.stderr)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn json_matches_schema_v1() {
    let dir = test_dir("json-schema");
    let validator = lint_report_validator();

    // Markdown input — findings carry no `context` (no conversion involved).
    let md = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);
    let out = hwp()
        .args(["lint", "--json"])
        .arg(&md)
        .output()
        .expect("hwp lint --json");
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        validator.is_valid(&value),
        "schema rejected markdown report: {value}"
    );
    assert_eq!(value["contract"], "hwp-lint-report-v1");
    assert_eq!(value["schema_version"], "1.0");
    let md_findings = value["findings"].as_array().unwrap();
    assert!(!md_findings.is_empty());
    for finding in md_findings {
        assert!(
            finding.get("context").is_none(),
            "markdown findings carry no context: {finding}"
        );
    }

    // Generated .hwpx input — every finding carries the D-02 context note.
    let hwpx = dir.join("all-violations.hwpx");
    new_hwpx(&md, &hwpx);
    let out = hwp()
        .args(["lint", "--json"])
        .arg(&hwpx)
        .output()
        .expect("hwp lint --json");
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        validator.is_valid(&value),
        "schema rejected binary report: {value}"
    );
    let bin_findings = value["findings"].as_array().unwrap();
    assert!(!bin_findings.is_empty());
    for finding in bin_findings {
        assert!(
            finding["context"]
                .as_str()
                .unwrap_or_default()
                .contains("markdown 변환 경유"),
            "binary findings carry the D-02 note: {finding}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lint_keeps_legacy_hml_input_readable() {
    let dir = test_dir("lint-legacy-hml");
    let input = write_md(
        &dir,
        "legacy.hwp",
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><HWPML Version=\"2.8\"><HEAD/><BODY><SECTION><P><TEXT><CHAR>깨끗한 문단</CHAR></TEXT></P></SECTION></BODY></HWPML>",
    );
    let out = hwp().args(["lint", "--json"]).arg(&input).output().unwrap();
    assert!(
        out.status.success(),
        "legacy HML remains readable: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"].as_array().unwrap().is_empty(),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn human_output_format() {
    let dir = test_dir("human-output-format");
    let md = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);

    let out = lint_ok(&md);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.is_empty(), "the fixture produces findings");

    let rows = findings(&stdout);
    assert!(!rows.is_empty(), "{stdout}");
    assert!(
        rows.windows(2).all(|pair| pair[0].0 <= pair[1].0),
        "{stdout}"
    );
    assert!(
        rows.iter().all(|(_, rule)| {
            !rule.is_empty()
                && rule
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        }),
        "{stdout}"
    );
    assert!(
        stdout.lines().any(|line| line.starts_with("  x  error: ")),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("  !  warning: ")),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .last()
            .is_some_and(|line| line.starts_with("Summary:")),
        "{stdout}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stdin_markdown() {
    let dir = test_dir("stdin-markdown");
    let md = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);

    // D-08: `hwp lint -` lints piped stdin as markdown; the findings match
    // the file run exactly (human output carries no file name).
    let file_run = lint_ok(&md);
    let child = hwp()
        .args(["lint", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("hwp lint -");
    let piped = child_io::feed_and_wait(child, ALL_VIOLATIONS);
    assert!(
        piped.status.success(),
        "stdin run exits 0: {}",
        String::from_utf8_lossy(&piped.stderr)
    );
    assert_eq!(
        piped.stdout, file_run.stdout,
        "stdin findings match the file run"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn binary_input_via_markdown() {
    let dir = test_dir("binary-input");
    let md = write_md(&dir, "all-violations.md", ALL_VIOLATIONS);
    let hwpx = dir.join("all-violations.hwpx");
    new_hwpx(&md, &hwpx);

    // D-01: one engine, two feeders — the binary input fires the same rule
    // table through the shared load_document → to_markdown_with read path.
    let out = lint_ok(&hwpx);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        rule_ids(&stdout),
        all_rules(),
        "binary input fires every rule via markdown conversion:\n{stdout}"
    );

    // D-02: every JSON finding carries the via-markdown-conversion context.
    let out = hwp()
        .args(["lint", "--json"])
        .arg(&hwpx)
        .output()
        .expect("hwp lint --json");
    assert!(out.status.success());
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let bin_findings = value["findings"].as_array().unwrap();
    assert!(!bin_findings.is_empty());
    for finding in bin_findings {
        assert!(
            finding["context"]
                .as_str()
                .unwrap_or_default()
                .contains("markdown 변환 경유"),
            "D-02 context on every finding: {finding}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_examples_validate_against_schema_and_profile_contract() {
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../schemas/venue-profile-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    let directory = repo("examples/venue-profiles");
    let mut examples: Vec<_> = std::fs::read_dir(directory)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    examples.sort();
    assert_eq!(examples.len(), 3, "exactly three generic profiles ship");
    for example in examples {
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&example).unwrap()).unwrap();
        assert!(validator.is_valid(&value), "{}: {value}", example.display());
        let profile: hwp_convert::lint::VenueProfile = serde_json::from_value(value).unwrap();
        profile.validate().unwrap();
        assert!(profile.source.url.starts_with("https://"));
        assert_eq!(profile.source.read_date.len(), 10);
    }

    let invalid_overrides = [
        serde_json::json!({"id": "   "}),
        serde_json::json!({"source": {"url": "https://", "read_date": "2026-12-09"}}),
        serde_json::json!({"abstract_length": {"unit": "items", "max": 10}}),
        serde_json::json!({"abstract_en_words": {"unit": "characters", "max": 10}}),
        serde_json::json!({"keyword_count": {"unit": "words", "max": 10}}),
        serde_json::json!({"abstract_en_words": {"unit": "words"}}),
        serde_json::json!({"abstract_en_words": {"unit": "words", "max": 0}}),
        serde_json::json!({"abstract_en_words": {"unit": "words", "min": 1000001}}),
        serde_json::json!({"page_limit": 1001}),
        serde_json::json!({"required_blocks": {"all": ["abstrct_en"]}}),
        serde_json::json!({"required_blocks": {"all": ["title", "title"]}}),
        serde_json::json!({"blind_review": {"required_on": ["review", "review"]}}),
        serde_json::json!({"reference_format": {"max_count": 0}}),
        serde_json::json!({"reference_format": {"max_count": 10001}}),
    ];
    for override_value in invalid_overrides {
        let mut value = serde_json::json!({
            "contract": "venue-profile-v1",
            "id": "fixture",
            "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"}
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(override_value.as_object().unwrap().clone());
        assert!(!validator.is_valid(&value), "schema accepted {value}");
        let profile: hwp_convert::lint::VenueProfile = serde_json::from_value(value).unwrap();
        assert!(profile.validate().is_err(), "runtime accepted {profile:?}");
    }
}

#[test]
fn venue_profile_strict_exits_on_paper_rule_then_passes_when_fixed() {
    let dir = test_dir("venue-strict");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"},
  "abstract_en_words": {"unit": "words", "max": 2}
}"#,
    );
    let manuscript = write_md(
        &dir,
        "paper.md",
        "---\ntitle: Fixture\nabstract_en: one two three\n---\n\n# Body\n",
    );
    let failing = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert_eq!(failing.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&failing.stdout).unwrap();
    assert!(
        lint_report_validator().is_valid(&report),
        "venue rule IDs must remain valid under lint-report-v1: {report}"
    );
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| { finding["rule_id"] == "paper/abstract-en-words" })
    );

    std::fs::write(
        &manuscript,
        "---\ntitle: Fixture\nabstract_en: one two\n---\n\n# Body\n",
    )
    .unwrap();
    let passing = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(
        passing.status.success(),
        "{}",
        String::from_utf8_lossy(&passing.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&passing.stdout).unwrap();
    assert!(
        report["findings"].as_array().unwrap().is_empty(),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_markdown_source_passes_and_fails_each_source_paper_rule() {
    let dir = test_dir("venue-markdown-rule-matrix");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]))
        .save(dir.join("figure.png"))
        .unwrap();
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"},
  "abstract_length": {"unit": "characters", "max": 10},
  "abstract_en_words": {"unit": "words", "max": 2},
  "keyword_count": {"unit": "items", "min": 2, "max": 2},
  "required_blocks": {"all": ["title"]},
  "caption_language": "english",
  "caption_placement": {"figure": "bottom", "table": "top"},
  "blind_review": {"required_on": ["review"]},
  "reference_format": {"style": "numeric", "doi_required": true, "korean_requires_english": true, "max_count": 2}
}"#,
    );
    let failing = r#"---
authors: [{name: 'Ada Lee'}]
abstract: 이것은초록이너무깁니다
abstract_en: one two three
keywords: [one, two, three]
---

| A | B |
| --- | --- |
| 1 | 2 |
Table: 표 캡션 {#tbl:bad caption_en="English table caption"}

![그림 설명](figure.png) {#fig:bad}

Figure: ignored directive

# References

[1] English (2020), https://doi.org/10.1/a

한국어 문헌 (2021), DOI 없음

[3] Another English (2022), https://doi.org/10.1/c

# Body

Ada Lee is the author.
"#;
    let passing = r#"---
title: Fixture
authors: [{name: 'Ada Lee'}]
abstract: 초록
abstract_en: one two
keywords: [one, two]
---

| A | B |
| --- | --- |
| 1 | 2 |
Table: 결과 {#tbl:good caption_en="English table caption"}

![그림 설명](figure.png) {#fig:good caption_en="English figure caption"}

# References

[1] Lee (2020), https://doi.org/10.1/a

[2] Kim (2021), https://doi.org/10.1/b

# Body

The author contributed to the work.
"#;

    let bad_path = write_md(&dir, "bad.md", failing);
    let bad_map = venue_map_with_caption_sides(&dir, "bad-map", "top", "bottom");
    let bad = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map"])
        .arg(&bad_map)
        .args(["--strict", "--json"])
        .arg(&bad_path)
        .output()
        .unwrap();
    assert_eq!(
        bad.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    let found: BTreeSet<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|finding| finding["rule_id"].as_str().map(str::to_owned))
        .filter(|rule| rule.starts_with("paper/"))
        .collect();
    let expected: BTreeSet<_> = [
        // The page-limit rule uses synthetic page counts in hwp-convert tests;
        // asserting a renderer page count here would depend on CI system fonts.
        "paper/abstract-length",
        "paper/abstract-en-words",
        "paper/keyword-count",
        "paper/required-block",
        "paper/caption-language",
        "paper/caption-placement",
        "paper/blind-review",
        "paper/reference-format",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        found, expected,
        "Markdown source extraction missed rules: {report}"
    );
    assert!(lint_report_validator().is_valid(&report), "{report}");

    let good_path = write_md(&dir, "good.md", passing);
    let good_map = venue_map_with_caption_sides(&dir, "good-map", "bottom", "top");
    let good = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map"])
        .arg(&good_map)
        .args(["--strict", "--json"])
        .arg(&good_path)
        .output()
        .unwrap();
    assert!(
        good.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&good.stdout),
        String::from_utf8_lossy(&good.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&good.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| !finding["rule_id"]
                .as_str()
                .unwrap_or_default()
                .starts_with("paper/")),
        "valid Markdown paper must pass every venue rule: {report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_profile_c_counts_english_keywords_for_markdown() {
    let dir = test_dir("venue-profile-c-english-keywords");
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        "---\ntitle: English title\nabstract_en: A short English abstract.\nkeywords_en: [one, two, three]\n---\n\n# References\n\n[1] Doe (2020). Article title.\n",
    );
    let profile = repo("examples/venue-profiles/profile-c.json");
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["rule_id"] != "paper/keyword-count"),
        "the required English keyword list must satisfy profile-c: {report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_markdown_references_use_body_section_and_build() {
    let dir = test_dir("venue-markdown-reference-contract");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"},
  "reference_format": {"style": "numeric", "doi_required": true, "max_count": 1}
}"#,
    );
    let references = "# References\n\n[1] Lee (2020), https://doi.org/10.1/a\n";
    let unsupported_front_matter = write_md(
        &dir,
        "ignored-front-matter.md",
        &format!(
            "---\ntitle: Fixture\nauthors: [{{name: 'Ada Lee'}}]\nreferences:\n  - {{language: en, title: One, doi: '10.1/a'}}\n  - {{language: en, title: Two, doi: '10.1/b'}}\n---\n\n{references}"
        ),
    );
    let buildable = write_md(
        &dir,
        "buildable.md",
        &format!("---\ntitle: Fixture\nauthors: [{{name: 'Ada Lee'}}]\n---\n\n{references}"),
    );

    let unsupported = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&unsupported_front_matter)
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    let unsupported_error = String::from_utf8_lossy(&unsupported.stderr);
    assert!(
        unsupported_error.contains("references 필드") && unsupported_error.contains("옮기세요"),
        "{}",
        unsupported_error
    );

    let lint = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&buildable)
        .output()
        .unwrap();
    assert!(
        lint.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&lint.stdout),
        String::from_utf8_lossy(&lint.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&lint.stdout).unwrap();
    assert!(lint_report_validator().is_valid(&report), "{report}");
    assert!(
        report["findings"].as_array().unwrap().is_empty(),
        "{report}"
    );

    let template = repo("fixtures/samples/journal-template.hwp");
    let map = dir.join("paper-map.json");
    let inspect = hwp()
        .args(["paper", "inspect"])
        .arg(&template)
        .args(["--json", "-o"])
        .arg(&map)
        .output()
        .unwrap();
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let output = dir.join("built.hwp");
    let build = hwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&map)
        .arg("--from")
        .arg(&buildable)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(output.is_file());
}

#[test]
fn venue_profile_and_map_errors_name_the_flag_and_recovery_step() {
    let dir = test_dir("venue-input-error-guidance");
    let manuscript = write_md(&dir, "manuscript.md", "# Paper\n");
    let missing_profile = dir.join("missing-venue.json");
    let profile_error = hwp()
        .args(["lint", "--venue"])
        .arg(&missing_profile)
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(!profile_error.status.success());
    let profile_error = String::from_utf8_lossy(&profile_error.stderr);
    assert!(
        profile_error.contains("--venue") && profile_error.contains("venue-profile-v1 JSON"),
        "{profile_error}"
    );

    let invalid_profile = write_md(
        &dir,
        "invalid-venue.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
  "abstract_en_words": {"unit": "characters", "max": 10}
}"#,
    );
    let invalid = hwp()
        .args(["lint", "--venue"])
        .arg(&invalid_profile)
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let invalid = String::from_utf8_lossy(&invalid.stderr);
    assert!(
        invalid.contains(&invalid_profile.display().to_string())
            && invalid.contains("abstract_en_words")
            && invalid.contains("schemas/venue-profile-v1.schema.json"),
        "{invalid}"
    );

    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"}
}"#,
    );
    let (document, map_path) = new_venue_hwp(&dir, "map-error", false);
    let absent_map = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .arg(&document)
        .output()
        .unwrap();
    assert!(!absent_map.status.success());
    let absent_map = String::from_utf8_lossy(&absent_map.stderr);
    assert!(
        absent_map.contains("--map paper-map-v1.json") && absent_map.contains("ahwp paper inspect"),
        "{absent_map}"
    );

    let missing_map = dir.join("missing-paper-map.json");
    let map_error = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map"])
        .arg(&missing_map)
        .arg(&document)
        .output()
        .unwrap();
    assert!(!map_error.status.success());
    let map_error = String::from_utf8_lossy(&map_error.stderr);
    assert!(
        map_error.contains("--map") && map_error.contains("paper-map-v1 JSON"),
        "{map_error}"
    );

    let mut mismatched: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&map_path).unwrap()).unwrap();
    let role = mismatched["roles"]
        .as_object_mut()
        .and_then(|roles| roles.values_mut().next())
        .expect("synthetic map has at least one role");
    role["style"]["id"] = serde_json::json!(u16::MAX);
    let mismatched_path = write_md(
        &dir,
        "mismatched-map.json",
        &serde_json::to_string(&mismatched).unwrap(),
    );
    let mismatch = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map"])
        .arg(&mismatched_path)
        .arg(&document)
        .output()
        .unwrap();
    assert!(!mismatch.status.success());
    let mismatch = String::from_utf8_lossy(&mismatch.stderr);
    assert!(
        mismatch.contains("paper inspect") && mismatch.contains("--map"),
        "{mismatch}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_blind_review_reports_unverified_preview_as_advisory() {
    let dir = test_dir("venue-blind-review-preview");
    let (document, map) = new_venue_hwp(&dir, "clean", false);
    {
        let mut container = cfb::open_rw(&document).unwrap();
        if !container.is_stream("/PrvImage") {
            let mut preview = container.create_stream("/PrvImage").unwrap();
            std::io::Write::write_all(&mut preview, b"synthetic preview").unwrap();
        }
    }
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "preview-fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-10"},
  "blind_review": {"required_on": ["review"]}
}"#,
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map"])
        .arg(&map)
        .args(["--variant", "review", "--strict", "--json"])
        .arg(&document)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "an unverified preview is advisory when the identity scan is clean: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let preview = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["rule_id"] == "paper/blind-review")
        .expect("preview finding is retained in the blind-review rule");
    assert_eq!(preview["severity"], "warning");
    assert!(
        preview["message"]
            .as_str()
            .unwrap()
            .contains("미리보기 이미지")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_hwp_source_passes_and_fails_each_source_paper_rule() {
    let dir = test_dir("venue-hwp-rule-matrix");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"},
  "abstract_length": {"unit": "characters", "max": 10},
  "abstract_en_words": {"unit": "words", "max": 2},
  "keyword_count": {"unit": "items", "min": 2, "max": 2},
  "required_blocks": {"all": ["title"]},
  "caption_language": "english",
  "caption_placement": {"figure": "bottom", "table": "top"},
  "blind_review": {"required_on": ["review"]},
  "reference_format": {"style": "numeric", "doi_required": true, "korean_requires_english": true, "max_count": 2}
}"#,
    );
    let (bad_path, bad_map) = new_venue_hwp(&dir, "bad", true);
    let bad = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map", bad_map.to_str().unwrap(), "--strict", "--json"])
        .arg(&bad_path)
        .output()
        .unwrap();
    assert_eq!(
        bad.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&bad.stdout).unwrap();
    let found: BTreeSet<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|finding| finding["rule_id"].as_str().map(str::to_owned))
        .filter(|rule| rule.starts_with("paper/"))
        .collect();
    let expected: BTreeSet<_> = [
        "paper/abstract-length",
        "paper/abstract-en-words",
        "paper/keyword-count",
        "paper/required-block",
        "paper/caption-language",
        "paper/caption-placement",
        "paper/blind-review",
        "paper/reference-format",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        found, expected,
        "HWP source extraction missed rules: {report}"
    );
    assert!(lint_report_validator().is_valid(&report), "{report}");

    let (good_path, good_map) = new_venue_hwp(&dir, "good", false);
    let good = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--map", good_map.to_str().unwrap(), "--strict", "--json"])
        .arg(&good_path)
        .output()
        .unwrap();
    assert!(
        good.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&good.stdout),
        String::from_utf8_lossy(&good.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&good.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| !finding["rule_id"]
                .as_str()
                .unwrap_or_default()
                .starts_with("paper/")),
        "valid HWP paper must pass every venue rule: {report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_lint_reads_built_hwpx_roles_from_a_paper_map() {
    use hwp_cli::paper_map::{
        Confidence, NameEvidence, PaperRole, PaperStyle, RoleProposal, StyleKind,
    };

    let dir = test_dir("venue-built-hwpx");
    let mut document = hwp_convert::from_markdown("Too many words here\n");
    document.header.styles[0].name = "Abstract".to_owned();
    for paragraph in &mut document.sections[0].paragraphs {
        paragraph.style = hwp_model::StyleId(0);
    }
    let binary = dir.join("paper.hwpx");
    hwpx::write_document(&document, &binary).unwrap();

    let mut map = hwp_cli::paper_map::inspect(&document, "fixture-template".to_owned());
    map.roles.insert(
        PaperRole::Abstract,
        RoleProposal {
            style: PaperStyle {
                id: 0,
                name: "Abstract".to_owned(),
                english_name: String::new(),
                kind: StyleKind::Paragraph,
                body_paragraphs: 1,
            },
            confidence: Confidence::High,
            evidence: NameEvidence::Name,
        },
    );
    let map_path = dir.join("map.json");
    std::fs::write(&map_path, serde_json::to_vec(&map).unwrap()).unwrap();
    let profile_path = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-09"},
  "abstract_length": {"unit": "characters", "max": 3}
}"#,
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(profile_path)
        .args(["--map"])
        .arg(map_path)
        .args(["--strict", "--json"])
        .arg(binary)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| { finding["rule_id"] == "paper/abstract-length" })
    );
    let abstract_finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["rule_id"] == "paper/abstract-length")
        .unwrap();
    assert!(
        abstract_finding.get("context").is_none(),
        "paper IR findings do not carry the Markdown-conversion note: {abstract_finding}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
