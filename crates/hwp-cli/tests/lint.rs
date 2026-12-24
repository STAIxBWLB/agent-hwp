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
        serde_json::json!({"required_blocks": {"all": ["authors"]}}),
        serde_json::json!({"required_blocks": {"review": ["orcid"]}}),
        serde_json::json!({"blind_review": {"required_on": ["review", "review"]}}),
        serde_json::json!({"blind_review": {"required_on": ["final"]}}),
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
fn venue_profile_rejects_identity_requirements_outside_final() {
    let dir = test_dir("venue-identity-requirements");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "required_blocks": {"all": ["authors"]}
}"#,
    );
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        "---\nauthors: [{name: Ada Lee}]\n---\n\nPaper body.\n",
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("required_blocks.all") && stderr.contains("authors"),
        "profile errors must name the prohibited block and section: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_profile_rejects_blind_review_on_final_variant() {
    let dir = test_dir("venue-blind-review-final-profile");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "blind_review": {"required_on": ["final"]}
}"#,
    );
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        "---\nauthors: [{name: 'Ada Lee'}]\n---\n\nA normal final manuscript.\n",
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--variant", "final", "--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("blind_review.required_on")
            && stderr.contains("review variant")
            && !String::from_utf8_lossy(&out.stdout).contains("paper/blind-review"),
        "final identity blocks must not self-trigger blind review: stdout={} stderr={stderr}",
        String::from_utf8_lossy(&out.stdout)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_profile_b_passes_review_with_authors_required_only_in_final() {
    let dir = test_dir("venue-profile-b-review");
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        r#"---
title: Fixture
authors: [{name: Ada Lee}]
abstract: Short abstract.
abstract_en: A concise English abstract.
keywords: [one, two, three, four, five]
keywords_en: [alpha, beta, gamma, delta, epsilon]
---

Paper body.
"#,
    );
    let profile = repo("examples/venue-profiles/profile-b.json");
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
        report["findings"].as_array().unwrap().is_empty(),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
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
    let bad = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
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
        "paper/abstract-length",
        "paper/abstract-en-words",
        "paper/keyword-count",
        "paper/required-block",
        "paper/caption-language",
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
    let validator = lint_report_validator();
    assert!(
        validator.is_valid(&report),
        "venue report rejected by schema: {report}"
    );

    let good_path = write_md(&dir, "good.md", passing);
    let good = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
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
fn lint_report_schema_accepts_nested_venue_rule_ids() {
    let dir = test_dir("nested-venue-rule-id-schema");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "abstract_length": {"unit": "characters", "max": 1}
}"#,
    );
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        "---\nabstract: More than one character\n---\n\nBody text.\n",
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["findings"].as_array().unwrap().len(), 1, "{report}");
    report["findings"][0]["rule_id"] = serde_json::json!("paper/abstract/length");
    assert!(
        lint_report_validator().is_valid(&report),
        "lint-report-v1 must accept nested venue rule ids: {report}"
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

    let over_limit = write_md(
        &dir,
        "over-limit.md",
        "---\ntitle: English title\nabstract_en: A short English abstract.\nkeywords_en: [one, two, three, four, five, six, seven]\n---\n\n# References\n\n[1] Doe (2020). Article title.\n",
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&over_limit)
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let finding = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["rule_id"] == "paper/keyword-count")
        .expect("profile-c counts over-limit English keywords");
    assert!(
        finding["message"]
            .as_str()
            .unwrap()
            .contains("키워드 수 7개"),
        "{finding}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_required_references_come_from_the_markdown_body() {
    let dir = test_dir("venue-required-references");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "required_blocks": {"all": ["references"]}
}"#,
    );
    let front_matter_only = write_md(
        &dir,
        "front-matter-only.md",
        "---\nreferences: [{title: Unsupported front matter entry}]\n---\n\nBody text.\n",
    );
    let missing = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&front_matter_only)
        .output()
        .unwrap();
    assert_eq!(
        missing.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let report = serde_json::from_slice::<serde_json::Value>(&missing.stdout);
    assert!(
        report.is_ok(),
        "front matter references are ignored and reported as a missing body block: {}",
        String::from_utf8_lossy(&missing.stderr)
    );
    let report = report.unwrap();
    assert!(
        report.get("error").is_none(),
        "front matter metadata must not be parsed as a reference list: {report}"
    );
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["rule_id"] == "paper/required-block"
                    && finding["message"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("references")
            }),
        "{report}"
    );
    assert!(lint_report_validator().is_valid(&report), "{report}");

    let body_section = write_md(
        &dir,
        "body-section.md",
        "---\ntitle: Fixture\n---\n\n# References\n\n[1] Doe (2020). Article title.\n",
    );
    let valid = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&body_section)
        .output()
        .unwrap();
    assert!(
        valid.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&valid.stdout),
        String::from_utf8_lossy(&valid.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&valid.stdout).unwrap();
    assert!(
        report["findings"].as_array().unwrap().is_empty(),
        "{report}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

const REQUIRED_REFERENCES_PROFILE: &str = r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "required_blocks": {"all": ["references"]}
}"#;

fn lint_required_references_case(name: &str, markdown: &str) -> Output {
    let dir = test_dir(name);
    let profile = write_md(&dir, "profile.json", REQUIRED_REFERENCES_PROFILE);
    let manuscript = write_md(&dir, "manuscript.md", markdown);
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn assert_required_references_present(name: &str, markdown: &str) {
    let out = lint_required_references_case(name, markdown);
    assert!(
        out.status.success(),
        "expected emitted references: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"].as_array().unwrap().is_empty(),
        "expected no missing-reference finding: {report}"
    );
}

fn assert_required_references_missing(name: &str, markdown: &str) {
    let out = lint_required_references_case(name, markdown);
    assert_eq!(
        out.status.code(),
        Some(1),
        "expected no emitted reference entries: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["rule_id"] == "paper/required-block"),
        "{report}"
    );
}

#[test]
fn venue_required_references_accepts_labeled_english_heading() {
    assert_required_references_present(
        "venue-reference-heading-label-en",
        "# References {#sec:refs}\n\n[1] Doe (2020). Article title.\n",
    );
}

#[test]
fn venue_required_references_accepts_labeled_korean_heading() {
    assert_required_references_present(
        "venue-reference-heading-label-ko",
        "# 참고문헌 {#sec:refs-ko}\n\n김 (2020). 논문 제목.\n",
    );
}

#[test]
fn venue_required_references_ignores_comment_only_section() {
    assert_required_references_missing(
        "venue-reference-comment-only",
        "# References\n\n<!-- placeholder -->\n",
    );
}

#[test]
fn venue_required_references_ignores_link_definition_only_section() {
    assert_required_references_missing(
        "venue-reference-link-definition-only",
        "# References\n\n[paper]: https://example.test\n",
    );
}

#[test]
fn venue_required_references_does_not_count_empty_setext_heading() {
    assert_required_references_missing(
        "venue-reference-empty-setext-en",
        "References\n==========\n",
    );
}

#[test]
fn venue_required_references_does_not_count_empty_korean_setext_heading() {
    assert_required_references_missing("venue-reference-empty-setext-ko", "참고문헌\n==========\n");
}

#[test]
fn venue_required_references_ignores_figure_label_attribute_as_entry() {
    assert_required_references_missing(
        "venue-reference-image-label-only",
        "# References\n\n![plate](figure.png) {#fig:plate}\n",
    );
}

#[test]
fn venue_required_references_accepts_strikethrough_heading() {
    assert_required_references_present(
        "venue-reference-strikethrough-heading",
        "# ~~References~~\n\n[1] Doe (2020). Article title.\n",
    );
}

#[test]
fn venue_required_references_ignores_native_table_caption_directive() {
    assert_required_references_missing(
        "venue-reference-table-caption-only",
        "# References\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\nTable: Table caption {#tbl:only-caption}\n",
    );
}

fn lint_caption_language_case(name: &str, markdown: &str) -> Output {
    let dir = test_dir(name);
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "caption_language": "english"
}"#,
    );
    let manuscript = write_md(&dir, "manuscript.md", markdown);
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

#[test]
fn venue_caption_language_ignores_images_inside_footnote_definitions() {
    let out = lint_caption_language_case(
        "venue-footnote-caption",
        "Footnote reference[^note].\n\n[^note]: ![한국어 설명](figure.png) {#fig:note}\n",
    );
    assert!(
        out.status.success(),
        "footnote images do not emit native captions: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["rule_id"] != "paper/caption-language"),
        "{report}"
    );
}

