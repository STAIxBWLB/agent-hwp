//! Integration checks for the shared CLI output contract.

use std::process::{Command, Output};

use unicode_width::UnicodeWidthStr as _;

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.envs([("LANG", "en_US.UTF-8"), ("COLUMNS", "80")]);
    for key in [
        "NO_COLOR",
        "FORCE_COLOR",
        "CLICOLOR_FORCE",
        "CLICOLOR",
        "TERM",
        "LC_ALL",
        "LC_CTYPE",
        "LC_MESSAGES",
        "HWP_LANG",
    ] {
        command.env_remove(key);
    }
    command
}

fn stdout(output: Output) -> String {
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn info_report_and_json_follow_color_precedence() {
    let dir = std::env::temp_dir().join(format!("ahwp-cli-output-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let call = || {
        let mut cmd = command();
        cmd.current_dir(&dir);
        cmd
    };
    let title = "긴 제목".repeat(30);
    let created = call()
        .args(["new", "-o", "report.hwp", "--set-meta"])
        .arg(format!("title={title}"))
        .output()
        .unwrap();
    assert!(created.status.success(), "{:?}", created.stderr);

    let plain = stdout(
        call()
            .args(["info", "report.hwp", "--color=never"])
            .output()
            .unwrap(),
    );
    assert!(plain.starts_with("Document information\nFile:"));
    assert!(plain.contains("HWP 5.0 (binary)"));
    assert!(plain.lines().all(|line| line.width() <= 80));
    assert!(
        plain
            .lines()
            .any(|line| line.starts_with("Title:") && line.ends_with("..."))
    );
    let ascii = stdout(
        call()
            .env("LANG", "C")
            .args(["info", "report.hwp"])
            .output()
            .unwrap(),
    );
    assert!(ascii.lines().any(|line| line.starts_with("> Streams (")));

    let colored = call()
        .args(["info", "report.hwp", "--color=always"])
        .output()
        .unwrap();
    let colored = stdout(colored);
    let esc = char::from(27);
    assert!(colored.starts_with(&format!(
        "{esc}[1m{esc}[34mDocument information{esc}[0m\n{esc}[34mFile:{esc}[0m"
    )));
    let korean = stdout(
        call()
            .args(["--lang", "ko", "info", "report.hwp"])
            .output()
            .unwrap(),
    );
    assert!(korean.starts_with("문서 정보\n파일:"), "{korean}");
    assert!(korean.contains("HWP 5.0 (바이너리)"), "{korean}");

    assert_eq!(anstream::adapter::strip_str(&colored).to_string(), plain);

    let auto = |no_color: &str| {
        stdout(
            call()
                .env("FORCE_COLOR", "1")
                .env("NO_COLOR", no_color)
                .args(["info", "report.hwp"])
                .output()
                .unwrap(),
        )
    };
    assert_eq!(auto("1"), plain);
    assert!(auto("").contains(char::from(27)));
    let machine = |color: &str| {
        stdout(
            call()
                .env("FORCE_COLOR", "1")
                .args(["info", "report.hwp", "--json", color])
                .output()
                .unwrap(),
        )
    };
    let json = machine("--color=always");
    assert!(!json.contains(char::from(27)));
    assert_eq!(json, machine("--color=never"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["format"],
        "hwp5"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["metadata"]["title"],
        title
    );
    for (verb, files) in [
        ("cat", &["report.hwp"][..]),
        ("styles", &["report.hwp"][..]),
        ("compare", &["report.hwp", "report.hwp"][..]),
    ] {
        let json_alias = stdout(call().arg(verb).args(files).arg("--json").output().unwrap());
        let format_alias = stdout(
            call()
                .arg(verb)
                .args(files)
                .args(["--format", "json"])
                .output()
                .unwrap(),
        );
        assert_eq!(json_alias, format_alias, "{verb}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn usage_and_execution_errors_use_different_exit_codes() {
    let failure = command()
        .env("LANG", "C")
        .args(["info", "does-not-exist.hwp", "--color=never"])
        .output()
        .unwrap();
    assert_eq!(failure.status.code(), Some(1));
    assert!(failure.stdout.is_empty());
    let text = String::from_utf8(failure.stderr).unwrap();
    assert!(
        text.starts_with("ahwp: could not read does-not-exist.hwp: File or directory not found")
    );
    let korean = command()
        .args([
            "--lang",
            "ko",
            "info",
            "does-not-exist.hwp",
            "--color=never",
        ])
        .output()
        .unwrap();
    assert_eq!(korean.status.code(), Some(1));
    let korean = String::from_utf8(korean.stderr).unwrap();
    assert!(
        korean
            .starts_with("ahwp: 파일 읽기 실패 (does-not-exist.hwp): 파일이나 디렉터리가 없습니다")
    );
    assert!(korean.contains("\n  → 파일 경로를 확인한 뒤 다시 실행하세요."));
    assert!(text.contains("\n  -> Check the file path"));
    assert!(!text.contains('→'));

    let usage = command()
        .args(["--color=rainbow", "info"])
        .output()
        .unwrap();
    assert_eq!(usage.status.code(), Some(2));
    assert!(usage.stdout.is_empty());
    assert!(String::from_utf8(usage.stderr).unwrap().contains("Usage:"));
}

#[test]
fn info_piped_without_columns_keeps_the_full_entry_name() {
    use std::io::Write as _;

    let path = std::env::temp_dir().join(format!("ahwp-long-entry-{}.hwpx", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let created = command().args(["new", "-o"]).arg(&path).output().unwrap();
    assert!(created.status.success(), "{:?}", created.stderr);

    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    let name = "BinData/entry-with-a-name-longer-than-the-table-width-cap.bin";
    zip.start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"fixture").unwrap();
    zip.finish().unwrap();

    let info = stdout(
        command()
            .env_remove("COLUMNS")
            .arg("info")
            .arg(&path)
            .output()
            .unwrap(),
    );
    assert!(info.contains(name), "{info}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn usage_fallback_names_the_nested_command() {
    let output = command()
        .args([
            "--lang",
            "en",
            "paper",
            "inspect",
            "journal.hwp",
            "--color=rainbow",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("Usage: ahwp paper inspect"), "{stderr}");
    assert!(stderr.ends_with("Run 'ahwp help paper inspect' for details.\n"));
    assert!(!stderr.contains("For more information"));
}

#[test]
fn korean_help_translates_builtin_sections_and_labels() {
    let root = stdout(command().args(["--lang", "ko", "--help"]).output().unwrap());
    assert!(root.lines().any(|line| line == "명령:"));
    let help = stdout(
        command()
            .args(["--lang", "ko", "cat", "--help"])
            .output()
            .unwrap(),
    );
    for label in [
        "사용법:",
        "인자:",
        "옵션:",
        "가능한 값:",
        "기본값:",
        "예시:",
    ] {
        assert!(help.contains(label), "missing {label}: {help}");
    }
    for label in [
        "Usage:",
        "Arguments:",
        "Options:",
        "[possible values:",
        "[default:",
        "Print help",
    ] {
        assert!(!help.contains(label), "unexpected {label}: {help}");
    }
}

#[test]
fn merge_usage_names_each_repeated_input() {
    let help = stdout(command().args(["merge", "--help"]).output().unwrap());
    assert!(help.contains("<input> <input>..."), "{help}");
}

fn described_values(lang: &str, path: &[&str], names: &[&str]) -> usize {
    let help = stdout(
        command()
            .args(["--lang", lang])
            .args(path)
            .arg("--help")
            .output()
            .unwrap(),
    );
    help.lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .filter_map(|line| line.split_once(':'))
        .filter(|(value, description)| names.contains(value) && !description.trim().is_empty())
        .count()
}

#[test]
fn korean_cat_help_keeps_both_envelope_descriptions() {
    let names = ["v1", "v2"];
    assert_eq!(described_values("en", &["cat"], &names), names.len());
    assert_eq!(described_values("ko", &["cat"], &names), names.len());
}

#[test]
fn korean_skill_export_help_keeps_all_install_destinations() {
    let names = ["claude-code", "codex", "amazon-quick"];
    assert_eq!(
        described_values("en", &["skill", "export"], &names),
        names.len()
    );
    assert_eq!(
        described_values("ko", &["skill", "export"], &names),
        names.len()
    );
}

#[test]
fn generated_help_command_has_localized_usage_and_a_lowercase_placeholder() {
    let help = stdout(
        command()
            .args(["--lang", "ko", "help", "help"])
            .output()
            .unwrap(),
    );
    assert!(help.contains("사용법:"), "{help}");
    assert!(!help.contains("Usage:"), "{help}");
    assert!(help.contains("[command]"), "{help}");
    assert!(!help.contains("COMMAND"), "{help}");
    assert!(help.lines().all(|line| line.width() <= 80), "{help}");
}

#[test]
fn empty_listings_have_one_localized_stdout_form() {
    let path =
        std::env::temp_dir().join(format!("ahwp-empty-listings-{}.hwpx", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let created = command().args(["new", "-o"]).arg(&path).output().unwrap();
    assert!(created.status.success(), "{:?}", created.stderr);
    for (verb, en, ko) in [
        ("fields", "Fields", "필드"),
        ("bookmarks", "Bookmarks", "책갈피"),
        ("slots", "Placeholders", "자리표시자"),
    ] {
        for (lang, title, detail) in [("en", en, "No results"), ("ko", ko, "결과 없음")] {
            let out = command()
                .args(["--lang", lang, "--color=never", verb])
                .arg(&path)
                .output()
                .unwrap();
            assert!(out.stderr.is_empty(), "{:?}", out.stderr);
            assert_eq!(stdout(out), format!("{title}\n  -  {detail}\n"));
        }
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn validate_reports_a_localized_status_and_summary() {
    let input = std::env::temp_dir().join(format!(
        "ahwp-validation-report-{}.hwpx",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&input);
    let created = command().args(["new", "-o"]).arg(&input).output().unwrap();
    assert!(created.status.success(), "{:?}", created.stderr);
    for (lang, heading, summary) in [
        ("en", "Document validation", "Summary: 0 errors, 0 warnings"),
        ("ko", "문서 검증", "요약: 오류 0건, 경고 0건"),
    ] {
        let report = stdout(
            command()
                .args(["--lang", lang, "validate"])
                .arg(&input)
                .output()
                .unwrap(),
        );
        assert!(report.starts_with(heading), "{report}");
        assert_eq!(report.lines().last(), Some(summary));
        assert!(report.lines().all(|line| line.width() <= 80));
    }
    std::fs::remove_file(input).unwrap();
}

#[test]
fn paper_inspect_lists_roles_and_confidence_in_both_languages() {
    let input = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/journal-template.hwp");
    for (lang, title, heading, confidence, summary) in [
        (
            "en",
            "Paper style map",
            "CONFIDENCE",
            "High",
            "Missing roles: 0",
        ),
        ("ko", "논문 스타일 맵", "신뢰도", "높음", "미지정 역할: 0"),
    ] {
        let report = stdout(
            command()
                .args(["--lang", lang, "--color=never", "paper", "inspect"])
                .arg(&input)
                .output()
                .unwrap(),
        );
        assert!(report.starts_with(title), "{report}");
        assert!(report.contains(heading), "{report}");
        assert!(report.contains(confidence), "{report}");
        assert_eq!(report.lines().last(), Some(summary));
        assert!(report.lines().all(|line| line.width() <= 80));
    }
}

#[test]
fn edit_uses_status_marks_without_echoing_edit_values() {
    let dir = std::env::temp_dir().join(format!("ahwp-edit-status-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("input.hwpx");
    let output = dir.join("output.hwpx");
    let created = command().args(["new", "-o"]).arg(&input).output().unwrap();
    assert!(created.status.success(), "{:?}", created.stderr);

    let edit = command()
        .args([
            "--lang",
            "en",
            "--ascii",
            "edit",
            "--set-meta",
            "title=unlogged sentinel",
        ])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    let stderr = String::from_utf8(edit.stderr.clone()).unwrap();
    assert!(
        stderr.lines().any(|line| line.trim() == "~  --set-meta"),
        "{stderr}"
    );
    assert!(
        stderr.contains("ok --set-meta: 1 applied, 0 unapplied"),
        "{stderr}"
    );
    assert!(!stderr.contains("unlogged sentinel"), "{stderr}");
    assert!(stdout(edit).starts_with("ok Edited document:"));
    assert!(output.is_file());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn localized_report_goldens_at_eighty_cells() {
    use serde_json::{Map, Value};

    let dir = std::env::temp_dir().join(format!("ahwp-report-goldens-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, target) in [
        ("fixtures/samples/journal-template.hwp", "journal.hwp"),
        ("fixtures/samples/report-tables.hwpx", "sample.hwpx"),
    ] {
        std::fs::copy(root.join(name), dir.join(target)).unwrap();
    }
    std::fs::write(dir.join("input.md"), "Anchor\n\n{{department}}\n").unwrap();
    std::fs::write(dir.join("lint.md"), "Date: 2026.6.19\n").unwrap();
    let mut pixmap = tiny_skia::Pixmap::new(8, 8).unwrap();
    pixmap.fill(tiny_skia::Color::BLACK);
    pixmap.save_png(dir.join("actual.png")).unwrap();
    pixmap.save_png(dir.join("reference.png")).unwrap();

    let run = |lang: &str, color: &str, args: &[&str], code| {
        let result = command()
            .current_dir(&dir)
            .args(["--lang", lang, "--color", color])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };

    run(
        "en",
        "never",
        &["new", "--from", "input.md", "-o", "input.hwpx"],
        0,
    );
    run(
        "en",
        "never",
        &[
            "edit",
            "input.hwpx",
            "--create-field",
            "Anchor=>recipient=Taylor",
            "--create-bookmark",
            "Anchor=>point",
            "-o",
            "edited.hwpx",
        ],
        0,
    );

    let cases: &[(&str, &[&str], i32)] = &[
        ("info", &["info", "sample.hwpx"], 0),
        ("fields", &["fields", "edited.hwpx"], 0),
        ("bookmarks", &["bookmarks", "edited.hwpx"], 0),
        ("slots", &["slots", "input.hwpx"], 0),
        ("styles", &["styles", "input.hwpx"], 0),
        ("paper_inspect", &["paper", "inspect", "journal.hwp"], 0),
        ("validate", &["validate", "input.hwpx"], 0),
        ("lint", &["lint", "lint.md"], 0),
        ("compare", &["compare", "input.hwpx", "edited.hwpx"], 1),
        (
            "diff",
            &[
                "diff",
                "input.hwpx",
                "--ref",
                "reference.png",
                "--ours-png",
                "actual.png",
                "-o",
                "diff.png",
            ],
            0,
        ),
    ];
    let mut snapshots = Map::new();
    for (name, args, code) in cases {
        for (lang, color) in [("en", "never"), ("ko", "never"), ("en", "always")] {
            let text = run(lang, color, args, *code);
            let plain = anstream::adapter::strip_str(&text).to_string();
            assert!(
                plain.lines().all(|line| line.width() <= 80),
                "{name}: {plain}"
            );
            assert_eq!(
                text.contains(char::from(27)),
                color == "always",
                "{name}: {text}"
            );
            snapshots.insert(format!("{name}.{lang}.{color}"), Value::String(text));
        }
    }
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/cli-human-reports-v1.json");
    let text = format!("{}\n", serde_json::to_string_pretty(&snapshots).unwrap());
    if std::env::var("HWP_UPDATE_REPORT_GOLDENS").as_deref() == Ok("1") {
        std::fs::write(golden, text).unwrap();
    } else {
        let expected: Map<String, Value> =
            serde_json::from_str(&std::fs::read_to_string(golden).unwrap()).unwrap();
        assert_eq!(snapshots.len(), expected.len());
        for (name, actual) in &snapshots {
            assert_eq!(Some(actual), expected.get(name), "{name}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undeclared_option_keeps_usage_at_the_current_command() {
    let output = command()
        .args(["--lang=en", "--bogus", "paper", "inspect"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.ends_with("Run 'ahwp help' for details.\n"),
        "{stderr}"
    );
}

#[test]
fn korean_usage_translation_preserves_user_input() {
    let output = command()
        .args([
            "--lang=ko",
            "paper",
            "inspect",
            "journal.hwp",
            "--color=Usage:",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("Usage:"), "{stderr}");
    assert!(
        stderr.lines().any(|line| line.starts_with("사용법:")),
        "{stderr}"
    );
}
