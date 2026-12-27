//! The committed journal template and manuscript go through the whole paper workflow (#597, AC2):
//! `paper inspect` -> `paper build` -> `validate` -> `lint --venue` -> `render`, for both variants.
//! No assertion depends on the installed fonts: the render only has to produce a page image.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, Output};

/// The venue asks for five keywords in each language and the sample has two.
const KEYWORDS: [(&str, &str); 2] = [
    (
        "keywords: [가상 자료, 반복 관측]",
        "keywords: [가상 자료, 반복 관측, 비교, 기준, 합성]",
    ),
    (
        "keywords_en: [fictional data, repeated observations]",
        "keywords_en: [fictional data, repeated observations, comparison, baseline, synthesis]",
    ),
];
const KEYWORD_RULE: &str = "paper/keyword-count";

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn ahwp<I: AsRef<OsStr>>(args: impl IntoIterator<Item = I>) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn run<I: AsRef<OsStr>>(args: impl IntoIterator<Item = I>) {
    let output = ahwp(args);
    assert!(output.status.success(), "{}", text(&output));
}

#[test]
fn sample_manuscript_builds_lints_and_renders_in_both_variants() {
    let dir = temp_path::TempPath::new("ahwp-paper-end-to-end", "work");
    std::fs::create_dir(&dir).unwrap();
    let template = repo("fixtures/samples/journal-template.hwp");
    let sample = repo("fixtures/samples/journal-manuscript.md");
    let profile = repo("examples/venue-profiles/profile-a.json");

    let mut source = std::fs::read_to_string(&sample).unwrap();
    for (from, to) in KEYWORDS {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source = source.replace(from, to);
    }
    let conforming = dir.join("conforming.md");
    std::fs::write(&conforming, source).unwrap();

    let map = dir.join("map.json");
    run([
        "paper".as_ref(),
        "inspect".as_ref(),
        template.as_os_str(),
        "-o".as_ref(),
        map.as_os_str(),
    ]);

    for variant in ["final", "review"] {
        for (name, manuscript, conforms) in [
            ("sample", &sample, false),
            ("conforming", &conforming, true),
        ] {
            let built = dir.join(format!("{name}-{variant}.hwp"));
            run([
                "paper".as_ref(),
                "build".as_ref(),
                "--template".as_ref(),
                template.as_os_str(),
                "--map".as_ref(),
                map.as_os_str(),
                "--from".as_ref(),
                manuscript.as_os_str(),
                "--variant".as_ref(),
                variant.as_ref(),
                "-o".as_ref(),
                built.as_os_str(),
            ]);
            run(["validate".as_ref(), built.as_os_str()]);

            let lint = ahwp([
                "lint".as_ref(),
                "--strict".as_ref(),
                "--venue".as_ref(),
                profile.as_os_str(),
                "--map".as_ref(),
                map.as_os_str(),
                "--variant".as_ref(),
                variant.as_ref(),
                built.as_os_str(),
            ]);
            let report = text(&lint);
            assert_eq!(
                lint.status.success(),
                conforms,
                "{name} {variant}: {report}"
            );
            assert_eq!(
                report.contains(KEYWORD_RULE),
                !conforms,
                "{name} {variant}: {report}"
            );

            let page = dir.join(format!("{name}-{variant}.png"));
            run([
                "render".as_ref(),
                built.as_os_str(),
                "-o".as_ref(),
                page.as_os_str(),
                "--dpi".as_ref(),
                "50".as_ref(),
                "--pages".as_ref(),
                "1".as_ref(),
            ]);
            let (width, height) = image::image_dimensions(&page).unwrap();
            assert!(width > 0 && height > width, "{width}x{height}");
        }
    }
}