#[test]
fn venue_caption_language_checks_caption_en_for_empty_alt_text() {
    let out = lint_caption_language_case(
        "venue-empty-alt-caption",
        "![ ](figure.png) {#fig:empty caption_en=\"결과\"}\n",
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "a labeled emitted caption uses the required English text: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["rule_id"] == "paper/caption-language"),
        "{report}"
    );
}

#[test]
fn venue_caption_language_rejects_empty_english_caption() {
    let out = lint_caption_language_case(
        "venue-empty-english-caption",
        "![](figure.png) {#fig:empty}\n",
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "an empty emitted caption does not satisfy English: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["rule_id"] == "paper/caption-language"),
        "{report}"
    );
}

fn lint_blind_review_case(name: &str, body: &str, with_image: bool) -> Output {
    let dir = test_dir(name);
    if with_image {
        image::RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]))
            .save(dir.join("figure.png"))
            .unwrap();
    }
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"},
  "blind_review": {"required_on": ["review"]}
}"#,
    );
    let manuscript = write_md(
        &dir,
        "manuscript.md",
        &format!("---\nauthors:\n  - name: Ada Lee\n---\n\n{body}\n"),
    );
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .args(["--strict", "--json"])
        .arg(&manuscript)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn assert_blind_review_detects(name: &str, body: &str) {
    let out = lint_blind_review_case(name, body, false);
    assert_eq!(
        out.status.code(),
        Some(1),
        "emitted author identity must be detected: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["rule_id"] == "paper/blind-review"),
        "{report}"
    );
}

fn assert_blind_review_ignores(name: &str, body: &str, with_image: bool) {
    let out = lint_blind_review_case(name, body, with_image);
    assert!(
        out.status.success(),
        "non-emitted source must not trigger a blind-review finding: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["rule_id"] != "paper/blind-review"),
        "{report}"
    );
}

#[test]
fn venue_blind_review_detects_emphasis_split_identity() {
    assert_blind_review_detects("venue-blind-emphasis", "Ada **Lee** contributed.");
}

#[test]
fn venue_blind_review_detects_soft_break_identity() {
    assert_blind_review_detects("venue-blind-soft-break", "Ada\nLee contributed.");
}

#[test]
fn venue_blind_review_detects_hard_break_identity() {
    assert_blind_review_detects("venue-blind-hard-break", "Ada  \nLee contributed.");
}

#[test]
fn venue_blind_review_ignores_html_comment_identity() {
    assert_blind_review_ignores("venue-blind-comment", "<!-- Ada Lee -->", false);
}

#[test]
fn venue_blind_review_ignores_unreferenced_link_definition_identity() {
    assert_blind_review_ignores(
        "venue-blind-link-definition",
        "[Ada Lee]: https://example.test",
        false,
    );
}

#[test]
fn venue_blind_review_ignores_unlabeled_image_alt_identity() {
    assert_blind_review_ignores("venue-blind-image-alt", "![Ada Lee](figure.png)", true);
}

#[test]
fn venue_caption_language_ignores_tables_inside_footnote_definitions() {
    let out = lint_caption_language_case(
        "venue-footnote-table-caption",
        "Footnote[^note].\n\n[^note]:\n    | A | B |\n    | --- | --- |\n    | 1 | 2 |\n\n    Table: 표 캡션 {#tbl:note}\n",
    );
    assert!(
        out.status.success(),
        "footnote tables do not emit native captions: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|finding| finding["rule_id"] != "paper/caption-language"),
        "{report}"
    );
}

#[test]
fn venue_profile_errors_name_the_flag_and_recovery_step() {
    let dir = test_dir("venue-profile-errors");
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
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn venue_lint_refuses_built_document_inputs_without_a_map() {
    let dir = test_dir("venue-built-input-refused");
    let profile = write_md(
        &dir,
        "profile.json",
        r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-11"}
}"#,
    );
    let built_document = repo("fixtures/samples/journal-template.hwp");
    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .arg(&built_document)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("--venue") && stderr.contains("--map"),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Venue rules on documents built by `ahwp paper build` (#819). The template is
// the committed, anonymized `fixtures/samples/journal-template.hwp`; its map is
// regenerated per test with `paper inspect`. No assertion depends on fonts:
// page-limit only compares a forced lower bound against a limit of one page.

const BUILT_MANUSCRIPT: &str = r#"---
title: 가상 자료의 반복 관측
title_en: Repeated observations of fictional data
authors:
  - name: 가상저자 윤새벽
    affiliation: 모형과학원
abstract: 가상 자료에서 세 번의 관측을 비교한다.
abstract_en: We compare three observations in a fictional data set.
keywords: [가상 자료, 반복 관측]
keywords_en: [fictional data, repeated observations]
---

# 개요

본문이다.

![그림 설명](figure.png){#fig:one caption_en="Observation chart"}

| 관측 | 값 |
| --- | --- |
| 첫째 | 2 |

Table: 관측 값 {#tbl:one caption_en="Observed values"}

References
==========

[1] A. Kim, Data study,
2025. doi:10.1234/abc

[2] 김가상, 자료 연구 (Kim, Data research), 2024. 10.5555/xyz
"#;

const BUILT_PROFILE: &str = r#"{
  "contract": "venue-profile-v1",
  "id": "fixture",
  "source": {"url": "https://example.org/rules", "read_date": "2026-12-12"},
  "abstract_length": {"unit": "characters", "max": 30},
  "abstract_en_words": {"unit": "words", "max": 20},
  "keyword_count": {"unit": "items", "min": 2, "max": 2},
  "page_limit": 1000,
  "required_blocks": {"all": ["title", "abstract", "references"]},
  "caption_language": "english",
  "caption_placement": {"figure": "bottom", "table": "top"},
  "reference_format": {"style": "numeric", "doi_required": true, "korean_requires_english": true, "max_count": 2}
}"#;

struct BuiltCase {
    dir: PathBuf,
    map: PathBuf,
}

impl BuiltCase {
    fn new(name: &str) -> Self {
        let dir = test_dir(name);
        image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
            .save(dir.join("figure.png"))
            .unwrap();
        let map = dir.join("map.json");
        let out = hwp()
            .args(["paper", "inspect"])
            .arg(repo("fixtures/samples/journal-template.hwp"))
            .arg("-o")
            .arg(&map)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Self { dir, map }
    }

    fn map_with(&self, name: &str, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        let mut map: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&self.map).unwrap()).unwrap();
        edit(&mut map);
        let path = self.dir.join(name);
        std::fs::write(&path, serde_json::to_vec(&map).unwrap()).unwrap();
        path
    }

    fn manuscript(&self, name: &str, markdown: &str) -> PathBuf {
        write_md(&self.dir, name, markdown)
    }

    /// `paper build` with the given variant; returns the built `.hwp`.
    fn build(&self, manuscript: &Path, map: &Path, variant: &str) -> PathBuf {
        self.build_with_bibliography(manuscript, map, variant, None)
    }

    fn build_with_bibliography(
        &self,
        manuscript: &Path,
        map: &Path,
        variant: &str,
        bibliography: Option<&Path>,
    ) -> PathBuf {
        let output = manuscript.with_extension(format!("{variant}.hwp"));
        let mut command = hwp();
        command
            .args(["paper", "build", "--template"])
            .arg(repo("fixtures/samples/journal-template.hwp"))
            .arg("--map")
            .arg(map);
        if let Some(bibliography) = bibliography {
            command.arg("--bib").arg(bibliography);
        }
        let out = command
            .arg("--from")
            .arg(manuscript)
            .args(["--variant", variant, "-o"])
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        output
    }

    /// `paper anonymize -o`; returns the anonymized copy.
    fn anonymize(&self, built: &Path) -> PathBuf {
        let output = built.with_extension("anon.hwp");
        let out = hwp()
            .args(["paper", "anonymize"])
            .arg(built)
            .arg("--map")
            .arg(&self.map)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        output
    }

    fn profile(&self, name: &str, edit: impl FnOnce(&mut serde_json::Value)) -> PathBuf {
        let mut profile: serde_json::Value = serde_json::from_str(BUILT_PROFILE).unwrap();
        edit(&mut profile);
        let path = self.dir.join(name);
        std::fs::write(&path, serde_json::to_vec(&profile).unwrap()).unwrap();
        path
    }
}

impl Drop for BuiltCase {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn profile_with_rule(
    case: &BuiltCase,
    name: &str,
    rule: &str,
    value: serde_json::Value,
) -> PathBuf {
    let mut profile = serde_json::json!({
        "contract": "venue-profile-v1",
        "id": "fixture",
        "source": {"url": "https://example.org/rules", "read_date": "2026-12-12"}
    });
    profile[rule] = value;
    let path = case.dir.join(name);
    std::fs::write(&path, serde_json::to_vec(&profile).unwrap()).unwrap();
    path
}

/// The `paper/*` rule ids a venue lint reports, with the exit code under `--strict`.
fn venue_rules(
    input: &Path,
    profile: &Path,
    map: Option<&Path>,
) -> (BTreeSet<String>, Option<i32>) {
    let mut command = hwp();
    command
        .args(["lint", "--strict", "--json", "--venue"])
        .arg(profile);
    if let Some(map) = map {
        command.arg("--map").arg(map);
    }
    let out = command.arg(input).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("no JSON report: {}", String::from_utf8_lossy(&out.stderr)));
    assert!(lint_report_validator().is_valid(&report), "{report}");
    let rules = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|finding| finding["rule_id"].as_str())
        .filter(|rule| rule.starts_with("paper/"))
        .map(str::to_owned)
        .collect();
    (rules, out.status.code())
}

fn rules(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn assert_delimiter_only_keywords_are_missing(field: &str, name: &str) {
    let case = BuiltCase::new(&format!("venue-{name}-delimiter-only-keywords"));
    let profile = case.profile("profile.json", |profile| {
        profile["keyword_count"] = serde_json::Value::Null;
        profile["required_blocks"] = serde_json::json!({"all": [field]});
    });
    let manuscript_text = match field {
        "keywords" => {
            BUILT_MANUSCRIPT.replace("keywords: [가상 자료, 반복 관측]", r#"keywords: [","]"#)
        }
        "keywords_en" => BUILT_MANUSCRIPT.replace(
            "keywords_en: [fictional data, repeated observations]",
            r#"keywords_en: [","]"#,
        ),
        _ => panic!("unexpected keyword field {field}"),
    };
    let manuscript = case.manuscript("paper.md", &manuscript_text);
    let expected = rules(&["paper/required-block"]);
    let (markdown_rules, markdown_code) = venue_rules(&manuscript, &profile, None);
    assert_eq!(markdown_rules, expected, "Markdown {field} field");
    assert_eq!(markdown_code, Some(1), "Markdown strict status for {field}");

    let built = case.build(&manuscript, &case.map, "review");
    let (built_rules, built_code) = venue_rules(&built, &profile, Some(&case.map));
    assert_eq!(built_rules, expected, "built {field} field");
    assert_eq!(built_code, Some(1), "built strict status for {field}");
}

#[test]
fn delimiter_only_korean_keywords_are_missing_on_both_inputs() {
    assert_delimiter_only_keywords_are_missing("keywords", "korean");
}

#[test]
fn delimiter_only_english_keywords_are_missing_on_both_inputs() {
    assert_delimiter_only_keywords_are_missing("keywords_en", "english");
}

#[test]
fn venue_built_document_passes_and_fails_each_rule_in_step_with_markdown() {
    let case = BuiltCase::new("venue-built-rules");
    let profile = case.profile("profile.json", |_| {});

    // (name, manuscript edit, expected rules). Every expected rule is shared with
    // the Markdown path, so the Markdown verdict must match the built one (AC3).
    type Edit = fn(&str) -> String;
    let cases: [(&str, Edit, &[&str]); 13] = [
        ("good", |text| text.to_owned(), &[]),
        (
            "abstract-length",
            |text| {
                text.replace(
                    "세 번의 관측을 비교한다.",
                    "세 번의 관측을 아주 길고 자세하게 비교하고 정리한다.",
                )
            },
            &["paper/abstract-length"],
        ),
        (
            // A hard break inside a Korean entry's English fields joins like a space.
            "hard-break",
            |text| text.replace("(Kim, Data research)", "(Data\\\nresearch)"),
            &[],
        ),
        (
            "abstract",
            |text| {
                text.replace("in a fictional data set.", "in a fictional data set with many more words than the profile allows for an abstract here.")
            },
            &["paper/abstract-en-words"],
        ),
        (
            "keywords",
            |text| text.replace("[가상 자료, 반복 관측]", "[가상 자료, 반복 관측, 세 번째]"),
            &["paper/keyword-count"],
        ),
        (
            "caption",
            |text| {
                text.replace(
                    "caption_en=\"Observation chart\"",
                    "caption_en=\"관측 도표\"",
                )
            },
            &["paper/caption-language"],
        ),
        (
            "doi",
            |text| text.replace("doi:10.1234/abc", "DOI: unavailable"),
            &["paper/reference-format"],
        ),
        (
            "english",
            |text| text.replace(" (Kim, Data research)", ""),
            &["paper/reference-format"],
        ),
        (
            "style",
            |text| text.replace("[1] A. Kim, Data study,", "Kim, A. (2025). Data study,"),
            &["paper/reference-format"],
        ),
        (
            "count",
            |text| format!("{text}\n[3] B. Lee, Third study, 2023. 10.1234/third\n"),
            &["paper/reference-format"],
        ),
        (
            // DOI and URL text, label included, is not an English field.
            "doi-url-not-english",
            |text| {
                text.replace(
                    "(Kim, Data research), 2024. 10.5555/xyz",
                    "2024. DOI: https://doi.org/10.5555/xyz",
                )
            },
            &["paper/reference-format"],
        ),
        (
            "missing-abstract",
            |text| text.replace("abstract: 가상 자료에서 세 번의 관측을 비교한다.\n", ""),
            &["paper/required-block"],
        ),
        (
            "optional-keywords-en-omitted",
            |text| text.replace("keywords_en: [fictional data, repeated observations]\n", ""),
            &[],
        ),
    ];
    for (name, edit, expected) in cases {
        let manuscript = case.manuscript(&format!("{name}.md"), &edit(BUILT_MANUSCRIPT));
        let built = case.build(&manuscript, &case.map, "review");
        let (built_rules, built_code) = venue_rules(&built, &profile, Some(&case.map));
        assert_eq!(built_rules, rules(expected), "built verdict for {name}");
        assert_eq!(
            built_code,
            Some(if expected.is_empty() { 0 } else { 1 }),
            "--strict exit for {name}"
        );
        let (markdown_rules, _) = venue_rules(&manuscript, &profile, None);
        assert_eq!(
            markdown_rules, built_rules,
            "Markdown and built verdicts for {name}"
        );
    }
}

struct ReferenceShapeCase {
    name: &'static str,
    references: &'static str,
    keyword_count: Option<usize>,
    max_references: usize,
    expected: &'static [&'static str],
}

const REFERENCE_SHAPE_CASES: [ReferenceShapeCase; 9] = [
    ReferenceShapeCase {
        name: "loose-item",
        references: "References\n==========\n\n1. [1] A. Kim, Data study, 2025. 10.1234/abc\n\n   [2] B. Lee, Data study, 2024. 10.1234/def\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "nested-list",
        references: "References\n==========\n\n1. [1] A. Kim, Data study, 2025. 10.1234/abc\n   1. [2] B. Lee, Data study, 2024. 10.1234/def\n",
        keyword_count: None,
        max_references: 1,
        expected: &["paper/reference-format"],
    },
    ReferenceShapeCase {
        name: "code-block-only",
        references: "References\n==========\n\n```text\n[1] A. Kim, Data study, 2025. 10.1234/abc\n```\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "code-block-after-entry",
        references: "References\n==========\n\n[1] A. Kim, Data study, 2025. 10.1234/abc\n\n```text\n[2] B. Lee, Data study, 2024. 10.1234/def\n```\n",
        keyword_count: None,
        max_references: 1,
        expected: &["paper/reference-format"],
    },
    ReferenceShapeCase {
        name: "setext-heading",
        references: "References\n----------\n\n[1] A. Kim, Data study, 2025. 10.1234/abc\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "soft-wrap",
        references: "References\n==========\n\n[1] A. Kim, Data\nstudy, 2025. 10.1234/abc\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "hard-break",
        references: "References\n==========\n\n[1] A. Kim, Data\\\nstudy, 2025. 10.1234/abc\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "hyphenated-heading",
        references: "## 2-1 References\n\n[1] A. Kim, Data study, 2025. 10.1234/abc\n",
        keyword_count: None,
        max_references: 2,
        expected: &[],
    },
    ReferenceShapeCase {
        name: "keyword-comma",
        references: "References\n==========\n\n[1] A. Kim, Data study, 2025. 10.1234/abc\n",
        keyword_count: Some(3),
        max_references: 2,
        expected: &[],
    },
];

fn assert_reference_shape_parity(index: usize, run: &str) {
    let shape = &REFERENCE_SHAPE_CASES[index];
    let case = BuiltCase::new(&format!("venue-reference-{}-{run}", shape.name));
    let profile = case.profile("profile.json", |profile| {
        profile["reference_format"]["max_count"] = serde_json::json!(shape.max_references);
        if let Some(count) = shape.keyword_count {
            profile["keyword_count"]["min"] = serde_json::json!(count);
            profile["keyword_count"]["max"] = serde_json::json!(count);
        }
    });
    let prefix = BUILT_MANUSCRIPT
        .split("References\n==========\n")
        .next()
        .unwrap();
    let mut manuscript_text = format!("{prefix}{}", shape.references);
    if shape.keyword_count.is_some() {
        manuscript_text = manuscript_text.replace(
            "keywords: [가상 자료, 반복 관측]",
            "keywords: [\"가상, 자료\", 반복 관측]",
        );
    }
    let manuscript = case.manuscript("paper.md", &manuscript_text);
    let expected = rules(shape.expected);
    let markdown_rules = venue_rules(&manuscript, &profile, None).0;
    assert_eq!(
        markdown_rules, expected,
        "Markdown verdict for {}",
        shape.name
    );
    let built = case.build(&manuscript, &case.map, "review");
    let built_rules = venue_rules(&built, &profile, Some(&case.map)).0;
    assert_eq!(built_rules, expected, "built verdict for {}", shape.name);
}

#[test]
fn venue_reference_shape_matrix_matches_markdown_and_built_paths() {
    for index in 0..REFERENCE_SHAPE_CASES.len() {
        assert_reference_shape_parity(index, "matrix");
    }
}

macro_rules! reference_shape_regression_tests {
    ($($test:ident = $index:literal),+ $(,)?) => {
        $(
            #[test]
            fn $test() {
                assert_reference_shape_parity($index, stringify!($test));
            }
        )+
    };
}

reference_shape_regression_tests! {
    venue_reference_shape_nested_list = 1,
    venue_reference_shape_code_block_only = 2,
    venue_reference_shape_code_block_after_entry = 3,
    venue_reference_shape_hyphenated_heading = 7,
    venue_reference_shape_keyword_with_comma = 8,
}

#[test]
fn venue_built_reference_format_checks_authored_and_generated_lists() {
    let case = BuiltCase::new("venue-built-authored-and-generated-references");
    let profile = case.profile("profile.json", |_| {});
    let manuscript = case.manuscript(
        "paper.md",
        &BUILT_MANUSCRIPT.replace("본문이다.", "본문이다 [@generated]."),
    );
    let bibliography = write_md(
        &case.dir,
        "generated.bib",
        "@article{generated,\n  author = {Lee, Bo},\n  title = {Generated study},\n  journal = {Data Journal},\n  year = {2024}\n}\n",
    );
    let built = case.build_with_bibliography(&manuscript, &case.map, "review", Some(&bibliography));

    assert_eq!(
        venue_rules(&manuscript, &profile, None).0,
        rules(&[]),
        "the authored list passes before generated entries are added"
    );
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&["paper/reference-format"]),
        "the generated Reference-role entry must be checked alongside authored paragraphs"
    );
}

#[test]
fn venue_built_without_bibliography_does_not_count_template_samples() {
    let case = BuiltCase::new("venue-built-no-sample-references");
    let profile = case.profile("profile.json", |_| {});
    let manuscript_text = BUILT_MANUSCRIPT
        .split("References\n==========\n")
        .next()
        .unwrap();
    let manuscript = case.manuscript("paper.md", manuscript_text);
    let built = case.build(&manuscript, &case.map, "review");

    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&["paper/required-block"]),
        "a fresh build without --bib must not satisfy references with template samples"
    );
}

#[test]
fn venue_built_caption_placement_follows_the_map() {
    let case = BuiltCase::new("venue-built-placement");
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let profile = case.profile("profile.json", |_| {});
    assert_eq!(venue_rules(&built, &profile, Some(&case.map)).0, rules(&[]));

    // The map places table captions at the bottom; the profile wants them on top.
    let bottom = case.map_with("bottom.json", |map| {
        map["caption_placement"]["table"] = serde_json::json!("bottom");
    });
    let built = case.build(&manuscript, &bottom, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&bottom)).0,
        rules(&["paper/caption-placement"])
    );
}

#[test]
fn venue_built_caption_language_reads_same_line_english_alone() {
    let case = BuiltCase::new("venue-built-same-line");
    let same_line = case.map_with("same-line.json", |map| {
        map["caption_en_layout"] = serde_json::json!("same_line_brackets");
    });
    let profile = case.profile("profile.json", |_| {});
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &same_line, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&same_line)).0,
        rules(&[])
    );

    let korean = case.manuscript(
        "korean.md",
        &BUILT_MANUSCRIPT.replace("caption_en=\"Observed values\"", "caption_en=\"관측 값\""),
    );
    let built = case.build(&korean, &same_line, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&same_line)).0,
        rules(&["paper/caption-language"])
    );
}

#[test]
fn venue_built_regression_strips_section_caption_labels() {
    let case = BuiltCase::new("venue-built-section-caption-labels");
    let map = case.map_with("section-labels.json", |map| {
        map["caption_label"]["figure"] = serde_json::json!("그림 {section}-{n}");
        map["caption_label"]["table"] = serde_json::json!("표 {section}-{n}");
        map["number_by_section"] = serde_json::json!(false);
    });
    let profile = profile_with_rule(
        &case,
        "caption-language.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let manuscript = case.manuscript(
        "paper.md",
        r#"---
title: Fixture
title_en: Fixture
abstract: 초록
abstract_en: An English abstract.
keywords: [하나, 둘]
keywords_en: [one, two]
---
![Before figure](figure.png){#fig:before}

| A | B |
| --- | --- |
| 1 | 2 |

Table: Before table {#tbl:before}

# Overview

![After figure](figure.png){#fig:after}

| A | B |
| --- | --- |
| 1 | 2 |

Table: After table {#tbl:after}

# References

[1] A. Author, Reference title, 2025. 10.1234/example
"#,
    );
    assert_eq!(venue_rules(&manuscript, &profile, None).0, rules(&[]));
    let built = case.build(&manuscript, &map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&map)).0,
        rules(&[]),
        "figure and table labels must strip with a numeric or empty section"
    );
}

#[test]
fn venue_built_native_caption_numbers_keep_caption_language_parity() {
    let case = BuiltCase::new("venue-built-native-caption-language");
    let typed_map = case.map_with("typed.json", |map| {
        map["native_caption_numbers"] = serde_json::json!(false);
        map["caption_label"]["figure"] = serde_json::json!("그림 {n}");
        map["caption_label"]["table"] = serde_json::json!("표 {n}");
    });
    let native_map = case.map_with("native.json", |map| {
        map["native_caption_numbers"] = serde_json::json!(true);
        map["caption_label"]["figure"] = serde_json::json!("그림 {n}");
        map["caption_label"]["table"] = serde_json::json!("표 {n}");
    });
    let profile = profile_with_rule(
        &case,
        "caption-language.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let manuscript = case.manuscript(
        "native-caption-language.md",
        r#"---
title: Fixture
title_en: Fixture
abstract: 초록
abstract_en: An English abstract.
keywords: [하나, 둘]
keywords_en: [one, two]
---
![English figure caption](figure.png) {#fig:one}

| A | B |
| --- | --- |
| 1 | 2 |
Table: English table caption {#tbl:one}

References
==========

[1] A. Author, Reference title, 2025. 10.1234/example
"#,
    );
    assert_eq!(
        venue_rules(&manuscript, &profile, None).0,
        rules(&[]),
        "the English figure and table captions pass on Markdown"
    );

    let typed_manuscript = case.manuscript(
        "native-caption-language-typed.md",
        &std::fs::read_to_string(&manuscript).unwrap(),
    );
    let typed = case.build(&typed_manuscript, &typed_map, "review");
    assert_eq!(
        venue_rules(&typed, &profile, Some(&typed_map)).0,
        rules(&[]),
        "typed Korean labels are removed before judging English captions"
    );

    let native_manuscript = case.manuscript(
        "native-caption-language-enabled.md",
        &std::fs::read_to_string(&manuscript).unwrap(),
    );
    let native = case.build(&native_manuscript, &native_map, "review");
    assert_eq!(
        venue_rules(&native, &profile, Some(&native_map)).0,
        rules(&[]),
        "native figure and table labels must not become caption-language findings"
    );
}

#[test]
fn venue_built_regression_counts_tabs_in_english_abstract() {
    let case = BuiltCase::new("venue-built-abstract-tabs");
    let profile = profile_with_rule(
        &case,
        "abstract-words.json",
        "abstract_en_words",
        serde_json::json!({"unit": "words", "max": 2}),
    );
    let manuscript_text = BUILT_MANUSCRIPT.replace(
        "abstract_en: We compare three observations in a fictional data set.",
        r#"abstract_en: "one\ttwo\tthree""#,
    );
    let manuscript = case.manuscript("paper.md", &manuscript_text);
    let expected = rules(&["paper/abstract-en-words"]);
    assert_eq!(venue_rules(&manuscript, &profile, None).0, expected);
    let built = case.build(&manuscript, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        expected,
        "tabs separate words in the built abstract, as in Markdown"
    );
}

#[test]
fn venue_abstract_character_count_trims_surrounding_whitespace_on_both_inputs() {
    let case = BuiltCase::new("venue-abstract-trimmed-character-count");
    let profile = profile_with_rule(
        &case,
        "abstract-length.json",
        "abstract_length",
        serde_json::json!({"unit": "characters", "max": 3}),
    );

    let abstracts = [
        ("block-at-limit", "abstract: |\n  abc  \n", &[][..]),
        ("quoted-at-limit", "abstract: \" abc \"\n", &[][..]),
        (
            "block-over-limit",
            "abstract: |\n  abcd  \n",
            &["paper/abstract-length"][..],
        ),
        (
            "quoted-over-limit",
            "abstract: \" abcd \"\n",
            &["paper/abstract-length"][..],
        ),
    ];

    for (name, abstract_field, expected_rules) in abstracts {
        let manuscript_text = BUILT_MANUSCRIPT.replace(
            "abstract: 가상 자료에서 세 번의 관측을 비교한다.\n",
            abstract_field,
        );
        let manuscript = case.manuscript(&format!("{name}.md"), &manuscript_text);
        let expected = rules(expected_rules);
        assert_eq!(
            venue_rules(&manuscript, &profile, None).0,
            expected,
            "Markdown {name}"
        );

        let built = case.build(&manuscript, &case.map, "review");
        assert_eq!(
            venue_rules(&built, &profile, Some(&case.map)).0,
            expected,
            "built {name}"
        );
    }
}

#[test]
fn venue_built_regression_keeps_tab_after_numeric_reference_label() {
    let case = BuiltCase::new("venue-built-reference-tab");
    let profile = profile_with_rule(
        &case,
        "reference-format.json",
        "reference_format",
        serde_json::json!({"style": "numeric", "max_count": 2}),
    );
    let manuscript_text =
        BUILT_MANUSCRIPT.replace("[1] A. Kim, Data study,", "[1]\tA. Kim, Data study,");
    let manuscript = case.manuscript("paper.md", &manuscript_text);
    assert_eq!(venue_rules(&manuscript, &profile, None).0, rules(&[]));
    let built = case.build(&manuscript, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&[]),
        "the tab after a numeric label must remain whitespace in the built reference"
    );
}

#[test]
fn venue_built_regression_parses_nested_same_line_english_caption() {
    let case = BuiltCase::new("venue-built-nested-caption-brackets");
    let same_line = case.map_with("same-line.json", |map| {
        map["caption_en_layout"] = serde_json::json!("same_line_brackets");
    });
    let profile = profile_with_rule(
        &case,
        "caption-language.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let manuscript = case.manuscript(
        "paper.md",
        &BUILT_MANUSCRIPT.replace(
            "caption_en=\"Observation chart\"",
            "caption_en=\"한국어 [English]\"",
        ),
    );
    let expected = rules(&["paper/caption-language"]);
    assert_eq!(venue_rules(&manuscript, &profile, None).0, expected);
    let built = case.build(&manuscript, &same_line, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&same_line)).0,
        expected,
        "nested brackets belong to the full English caption"
    );
}

#[test]
fn venue_built_regression_parses_nested_caption_with_empty_main_text() {
    let case = BuiltCase::new("venue-built-empty-main-nested-caption");
    let same_line = case.map_with("same-line.json", |map| {
        map["caption_en_layout"] = serde_json::json!("same_line_brackets");
    });
    let profile = profile_with_rule(
        &case,
        "caption-language.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let manuscript_text = BUILT_MANUSCRIPT
        .replace("![그림 설명](figure.png)", "![ ](figure.png)")
        .replace(
            "caption_en=\"Observation chart\"",
            "caption_en=\"한국어 [English]\"",
        );
    let manuscript = case.manuscript("paper.md", &manuscript_text);
    let expected = rules(&["paper/caption-language"]);
    assert_eq!(venue_rules(&manuscript, &profile, None).0, expected);
    let built = case.build(&manuscript, &same_line, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&same_line)).0,
        expected,
        "the label-stripped bracket at index zero must be parsed as a whole"
    );
}

#[test]
fn venue_built_blind_review_passes_only_after_anonymize() {
    let case = BuiltCase::new("venue-built-blind");
    let profile = case.profile("profile.json", |profile| {
        profile["blind_review"] = serde_json::json!({"required_on": ["review"]});
    });
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    // A final build carries the author paragraphs and summary author.
    let built = case.build(&manuscript, &case.map, "final");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&["paper/blind-review", NAMES_UNCHECKED])
    );

    let anonymized = case.anonymize(&built);
    assert_eq!(
        venue_rules(&anonymized, &profile, Some(&case.map)),
        (rules(&[NAMES_UNCHECKED]), Some(0))
    );

    // A plain scan of the anonymized copy still reports its stored preview image,
    // which the lint rule deliberately does not treat as an identity finding.
    let scan = hwp()
        .args(["paper", "anonymize", "--json"])
        .arg(&anonymized)
        .arg("--map")
        .arg(&case.map)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&scan.stdout).unwrap();
    let kinds: Vec<_> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["preview_image"], "{report}");
}

#[test]
fn venue_built_page_limit_is_an_estimate_warning() {
    let case = BuiltCase::new("venue-built-pages");
    // 300 one-word paragraphs fill well over one page whatever the glyph metrics:
    // each paragraph takes at least one line.
    let long = format!("{BUILT_MANUSCRIPT}\n# 부록\n\n{}", "줄\n\n".repeat(300));
    let manuscript = case.manuscript("long.md", &long);
    let built = case.build(&manuscript, &case.map, "review");
    let generous = case.profile("generous.json", |_| {});
    assert_eq!(
        venue_rules(&built, &generous, Some(&case.map)).0,
        rules(&[])
    );

    let tight = case.profile("tight.json", |profile| {
        profile["page_limit"] = serde_json::json!(1);
    });
    let (found, code) = venue_rules(&built, &tight, Some(&case.map));
    assert_eq!(found, rules(&["paper/page-limit"]));
    // The page count is a layout estimate, so it warns and never fails --strict.
    assert_eq!(code, Some(0));
}

#[test]
fn venue_built_document_requires_the_paper_map() {
    let case = BuiltCase::new("venue-built-map");
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let profile = case.profile("profile.json", |_| {});

    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .arg(&built)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--map"));

    let out = hwp()
        .args(["lint", "--venue"])
        .arg(&profile)
        .arg("--map")
        .arg(&case.map)
        .arg(&manuscript)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--map"));
}

#[test]
fn venue_built_stale_map_roles_are_rejected() {
    let case = BuiltCase::new("venue-built-stale-map-roles");
    let profile = case.profile("profile.json", |profile| {
        profile["required_blocks"]["all"] = serde_json::json!(["title"]);
    });
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let missing_id = case.map_with("missing-id.json", |map| {
        map["roles"]["title"]["style"]["id"] = serde_json::json!(99999);
    });
    let missing_name = case.map_with("missing-name.json", |map| {
        map["roles"]["title"]["style"]["name"] = serde_json::json!("Stale title style");
    });

    for map in [&missing_id, &missing_name] {
        let out = hwp()
            .args(["lint", "--strict", "--json", "--venue"])
            .arg(&profile)
            .arg("--map")
            .arg(map)
            .arg(&built)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("title") && stderr.contains("paper inspect"),
            "a stale mapped style must be a map/document error with a recovery step: stdout={} stderr={stderr}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}

/// AC3: a map whose `reference` role reuses the `body` style must still get
/// its reference entries checked on a built document. The manuscript is built
/// with the distinct-style map, then linted with the shared map; the two
/// References entries exceed the profile's `max_count` of 1, so the report
/// must carry `paper/reference-format` instead of passing clean on a
/// dropped role. Building with the shared map and linting that output with
/// the same map must judge the same entries.
#[test]
fn venue_built_shared_reference_style_still_checks_reference_format() {
    let case = BuiltCase::new("venue-built-shared-reference-style");
    let profile = case.profile("profile.json", |profile| {
        profile["reference_format"] = serde_json::json!({"max_count": 1});
    });
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let shared_map = case.map_with("shared-reference.json", |map| {
        map["roles"]["reference"]["style"]["id"] =
            serde_json::json!(map["roles"]["body"]["style"]["id"].clone());
        map["roles"]["reference"]["style"]["name"] =
            serde_json::json!(map["roles"]["body"]["style"]["name"].clone());
    });
    let (found, code) = venue_rules(&built, &profile, Some(&shared_map));
    assert_eq!(
        found,
        rules(&["paper/reference-format"]),
        "a reference role sharing the body style must still be checked"
    );
    assert_eq!(code, Some(1), "strict status for the over-limit list");

    // Build with the shared map itself and lint that output with the same
    // map: the reference entries are written under the shared style, so the
    // same over-limit list must be judged.
    let shared_built = case.build(&manuscript, &shared_map, "review");
    let (found, code) = venue_rules(&shared_built, &profile, Some(&shared_map));
    assert_eq!(
        found,
        rules(&["paper/reference-format"]),
        "a build made with the shared map must still be checked"
    );
    assert_eq!(code, Some(1), "strict status for the over-limit list");
}

/// A lint map where a distinguishing role (front matter or heading) shares a
/// style with another role must be refused with a usage error, not checked
/// clean on the dropped role. The built document itself is valid; only the
/// lint map is edited.
#[test]
fn venue_built_lint_map_refuses_shared_distinguishing_role_styles() {
    let case = BuiltCase::new("venue-built-refused-shared-styles");
    let profile = case.profile("profile.json", |_| {});
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");

    for (name, role, other) in [
        ("front-matter", "abstract", "body"),
        ("heading", "heading1", "body"),
        ("reference-heading", "reference_heading", "body"),
    ] {
        let shared = case.map_with(&format!("shared-{name}.json"), |map| {
            map["roles"][role]["style"]["id"] =
                serde_json::json!(map["roles"][other]["style"]["id"].clone());
            map["roles"][role]["style"]["name"] =
                serde_json::json!(map["roles"][other]["style"]["name"].clone());
        });
        let out = hwp()
            .args(["lint", "--strict", "--json", "--venue"])
            .arg(&profile)
            .arg("--map")
            .arg(&shared)
            .arg(&built)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "{name}: shared style must be refused"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(role) && stderr.contains(other),
            "{name}: refusal must name both roles: {stderr}"
        );
        assert!(
            stderr.contains(&shared.display().to_string()),
            "{name}: refusal must name the map path: {stderr}"
        );
        assert!(
            stderr.contains("`paper build`로 다시 빌드하고"),
            "{name}: refusal must say to rebuild with `paper build`: {stderr}"
        );
        assert!(
            out.stdout.is_empty(),
            "{name}: refusal must not print a lint report"
        );
    }
}

/// AC1: under the blind-review rule, an identifying role sharing its style
/// with a non-identifying role (affiliation with body) is refused. The same
/// map is accepted without the rule, and affiliation sharing with
/// affiliation_en stays accepted under the rule.
#[test]
fn venue_built_blind_review_refuses_identifying_role_sharing_with_body() {
    let case = BuiltCase::new("venue-built-blind-shared-identifying");
    let blind_profile = case.profile("blind.json", |profile| {
        profile["blind_review"] = serde_json::json!({"required_on": ["review"]});
    });
    let plain_profile = case.profile("plain.json", |_| {});
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let shared = case.map_with("shared-affiliation.json", |map| {
        map["roles"]["affiliation"]["style"]["id"] =
            serde_json::json!(map["roles"]["body"]["style"]["id"].clone());
        map["roles"]["affiliation"]["style"]["name"] =
            serde_json::json!(map["roles"]["body"]["style"]["name"].clone());
    });

    let out = hwp()
        .args(["lint", "--strict", "--json", "--venue"])
        .arg(&blind_profile)
        .arg("--map")
        .arg(&shared)
        .arg(&built)
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "affiliation sharing the body style must be refused under the blind-review rule"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("affiliation") && stderr.contains("body"),
        "refusal must name both roles: {stderr}"
    );
    assert!(
        stderr.contains(&shared.display().to_string()),
        "refusal must name the map path: {stderr}"
    );
    assert!(
        out.stdout.is_empty(),
        "refusal must not print a lint report"
    );

    // Without the blind-review rule the same map is accepted.
    let (found, code) = venue_rules(&built, &plain_profile, Some(&shared));
    assert_eq!(found, rules(&[]), "no blind-review rule: no refusal");
    assert_eq!(code, Some(0));

    // Affiliation sharing with affiliation_en stays accepted under the rule.
    let identifying_shared = case.map_with("shared-affiliations.json", |map| {
        map["roles"]["affiliation"]["style"]["id"] =
            serde_json::json!(map["roles"]["affiliation_en"]["style"]["id"].clone());
        map["roles"]["affiliation"]["style"]["name"] =
            serde_json::json!(map["roles"]["affiliation_en"]["style"]["name"].clone());
    });
    let (found, code) = venue_rules(&built, &blind_profile, Some(&identifying_shared));
    assert_eq!(found, rules(&["paper/blind-review", NAMES_UNCHECKED]));
    assert_eq!(code, Some(1));
}

#[test]
fn venue_built_stale_map_roles_do_not_become_blind_review_findings() {
    let case = BuiltCase::new("venue-built-stale-map-blind-review");
    let profile = case.profile("profile.json", |profile| {
        profile["blind_review"] = serde_json::json!({"required_on": ["review"]});
    });
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let anonymized = case.anonymize(&built);
    assert_eq!(
        venue_rules(&anonymized, &profile, Some(&case.map)).0,
        rules(&[NAMES_UNCHECKED]),
        "the valid map has no blind-review identity finding"
    );
    let stale_map = case.map_with("stale-author-map.json", |map| {
        map["roles"]["author"]["style"]["id"] = serde_json::json!(99999);
    });
    let out = hwp()
        .args(["lint", "--strict", "--json", "--venue"])
        .arg(&profile)
        .arg("--map")
        .arg(stale_map)
        .arg(&anonymized)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let identity_finding = report["findings"].as_array().is_some_and(|findings| {
        findings
            .iter()
            .any(|finding| finding["rule_id"] == "paper/blind-review")
    });
    assert!(
        !identity_finding,
        "an unresolved author role is a map/document error, not an identity finding: {report}"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("author") && stderr.contains("paper inspect"),
        "the unresolved role must be named with its recovery step: {stderr}"
    );
}

#[test]
fn venue_built_required_block_fails_when_the_role_is_absent() {
    let case = BuiltCase::new("venue-built-required");
    // A map without the English-abstract role writes no such paragraph, and a
    // manuscript without `abstract_en` has none in Markdown either.
    let map = case.map_with("no-abstract-en.json", |map| {
        map["roles"].as_object_mut().unwrap().remove("abstract_en");
    });
    let profile = case.profile("profile.json", |profile| {
        profile["required_blocks"]["all"] = serde_json::json!(["title", "abstract_en"]);
        profile.as_object_mut().unwrap().remove("abstract_en_words");
    });
    let manuscript = case.manuscript(
        "paper.md",
        &BUILT_MANUSCRIPT.replace(
            "abstract_en: We compare three observations in a fictional data set.\n",
            "",
        ),
    );
    let built = case.build(&manuscript, &map, "review");
    let expected = rules(&["paper/required-block"]);
    assert_eq!(
        venue_rules(&built, &profile, Some(&map)),
        (expected.clone(), Some(1))
    );
    assert_eq!(venue_rules(&manuscript, &profile, None).0, expected);

    // The same manuscript built with the full map carries the block and passes.
    let full = case.manuscript("full.md", BUILT_MANUSCRIPT);
    let built = case.build(&full, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)),
        (rules(&[]), Some(0))
    );
}

#[test]
fn venue_built_author_year_references_pass_and_fail_in_step_with_markdown() {
    let case = BuiltCase::new("venue-built-author-year");
    let profile = case.profile("profile.json", |profile| {
        profile["reference_format"]["style"] = serde_json::json!("author_year");
    });
    let author_year = BUILT_MANUSCRIPT
        .replace("[1] A. Kim, Data study,", "Kim, A. (2025). Data study,")
        .replace(
            "[2] 김가상, 자료 연구 (Kim, Data research), 2024. 10.5555/xyz",
            "김가상 (2024년). 자료 연구 (Kim, Data research). 식별자10.5555/xyz",
        );
    let numbered = author_year.replace("Kim, A. (2025).", "[1] Kim, A. (2025).");
    for (name, markdown, expected) in [
        ("author-year", author_year.as_str(), rules(&[])),
        (
            "numbered",
            numbered.as_str(),
            rules(&["paper/reference-format"]),
        ),
    ] {
        let manuscript = case.manuscript(&format!("{name}.md"), markdown);
        let built = case.build(&manuscript, &case.map, "review");
        assert_eq!(
            venue_rules(&built, &profile, Some(&case.map)).0,
            expected,
            "built verdict for {name}"
        );
        assert_eq!(
            venue_rules(&manuscript, &profile, None).0,
            expected,
            "Markdown verdict for {name}"
        );
    }
}

#[test]
fn venue_built_hwpx_document_is_read_like_hwp() {
    let case = BuiltCase::new("venue-built-hwpx");
    let profile = case.profile("profile.json", |_| {});
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    let built = case.build(&manuscript, &case.map, "review");
    let hwpx = built.with_extension("hwpx");
    let out = hwp()
        .arg("convert")
        .arg(&built)
        .arg("-o")
        .arg(&hwpx)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        venue_rules(&hwpx, &profile, Some(&case.map)),
        (rules(&[]), Some(0))
    );

    let bad = case.manuscript(
        "bad.md",
        &BUILT_MANUSCRIPT.replace("doi:10.1234/abc", "DOI: unavailable"),
    );
    let built = case.build(&bad, &case.map, "review");
    let hwpx = built.with_extension("hwpx");
    let out = hwp()
        .arg("convert")
        .arg(&built)
        .arg("-o")
        .arg(&hwpx)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        venue_rules(&hwpx, &profile, Some(&case.map)).0,
        rules(&["paper/reference-format"])
    );
}

#[test]
fn venue_built_review_copy_fails_blind_review_on_inherited_metadata() {
    // A review build drops the identity paragraphs, so its Markdown passes, but it
    // keeps the template's summary "last saved by" name. The built verdict reads
    // the file, so it fails until `paper anonymize -o` scrubs it.
    let case = BuiltCase::new("venue-built-review-metadata");
    let profile = case.profile("profile.json", |profile| {
        profile["blind_review"] = serde_json::json!({"required_on": ["review"]});
    });
    let manuscript = case.manuscript("paper.md", BUILT_MANUSCRIPT);
    assert_eq!(venue_rules(&manuscript, &profile, None).0, rules(&[]));
    let built = case.build(&manuscript, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&["paper/blind-review", NAMES_UNCHECKED])
    );
    let anonymized = case.anonymize(&built);
    assert_eq!(
        venue_rules(&anonymized, &profile, Some(&case.map)),
        (rules(&[NAMES_UNCHECKED]), Some(0))
    );
}

/// Built-document blind review cannot see author names typed into the body.
const NAMES_UNCHECKED: &str = "paper/blind-review-names-unchecked";

#[test]
fn venue_built_blind_review_warns_that_body_author_names_are_unchecked() {
    let case = BuiltCase::new("venue-built-names");
    let profile = case.profile("profile.json", |profile| {
        profile["blind_review"] = serde_json::json!({"required_on": ["review"]});
    });
    let manuscript = case.manuscript(
        "paper.md",
        &BUILT_MANUSCRIPT.replace("본문이다.", "가상저자 윤새벽이 쓴 본문이다."),
    );
    // Markdown knows the author names and finds the one in the body.
    assert_eq!(
        venue_rules(&manuscript, &profile, None).0,
        rules(&["paper/blind-review"])
    );
    // `paper anonymize -o` without names leaves it; the built lint cannot see it
    // and says so with a warning instead of a clean verdict.
    let built = case.build(&manuscript, &case.map, "review");
    let anonymized = case.anonymize(&built);
    assert_eq!(
        venue_rules(&anonymized, &profile, Some(&case.map)),
        (rules(&[NAMES_UNCHECKED]), Some(0))
    );
}

#[test]
fn venue_list_item_paragraphs_are_separate_reference_entries() {
    let case = BuiltCase::new("venue-built-list-entries");
    let profile = case.profile("profile.json", |profile| {
        profile["reference_format"] = serde_json::json!({"max_count": 1});
    });
    let references = "References\n==========\n\n1. Kim, A. Data study, 2025. 10.1234/abc\n\n   Second paragraph of the item. 10.1234/def\n";
    let manuscript = case.manuscript(
        "paper.md",
        &format!(
            "{}{references}",
            BUILT_MANUSCRIPT.split("References\n").next().unwrap()
        ),
    );
    let expected = rules(&["paper/reference-format"]);
    assert_eq!(
        venue_rules(&manuscript, &profile, None).0,
        expected,
        "Markdown"
    );
    let built = case.build(&manuscript, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        expected,
        "built"
    );
}

#[test]
fn venue_reference_style_is_unchecked_when_the_profile_omits_it() {
    let case = BuiltCase::new("venue-built-unset-style");
    let profile = case.profile("profile.json", |profile| {
        profile["reference_format"] = serde_json::json!({"max_count": 5});
    });
    let mixed = BUILT_MANUSCRIPT.replace("[1] A. Kim, Data study,", "Kim, A. (2025). Data study,");
    let manuscript = case.manuscript("paper.md", &mixed);
    assert_eq!(
        venue_rules(&manuscript, &profile, None).0,
        rules(&[]),
        "Markdown"
    );
    let built = case.build(&manuscript, &case.map, "review");
    assert_eq!(
        venue_rules(&built, &profile, Some(&case.map)).0,
        rules(&[]),
        "built"
    );

    let any = case.profile("any.json", |profile| {
        profile["reference_format"] = serde_json::json!({"style": "any"});
    });
    let expected = rules(&["paper/reference-format"]);
    assert_eq!(
        venue_rules(&manuscript, &any, None).0,
        expected,
        "Markdown any"
    );
    assert_eq!(
        venue_rules(&built, &any, Some(&case.map)).0,
        expected,
        "built any"
    );
}

fn caption_build(map: &Path, source: &Path, out: &Path) -> std::process::Output {
    hwp()
        .args(["paper", "build", "--template"])
        .arg(repo("fixtures/samples/journal-template.hwp"))
        .arg("--map")
        .arg(map)
        .arg("--from")
        .arg(source)
        .args(["--variant", "review", "--report", "-o"])
        .arg(out)
        .output()
        .unwrap()
}

#[test]
fn caption_record_preserves_authored_brackets() {
    let case = BuiltCase::new("authored-brackets");
    let map = case.map_with("same.json", |m| {
        m["caption_en_layout"] = serde_json::json!("same_line_brackets")
    });
    let profile = profile_with_rule(
        &case,
        "profile.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let mut failed = Vec::new();
    for (kind, old, new) in [
        (
            "figure",
            r#"![그림 설명](figure.png){#fig:one caption_en="Observation chart"}"#,
            "![그림 설명 [Data]](figure.png){#fig:one}",
        ),
        (
            "table",
            r#"Table: 관측 값 {#tbl:one caption_en="Observed values"}"#,
            "Table: 관측 값 [Data] {#tbl:one}",
        ),
    ] {
        let source = case.manuscript("paper.md", &BUILT_MANUSCRIPT.replace(old, new));
        let expected = venue_rules(&source, &profile, None).0;
        assert_eq!(expected, rules(&["paper/caption-language"]));
        for ext in ["hwp", "hwpx"] {
            let built = case.dir.join(format!("{kind}.{ext}"));
            let out = caption_build(&map, &source, &built);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            use sha2::{Digest, Sha256};
            eprintln!(
                "{kind}.{ext} {:02x?}",
                Sha256::digest(std::fs::read(&built).unwrap())
            );
            if venue_rules(&built, &profile, Some(&map)).0 != expected {
                failed.push(format!("{kind}.{ext}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "authored brackets treated as English in {failed:?}"
    );
}

fn lint_record(file: &Path, profile: &Path, map: &Path, record: Option<&Path>) -> Output {
    let mut cmd = hwp();
    cmd.args(["lint", "--strict", "--json", "--venue"])
        .arg(profile)
        .arg("--map")
        .arg(map);
    if let Some(path) = record {
        cmd.arg("--captions").arg(path);
    }
    cmd.arg(file).output().unwrap()
}

#[test]
fn caption_record_matches_printed_numbers_and_the_anonymized_copy() {
    let case = BuiltCase::new("record-native");
    let map = case.map_with("same.json", |m| {
        m["caption_en_layout"] = serde_json::json!("same_line_brackets");
        m["native_caption_numbers"] = serde_json::json!(true);
        m["caption_label"]["figure"] = serde_json::json!("그림 {n}");
        m["caption_label"]["table"] = serde_json::json!("표 {n}");
    });
    let source = case.manuscript(
        "paper.md",
        &BUILT_MANUSCRIPT
            .replace("그림 설명]", "그림 설명 [자료]]")
            .replace("Observation chart", "  Observation [data] chart  ")
            .replace("Table: 관측 값 {", "Table: 관측 값 [Data] {")
            .replace("Observed values", "  "),
    );
    let profile = profile_with_rule(
        &case,
        "en.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let schema: serde_json::Value = serde_json::from_str(include_str!(
        "../../../schemas/paper-captions-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let expected = venue_rules(&source, &profile, None);
    for ext in ["hwp", "hwpx"] {
        let built = case.dir.join(format!("paper.{ext}"));
        let record = case.dir.join(format!("paper.{ext}.captions.json"));
        let out = caption_build(&map, &source, &built);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
        assert!(validator.is_valid(&json), "{json}");
        let doc = if ext == "hwp" {
            hwp5::read_document(&built).unwrap().document
        } else {
            hwpx::read_document(&built).unwrap().document
        };
        let printed: Vec<_> = doc
            .sections
            .iter()
            .flat_map(|s| &s.paragraphs)
            .flat_map(|p| &p.controls)
            .filter_map(|control| match control {
                hwp_model::Control::Table(t) => t.caption.as_ref(),
                hwp_model::Control::Picture(p) => p.caption.as_ref(),
                _ => None,
            })
            .map(|c| hwp_convert::from_markdown::caption_paragraph_text(&c.paragraphs[0]))
            .collect();
        let entries = json["captions"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            let text = entry["text"].as_str().unwrap();
            assert!(
                printed.iter().any(|line| line == text),
                "{text:?} vs {printed:?}"
            );
            if entry["kind"] == "figure" {
                assert!(text.contains("그림 1") && text.contains("[자료]"), "{text}");
                assert_eq!(entry["caption_en"], "Observation [data] chart");
            } else {
                assert!(text.contains("표 1"), "{text}");
                assert!(entry["caption_en"].is_null());
            }
        }
        assert_eq!(venue_rules(&built, &profile, Some(&map)), expected);
        if ext == "hwp" {
            let copy = case.anonymize(&built);
            let inferred = lint_record(&copy, &profile, &map, None);
            assert!(String::from_utf8_lossy(&inferred.stderr).contains("for 2 caption"));
            assert!(!String::from_utf8_lossy(&inferred.stdout).contains("paper/caption-language"));
            let out = lint_record(&copy, &profile, &map, Some(&record));
            assert_eq!(
                out.status.code(),
                expected.1,
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(String::from_utf8_lossy(&out.stdout).contains("paper/caption-language"));
            assert!(!String::from_utf8_lossy(&out.stderr).contains("Inferred"));
        }
    }
}

#[test]
fn caption_record_fallback_is_counted_once_and_explicit_errors_are_actionable() {
    let case = BuiltCase::new("record-inference");
    let map = case.map_with("same.json", |m| {
        m["caption_en_layout"] = serde_json::json!("same_line_brackets")
    });
    let source = case.manuscript("doc.md", BUILT_MANUSCRIPT);
    let profile = profile_with_rule(
        &case,
        "en.json",
        "caption_language",
        serde_json::json!("english"),
    );
    let built = case.build(&source, &map, "review");
    let path = case.dir.join("doc.review.hwp.captions.json");
    let matched = lint_record(&built, &profile, &map, None);
    assert!(
        matched.status.success(),
        "{}",
        String::from_utf8_lossy(&matched.stderr)
    );
    assert!(!String::from_utf8_lossy(&matched.stderr).contains("Inferred"));
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut conflict = record["captions"][0].clone();
    conflict["caption_en"] = serde_json::Value::Null;
    record["captions"].as_array_mut().unwrap().push(conflict);
    std::fs::write(&path, record.to_string()).unwrap();
    let out = lint_record(&built, &profile, &map, None);
    assert!(String::from_utf8_lossy(&out.stderr).contains("for 1 caption"));
    assert_eq!(out.stdout, matched.stdout);
    for (input, m) in [(&source, &map), (&built, &case.map)] {
        let bad = lint_record(input, &profile, m, Some(&path));
        assert!(
            !bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("--captions")
        );
    }
    record["captions"][0]
        .as_object_mut()
        .unwrap()
        .remove("caption_en");
    std::fs::write(&path, record.to_string()).unwrap();
    for absent in [false, true] {
        if absent {
            std::fs::remove_file(&path).unwrap();
        }
        let bad = lint_record(&built, &profile, &map, Some(&path));
        assert!(
            !bad.status.success()
                && String::from_utf8_lossy(&bad.stderr).contains("paper-captions-v1")
        );
        let inferred = lint_record(&built, &profile, &map, None);
        let warning = String::from_utf8_lossy(&inferred.stderr);
        assert_eq!(warning.matches("Inferred").count(), 1, "{warning}");
        assert!(
            warning.contains("for 2 caption") && warning.contains("doc.review.hwp.captions.json")
        );
        assert_eq!(inferred.status.code(), matched.status.code());
        assert_eq!(inferred.stdout, matched.stdout);
    }
    let no_rule = case.profile("other.json", |p| {
        p.as_object_mut().unwrap().remove("caption_language");
    });
    assert!(
        !String::from_utf8_lossy(&lint_record(&built, &no_rule, &map, None).stderr)
            .contains("Inferred")
    );
}

#[test]
fn caption_record_preserves_unrelated_destinations_and_inputs() {
    let case = BuiltCase::new("record-publish");
    let map = case.map_with("same.json", |m| {
        m["caption_en_layout"] = serde_json::json!("same_line_brackets")
    });
    let source = case.manuscript("doc.md", BUILT_MANUSCRIPT);
    let built = case.build(&source, &case.map, "review");
    let path = case.dir.join("doc.review.hwp.captions.json");
    assert!(!path.exists());
    std::fs::write(&built, b"original").unwrap();
    std::fs::write(&path, b"unrelated").unwrap();
    let fails = caption_build(&map, &source, &built);
    assert!(!fails.status.success());
    let error = String::from_utf8_lossy(&fails.stderr);
    assert!(
        error.contains("doc.review.hwp.captions.json") && error.contains("paper-captions-v1"),
        "{error}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"unrelated");
    std::fs::copy(&map, &path).unwrap();
    let alias = caption_build(&path, &source, &built);
    assert!(!alias.status.success());
    assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&map).unwrap());
    assert_eq!(std::fs::read(&built).unwrap(), b"original");
    std::fs::remove_file(&path).unwrap();
    case.build(&source, &map, "review");
    let old = std::fs::read(&built).unwrap();
    let old_record = std::fs::read(&path).unwrap();
    let invalid = case.manuscript("bad.md", "---\n");
    assert!(!caption_build(&map, &invalid, &built).status.success());
    assert_eq!(std::fs::read(&built).unwrap(), old);
    assert_eq!(std::fs::read(&path).unwrap(), old_record);
    let empty = case.manuscript("empty.md", BUILT_MANUSCRIPT.split("![").next().unwrap());
    let out = caption_build(&map, &empty, &built);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(record["captions"], serde_json::json!([]));
}
