//! `ahwp redact --metadata` and `--metadata-only` (#694) in both formats.
//!
//! Inputs are built at run time and every value is synthetic. The memo refusal also runs on the
//! local-only genuine memo files when they are present (counted skips otherwise). No genuine file
//! with change-tracking authors or document history is available, so those two refusals use
//! synthetic records, streams and elements.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};

#[path = "common/fixture_skip.rs"]
mod fixture_skip;
#[path = "common/temp_path.rs"]
mod temp_path;

/// Parts of the author and last saver that occur nowhere else in an input.
const NAMES: [&str; 2] = ["Zebrawood", "Walrusson"];
const BODY_PHONE: &str = "010-2468-1357";
const TITLE_PHONE: &str = "010-9753-8642";
const SUMMARY: &str = "/\u{5}HwpSummaryInformation";
const HPF: &str = "Contents/content.hpf";

fn workdir(name: &str) -> temp_path::TempPath {
    let dir = temp_path::TempPath::new("hwp-cli-redact-metadata", name);
    let _ = std::fs::remove_dir_all(&*dir);
    std::fs::create_dir_all(&*dir).unwrap();
    dir
}

fn ahwp(args: &[&std::ffi::OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .output()
        .unwrap()
}

fn ok(output: Output, what: &str) -> Output {
    assert!(
        output.status.success(),
        "{what} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Rewrites a package: `edit` maps an entry's bytes, and `added` entries are appended.
fn rewrite_zip(path: &Path, edit: impl Fn(&str, String) -> String, added: &[(&str, &str)]) {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let staged = path.with_extension("staged");
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&staged).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name != HPF && name != "Contents/header.xml" {
            writer.raw_copy_file(entry).unwrap();
            continue;
        }
        drop(entry);
        let mut text = String::new();
        let mut entry = archive.by_index(index).unwrap();
        entry.read_to_string(&mut text).unwrap();
        writer.start_file(&name, options).unwrap();
        writer.write_all(edit(&name, text).as_bytes()).unwrap();
    }
    for (name, text) in added {
        writer.start_file(*name, options).unwrap();
        writer.write_all(text.as_bytes()).unwrap();
    }
    writer.finish().unwrap();
    std::fs::rename(staged, path).unwrap();
}

/// `[hwpx, hwp]` inputs with `body` and every document property set. The HWP5 file also has the
/// last saver in free sectors: a removed stream that an in-place write leaves behind.
fn inputs(dir: &Path, body: &str) -> [PathBuf; 2] {
    let md = dir.join("in.md");
    std::fs::write(&md, body).unwrap();
    let hwpx = dir.join("in.hwpx");
    ok(
        ahwp(&[
            "new".as_ref(),
            "--from".as_ref(),
            md.as_ref(),
            "-o".as_ref(),
            hwpx.as_ref(),
        ]),
        "new",
    );
    rewrite_zip(
        &hwpx,
        |name, text| {
            if name != HPF {
                return text;
            }
            let (head, rest) = text.split_once("<opf:metadata>").unwrap();
            let (_, tail) = rest.split_once("</opf:metadata>").unwrap();
            let meta = |name: &str, value: &str| {
                format!(r#"<opf:meta name="{name}" content="text">{value}</opf:meta>"#)
            };
            format!(
                "{head}<opf:metadata><opf:title>안내 {TITLE_PHONE}</opf:title><opf:language>ko</opf:language>{}{}{}{}{}{}{}</opf:metadata>{tail}",
                meta("creator", "Zebrawood &amp; Co"),
                meta("subject", "주제"),
                meta("description", "설명"),
                meta("lastsaveby", "Walrusson"),
                meta("CreatedDate", "2026-01-02T03:04:05Z"),
                meta("ModifiedDate", "2026-01-03T03:04:05Z"),
                meta("keyword", "키워드"),
            )
        },
        &[],
    );
    let hwp = dir.join("in.hwp");
    ok(
        ahwp(&[
            "convert".as_ref(),
            hwpx.as_ref(),
            "-o".as_ref(),
            hwp.as_ref(),
        ]),
        "convert",
    );
    let mut container = cfb::open_rw(&hwp).unwrap();
    let remnant: Vec<u8> = "Walrusson "
        .repeat(400)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    container
        .create_stream("/Remnant")
        .unwrap()
        .write_all(&remnant)
        .unwrap();
    container.flush().unwrap();
    container.remove_stream("/Remnant").unwrap();
    container.flush().unwrap();
    drop(container);
    assert!(
        holds(&std::fs::read(&hwp).unwrap(), &"Walrusson ".repeat(8)),
        "the input has no free-sector remnant"
    );
    for input in [&hwpx, &hwp] {
        let meta = properties(input);
        assert_eq!(meta["author"], "Zebrawood & Co", "{}", ext(input));
        assert_eq!(meta["last_saved_by"], "Walrusson", "{}", ext(input));
    }
    [hwpx, hwp]
}

fn ext(path: &Path) -> String {
    path.extension().unwrap().to_string_lossy().into_owned()
}

/// The document properties, as the reader sees them.
fn properties(path: &Path) -> Value {
    let dump = path.with_extension(format!("{}.json", ext(path)));
    ok(
        ahwp(&[
            "convert".as_ref(),
            path.as_ref(),
            "-o".as_ref(),
            dump.as_ref(),
        ]),
        "convert json",
    );
    let doc: Value = serde_json::from_slice(&std::fs::read(dump).unwrap()).unwrap();
    doc["metadata"].clone()
}

fn text(path: &Path) -> String {
    String::from_utf8(ok(ahwp(&["cat".as_ref(), path.as_ref()]), "cat").stdout).unwrap()
}

/// Every HWP5 stream or HWPX entry by name. A compressed HWP5 stream also has its inflated bytes.
fn parts(path: &Path) -> BTreeMap<(String, usize), Vec<u8>> {
    let list = if ext(path) == "hwp" {
        hwp5::container::all_stream_bytes(path, u64::MAX).unwrap()
    } else {
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        (0..archive.len())
            .map(|index| {
                let mut entry = archive.by_index(index).unwrap();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (entry.name().unwrap().into_owned(), bytes)
            })
            .collect()
    };
    let mut out = BTreeMap::new();
    for (name, bytes) in list {
        let copy = usize::from(out.contains_key(&(name.clone(), 0)));
        assert!(out.insert((name, copy), bytes).is_none(), "duplicate part");
    }
    out
}

fn holds(bytes: &[u8], value: &str) -> bool {
    let utf16: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [value.as_bytes(), &utf16]
        .iter()
        .any(|needle| bytes.windows(needle.len()).any(|w| w == *needle))
}

/// Runs `redact` with a report and checks that its output and report are content-free.
fn redact(input: &Path, output: &Path, extra: &[&str]) -> (Output, Value) {
    let report = output.with_extension("report.json");
    let _ = std::fs::remove_file(&report);
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("redact")
        .arg(input)
        .arg("-o")
        .arg(output)
        .arg("--report")
        .arg(&report)
        .args(extra)
        .output()
        .unwrap();
    let raw = std::fs::read(&report).unwrap_or_else(|e| {
        panic!("no report ({e}): {}", String::from_utf8_lossy(&run.stderr));
    });
    for (what, bytes) in [
        ("stdout", &run.stdout),
        ("stderr", &run.stderr),
        ("report", &raw),
    ] {
        for value in NAMES.iter().chain(&[BODY_PHONE, TITLE_PHONE]) {
            assert!(!holds(bytes, value), "{what} leaks a value");
        }
    }
    let value: Value = serde_json::from_slice(&raw).unwrap();
    if run.status.success() {
        assert_eq!(
            value["protection"],
            json!({
                "writable": true, "reasons": [], "unclassified": []
            })
        );
    }

    assert_valid(&value);
    (run, value)
}

fn assert_valid(report: &Value) {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/redact-report-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    assert!(validator.is_valid(report), "report fails redact-report-v1");
}

/// The properties a run must leave behind, with everything else equal to the input's.
fn assert_cleaned(input: &Path, output: &Path) {
    let format = ext(input);
    let mut expected = properties(input);
    let fields = expected.as_object_mut().unwrap();
    fields.remove("author");
    fields.remove("last_saved_by");
    fields["title"] = "안내 010-****-8642".into();
    assert_eq!(properties(output), expected, "{format}");
    let metadata_part = if format == "hwp" { SUMMARY } else { HPF };
    for ((part, _), bytes) in parts(output) {
        for name in NAMES {
            assert!(!holds(&bytes, name), "{format}: a name is left in {part:?}");
        }
        assert!(
            part != metadata_part || !holds(&bytes, TITLE_PHONE),
            "{format}: the title's phone number is left"
        );
    }
    // For HWP5 this covers free sectors, which belong to no stream.
    let file = std::fs::read(output).unwrap();
    for name in NAMES {
        assert!(!holds(&file, name), "{format}: a name is left in the file");
    }
}

/// Every part except the metadata part is byte-identical to the input's.
fn assert_rest_identical(input: &Path, output: &Path) {
    let keep = |path: &Path| {
        let mut parts = parts(path);
        parts.retain(|(name, _), _| name != SUMMARY && name != HPF);
        parts
    };
    let (before, after) = (keep(input), keep(output));
    let names = |parts: &BTreeMap<(String, usize), Vec<u8>>| -> Vec<(String, usize)> {
        parts.keys().cloned().collect()
    };
    assert_eq!(names(&before), names(&after), "{}", ext(input));
    for (name, bytes) in &before {
        assert!(
            after[name] == *bytes,
            "{}: {:?} changed",
            ext(input),
            name.0
        );
    }
}

#[test]
fn metadata_only_cleans_the_properties_and_nothing_else() {
    let dir = workdir("only");
    for input in inputs(&dir, &format!("# 제목\n\n연락처 {BODY_PHONE}\n")) {
        let output = dir.join(format!("out.{}", ext(&input)));
        let (run, report) = redact(&input, &output, &["--metadata-only", "--verify"]);
        ok(run, "redact --metadata-only");
        assert_cleaned(&input, &output);
        assert_rest_identical(&input, &output);
        assert!(text(&output).contains(BODY_PHONE), "the body was changed");
        assert_eq!(report["total"], 0);
        assert_eq!(report["verification"]["body_rescan"], Value::Null);
        assert_eq!(report["verification"]["preview_rescan"], Value::Null);
        assert_eq!(report["verification"]["originals_absent"], Value::Null);
        assert_eq!(report["notes"], json!(["content_not_scanned"]));
        assert_eq!(
            report["metadata"],
            json!({
                "cleared": ["author", "last_saved_by"],
                "masked": {"title": {"phone": 1}},
                "refused_locations": {},
                "verified": true
            })
        );

        // A second run finds nothing left to do.
        let again = dir.join(format!("again.{}", ext(&input)));
        let (run, report) = redact(&output, &again, &["--metadata-only"]);
        ok(run, "second run");
        assert_eq!(report["metadata"]["cleared"], json!([]));
        assert_eq!(report["metadata"]["masked"], json!({}));
    }
}

fn metadata_part(path: &Path) -> Vec<u8> {
    let name = if ext(path) == "hwp" { SUMMARY } else { HPF };
    parts(path).remove(&(name.to_string(), 0)).unwrap()
}

/// Where the value of summary property `pid` starts.
fn property(summary: &[u8], pid: u32) -> usize {
    let word = |at: usize| u32::from_le_bytes(summary[at..at + 4].try_into().unwrap());
    let entry = (0..14).map(|i| 56 + i * 8).find(|at| word(*at) == pid);
    48 + word(entry.unwrap() + 4) as usize
}

/// Removes one paragraph terminator from the stored body.
fn remove_a_terminator(path: &Path) {
    const SECTION: &str = "/BodyText/Section0";
    let mut container = hwp5::Hwp5Container::open(path).unwrap();
    let compressed = container.file_header().is_compressed();
    let mut section = container.read_record_stream(SECTION).unwrap();
    drop(container);
    let (mut at, mut last) = (0, None);
    while at < section.len() {
        let header = u32::from_le_bytes(section[at..at + 4].try_into().unwrap());
        let size = (header >> 20) as usize;
        assert!(size < 0xfff, "a short record was expected");
        at += 4 + size;
        if (header & 0x3ff) as u16 == hwp5::record::tag::PARA_TEXT && section[at - 2..at] == [13, 0]
        {
            last = Some(at - 2);
        }
    }
    let last = last.expect("no paragraph terminator");
    section[last..last + 2].copy_from_slice(&[b'A', 0]);
    if compressed {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&section).unwrap();
        section = encoder.finish().unwrap();
    }
    hwp5::container::replace_stream(path, SECTION, &section).unwrap();
}

/// Neither mode changes the content or previews when there is nothing to mask in the content,
/// even where the HWP5 writer would repair the body.
#[test]
fn a_missing_hwp5_paragraph_terminator_is_not_repaired() {
    let dir = workdir("terminator");
    let [_, hwp] = inputs(&dir, "# 제목\n\n개인정보 없음\n");
    remove_a_terminator(&hwp);
    for mode in ["--metadata-only", "--metadata"] {
        let output = dir.join("out.hwp");
        let (run, _) = redact(&hwp, &output, &[mode]);
        ok(run, mode);
        assert_rest_identical(&hwp, &output);
    }
}

/// Every stored value that isn't cleared or masked keeps its bytes, including the dates and the
/// values the model doesn't hold, with and without content to mask.
#[test]
fn other_stored_properties_keep_their_bytes() {
    let dir = workdir("kept");
    let bodies = ["개인정보 없음".to_string(), format!("연락처 {BODY_PHONE}")];
    for (body, mode) in bodies
        .iter()
        .flat_map(|body| ["--metadata-only", "--metadata"].map(|mode| (body, mode)))
    {
        let [hwpx, hwp] = inputs(&dir, &format!("# 제목\n\n{body}\n"));
        rewrite_zip(
            &hwpx,
            |name, text| {
                if name != HPF {
                    return text;
                }
                let changed = text
                    .replace("2026-01-02T03:04:05Z", "2026-01-02T03:04:05.1234567Z")
                    .replace("2026-01-03T03:04:05Z", "2026-01-03T03:04:05+09:00")
                    .replace("<opf:language>ko", "<opf:language>en")
                    .replace(
                        "</opf:metadata>",
                        r#"<opf:meta name="date" content="text">2026-01-02</opf:meta></opf:metadata>"#,
                    );
                assert!(changed.contains(".1234567Z") && changed.contains("+09:00"));
                assert!(changed.contains("<opf:language>en"));
                changed
            },
            &[],
        );
        let before = String::from_utf8(metadata_part(&hwpx)).unwrap();
        let output = dir.join("out.hwpx");
        ok(redact(&hwpx, &output, &[mode]).0, mode);
        let expected = before
            .replace(
                r#"<opf:meta name="creator" content="text">Zebrawood &amp; Co</opf:meta>"#,
                r#"<opf:meta name="creator" content="text"/>"#,
            )
            .replace(
                r#"<opf:meta name="lastsaveby" content="text">Walrusson</opf:meta>"#,
                r#"<opf:meta name="lastsaveby" content="text"/>"#,
            )
            .replace(TITLE_PHONE, "010-****-8642");
        assert_eq!(
            String::from_utf8(metadata_part(&output)).unwrap(),
            expected,
            "{mode} {body}"
        );

        let mut summary = metadata_part(&hwp);
        summary[4..8].copy_from_slice(&0x0002_0105u32.to_le_bytes());
        let (application, date) = (property(&summary, 0x09) + 8, property(&summary, 0x14) + 8);
        summary[application] = b'X';
        summary[date] = b'7';
        for (pid, value) in [(0x0B, 11), (0x0E, 12), (0x15, 13)] {
            let at = property(&summary, pid) + 4;
            summary[at] = value;
        }
        hwp5::container::replace_stream(&hwp, SUMMARY, &summary).unwrap();
        let output = dir.join("out.hwp");
        ok(redact(&hwp, &output, &[mode]).0, mode);
        let after = metadata_part(&output);
        assert_eq!(after[..48], summary[..48], "{mode} {body}: header");
        for (pid, len) in [
            (0x09, 22),
            (0x14, 24),
            (0x0B, 12),
            (0x0C, 12),
            (0x0D, 12),
            (0x0E, 8),
            (0x15, 8),
        ] {
            let value = |part: &[u8]| part[property(part, pid)..][..len].to_vec();
            assert_eq!(value(&after), value(&summary), "{mode} {body}: {pid:#x}");
        }
    }
}

/// A name the model reader doesn't see must not pass as cleaned.
#[test]
fn refuses_an_unrecognized_metadata_part() {
    const KIND: &str = "unrecognized_metadata";
    let dir = workdir("unrecognized");
    let [hwpx, hwp] = inputs(&dir, "# 제목\n\n본문\n");

    let creator = r#"<opf:meta name="creator" content="text">Zebrawood &amp; Co</opf:meta>"#;
    for (from, to) in [
        (
            creator,
            r#"<opf:meta name="creator" content="Walrusson"/>"#.to_string(),
        ),
        (
            creator,
            format!(r#"{creator}<opf:meta name="creator" content="text">hwp-cli</opf:meta>"#),
        ),
        (
            creator,
            format!(r#"{creator}<opf:meta name="manager" content="text">Walrusson</opf:meta>"#),
        ),
        (creator, format!("{creator}<!--Walrusson-->")),
        (
            "</opf:metadata>",
            "</opf:metadata><opf:metadata><opf:title>Walrusson</opf:title></opf:metadata>".into(),
        ),
    ] {
        let input = dir.join("other.hwpx");
        std::fs::copy(&hwpx, &input).unwrap();
        rewrite_zip(
            &input,
            |name, text| {
                if name != HPF {
                    return text;
                }
                assert_eq!(text.matches(from).count(), 1);
                text.replace(from, &to)
            },
            &[],
        );
        assert_refused(&input, &dir, KIND);
    }

    // A second package document, first unlisted and then listed as a root file.
    let input = dir.join("second.hwpx");
    std::fs::copy(&hwpx, &input).unwrap();
    rewrite_zip(&input, |_, text| text, &[("Contents/other.hpf", "<a/>")]);
    assert_refused(&input, &dir, KIND);
    let container = parts(&hwpx)[&("META-INF/container.xml".to_string(), 0)].clone();
    let container = String::from_utf8(container).unwrap();
    let listed = container.replacen(HPF, "Contents/other.xml", 1);
    assert_ne!(listed, container);
    std::fs::copy(&hwpx, &input).unwrap();
    hwpx::patch::replace_entry(&input, "META-INF/container.xml", listed.as_bytes()).unwrap();
    assert_refused(&input, &dir, KIND);

    // An attached file counts only when it is listed as the package document.
    std::fs::copy(&hwpx, &input).unwrap();
    rewrite_zip(&input, |_, text| text, &[("BinData/guide.opf", "<a/>")]);
    let output = dir.join("attached.hwpx");
    for mode in ["--metadata", "--metadata-only"] {
        ok(redact(&input, &output, &[mode]).0, mode);
    }
    let listed = container.replacen(HPF, "BinData/guide.opf", 1);
    hwpx::patch::replace_entry(&input, "META-INF/container.xml", listed.as_bytes()).unwrap();
    assert_refused(&input, &dir, KIND);

    // Neither part that locates the metadata may be missing.
    for missing in [HPF, "META-INF/container.xml"] {
        let mut archive = zip::ZipArchive::new(std::fs::File::open(&hwpx).unwrap()).unwrap();
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&input).unwrap());
        for index in 0..archive.len() {
            let entry = archive.by_index_raw(index).unwrap();
            if entry.name().unwrap() != missing {
                writer.raw_copy_file(entry).unwrap();
            }
        }
        writer.finish().unwrap();
        eprintln!("case: no {missing}");
        assert_refused(&input, &dir, KIND);
    }

    type Edit = fn(&mut Vec<u8>);
    let edits: [(&str, Edit); 10] = [
        ("another string type", |s| {
            let at = property(s, 0x04);
            s[at] = 0x1e;
        }),
        ("text after a NUL", |s| {
            let at = property(s, 0x04) + 8 + 2;
            s[at..at + 2].fill(0);
        }),
        ("text after a NUL in a kept property", |s| {
            let at = property(s, 0x09) + 8 + 2;
            s[at..at + 2].fill(0);
        }),
        ("nonzero padding", |s| {
            // "주제" and its NUL take 6 bytes, so 2 bytes of padding follow.
            let at = property(s, 0x03) + 8 + 6;
            assert_eq!(s[at..at + 2], [0, 0]);
            s[at] = b'W';
        }),
        ("a dictionary name", |s| *s.last_mut().unwrap() = b'W'),
        ("bytes after the section", |s| s.extend(b"Walrusson")),
        ("a second section", |s| s[24] = 2),
        ("a duplicate property", |s| {
            assert_eq!(s[64], 0x03);
            s[64] = 0x04;
        }),
        ("an unknown property", |s| {
            assert_eq!(s[64], 0x03);
            s[64] = 0x0F;
        }),
        ("an offset out of range", |s| s[68..72].fill(0x7f)),
    ];
    for (what, edit) in edits {
        let input = dir.join("other.hwp");
        std::fs::copy(&hwp, &input).unwrap();
        let mut summary = metadata_part(&hwp);
        edit(&mut summary);
        hwp5::container::replace_stream(&input, SUMMARY, &summary).unwrap();
        eprintln!("case: {what}");
        assert_refused(&input, &dir, KIND);
    }
    let input = dir.join("none.hwp");
    std::fs::copy(&hwp, &input).unwrap();
    let mut container = cfb::open_rw(&input).unwrap();
    container.remove_stream(SUMMARY).unwrap();
    container.flush().unwrap();
    drop(container);
    assert_refused(&input, &dir, KIND);
}

/// The accepted form was measured in files saved by Hancom, so the local ones must be accepted,
/// and an edit that changes nothing must return the same bytes.
#[test]
fn accepts_the_metadata_of_genuine_files() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for format in ["hwp5", "hwpx"] {
        let dir = root.join(format);
        let mut checked = 0;
        if fixture_skip::fixture_missing(&dir.join(format!(
            "memo1.{}",
            if format == "hwp5" { "hwp" } else { "hwpx" }
        ))) {
            continue;
        }
        let mut pending = vec![dir];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                let part = match path.extension().and_then(|e| e.to_str()) {
                    Some("hwp") => hwp5::Hwp5Container::open(&path)
                        .and_then(|mut c| c.read_stream_raw(SUMMARY))
                        .unwrap(),
                    Some("hwpx") => {
                        let mut package = hwpx::HwpxPackage::open(&path).unwrap();
                        let mut read = |name| package.read_entry_bounded(name, 1 << 24).unwrap();
                        let container = read("META-INF/container.xml");
                        assert!(
                            hwpx::stored_meta::is_only_package_document(&container),
                            "{}",
                            path.display()
                        );
                        read(HPF)
                    }
                    _ => continue,
                };
                let same = if format == "hwp5" {
                    hwp5::summary::edit_stored(&part, |_| ())
                } else {
                    hwpx::stored_meta::edit_stored(&part, |_| ())
                };
                assert!(same == Some(part), "{} is refused", path.display());
                checked += 1;
            }
        }
        assert!(checked > 0, "{format}: no file was checked");
    }
}

#[test]
fn metadata_also_masks_the_body() {
    let dir = workdir("with-content");
    for input in inputs(&dir, &format!("# 제목\n\n연락처 {BODY_PHONE}\n")) {
        let output = dir.join(format!("out.{}", ext(&input)));
        let (run, report) = redact(&input, &output, &["--metadata"]);
        ok(run, "redact --metadata");
        assert_cleaned(&input, &output);
        assert!(text(&output).contains("010-****-1357"));
        assert_eq!(report["total"], 1);
        assert_eq!(report["verification"]["originals_absent"], true);
        assert_eq!(report["metadata"]["verified"], true);
        assert!(
            !report["notes"]
                .as_array()
                .unwrap()
                .contains(&"metadata_not_scrubbed".into())
        );
    }
}

#[test]
fn metadata_cleans_a_document_whose_body_has_nothing_to_mask() {
    let dir = workdir("clean-body");
    for input in inputs(&dir, "# 제목\n\n개인정보 없음\n") {
        let output = dir.join(format!("out.{}", ext(&input)));
        let (run, report) = redact(&input, &output, &["--metadata"]);
        ok(run, "redact --metadata");
        assert_cleaned(&input, &output);
        assert_rest_identical(&input, &output);
        assert_eq!(report["verification"]["body_rescan"], 0);
    }
}

#[test]
fn without_an_option_the_properties_stay() {
    let dir = workdir("off");
    for input in inputs(&dir, &format!("# 제목\n\n연락처 {BODY_PHONE}\n")) {
        let output = dir.join(format!("out.{}", ext(&input)));
        let (run, report) = redact(&input, &output, &[]);
        ok(run, "redact");
        assert_eq!(properties(&output), properties(&input));
        assert_eq!(report.get("metadata"), None);
        assert!(
            report["notes"]
                .as_array()
                .unwrap()
                .contains(&"metadata_not_scrubbed".into())
        );
    }
}

#[test]
fn dry_run_checks_without_publishing_and_the_options_exclude_each_other() {
    let dir = workdir("dry-run");
    for input in inputs(&dir, "# 제목\n\n본문\n") {
        let output = dir.join(format!("out.{}", ext(&input)));
        let (run, report) = redact(&input, &output, &["--metadata-only", "--dry-run"]);
        ok(run, "dry run");
        assert!(!output.exists(), "a dry run published its output");
        assert_eq!(report["metadata"]["verified"], true);

        let both = ahwp(&[
            "redact".as_ref(),
            input.as_ref(),
            "-o".as_ref(),
            output.as_ref(),
            "--metadata".as_ref(),
            "--metadata-only".as_ref(),
        ]);
        assert!(!both.status.success() && !output.exists());
    }
}

/// Both modes refuse `input`, name `kind` and publish nothing.
fn assert_refused(input: &Path, dir: &Path, kind: &str) {
    for mode in ["--metadata", "--metadata-only"] {
        let output = dir.join(format!("refused.{}", ext(input)));
        let (run, report) = redact(input, &output, &[mode]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success(), "{mode}: {kind} was not refused");
        assert!(stderr.contains(kind), "{mode}: {stderr}");
        assert!(!output.exists(), "{mode}: a refused output was published");
        let found = report["metadata"]["refused_locations"][kind].as_u64();
        assert!(found.is_some_and(|n| n > 0), "{mode}: {report}");
        assert_eq!(report["metadata"]["verified"], Value::Null);
    }
}

#[test]
fn refuses_memos() {
    let dir = workdir("memos");
    let ops = dir.join("ops.json");
    std::fs::write(
        &ops,
        r#"[{"op":"memo_add","section":0,"anchor":{"para":1,"start":0,"end":2},"author":"Walrusson","body":["메모"]}]"#,
    )
    .unwrap();
    for input in inputs(&dir, "# 제목\n\n본문 문단\n") {
        let with_memo = dir.join(format!("memo.{}", ext(&input)));
        ok(
            ahwp(&[
                "edit".as_ref(),
                input.as_ref(),
                "-o".as_ref(),
                with_memo.as_ref(),
                "--ops".as_ref(),
                ops.as_ref(),
            ]),
            "memo_add",
        );
        assert_refused(&with_memo, &dir, "memos");
    }
}

/// A memo body that no field points to still holds its author and text.
#[test]
fn refuses_an_hwp5_memo_body_without_its_field() {
    let dir = workdir("memo-body");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let mut doc = hwp5::read_document(&hwp).unwrap().document;
    let last = doc.sections[0].paragraphs.last_mut().unwrap();
    last.extras.push(hwp_model::OpaqueRecord {
        tag: hwp5::record::tag::MEMO_LIST,
        data: 1u32.to_le_bytes().to_vec(),
        children: Vec::new(),
    });
    let orphan = dir.join("orphan.hwp");
    let options = hwp5::WriteOptions {
        preserve_linesegs: true,
        ..Default::default()
    };
    hwp5::write_document(&doc, &orphan, &options).unwrap();
    assert_refused(&orphan, &dir, "memos");
}

/// One stored HWP5 record.
fn record(tag: u16, data: &[u8]) -> Vec<u8> {
    let header = u32::from(tag) | (data.len() as u32) << 20;
    [&header.to_le_bytes(), data].concat()
}

/// Adds `bytes` to the end of a record stream.
fn append(path: &Path, stream: &str, bytes: &[u8]) {
    let mut container = hwp5::Hwp5Container::open(path).unwrap();
    assert!(container.file_header().is_compressed());
    let records = container.read_record_stream(stream).unwrap();
    drop(container);
    let packed = hwp5::codec::compress(&[&records, bytes].concat());
    hwp5::container::replace_stream(path, stream, &packed).unwrap();
}

/// The document reader resolves these spellings, so the check must too.
#[test]
fn refuses_hwpx_memos_in_another_spelling() {
    let dir = workdir("memo-spelling");
    let [hwpx, _] = inputs(&dir, "# 제목\n\n본문\n");
    for kind in [r#"type="MEM&#79;""#, r#"hp:type="MEMO""#] {
        let input = dir.join("spelling.hwpx");
        std::fs::copy(&hwpx, &input).unwrap();
        let part = format!(r#"<a xmlns:hp="urn:a"><hp:fieldBegin {kind}/></a>"#);
        rewrite_zip(&input, |_, text| text, &[("Contents/extra.xml", &part)]);
        eprintln!("case: {kind}");
        assert_refused(&input, &dir, "memos");
    }
}

#[test]
fn refuses_an_hwp5_memo_control_without_its_command() {
    let dir = workdir("memo-control");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let control = record(hwp5::record::tag::CTRL_HEADER, b"em%%\0\0\0\0\0\0\0");
    append(&hwp, "/BodyText/Section0", &control);
    assert_refused(&hwp, &dir, "memos");
}

/// CFB names ignore letter case.
#[test]
fn refuses_an_hwp5_memo_in_a_section_named_in_another_case() {
    let dir = workdir("memo-case");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let memo = record(hwp5::record::tag::MEMO_LIST, &1u32.to_le_bytes());
    for stream in ["/BodyText/section1", "/VIEWTEXT/Section0"] {
        let input = dir.join("case.hwp");
        std::fs::copy(&hwp, &input).unwrap();
        let mut container = cfb::open_rw(&input).unwrap();
        let storage = Path::new(stream).parent().unwrap();
        if !container.exists(storage) {
            container.create_storage(storage).unwrap();
        }
        container
            .create_stream(stream)
            .unwrap()
            .write_all(&hwp5::codec::compress(&memo))
            .unwrap();
        container.flush().unwrap();
        drop(container);
        eprintln!("case: {stream}");
        assert_refused(&input, &dir, "memos");
    }
}

/// Only the CRC-32 and size of the records, and zeros, may follow the compressed data.
#[test]
fn refuses_other_bytes_after_compressed_records() {
    let dir = workdir("deflate-end");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let name: Vec<u8> = "Walrusson"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for stream in ["/BodyText/Section0", "/DocInfo"] {
        let mut container = hwp5::Hwp5Container::open(&hwp).unwrap();
        let records = container.read_record_stream(stream).unwrap();
        drop(container);
        let packed = hwp5::codec::compress(&records);
        let mut crc = flate2::Crc::new();
        crc.update(&records);
        let end = [crc.sum().to_le_bytes(), crc.amount().to_le_bytes()].concat();
        let input = dir.join("end.hwp");
        for (case, bytes) in [
            ("a name after it", [&packed[..], &name].concat()),
            ("8 other bytes after it", [&packed[..], &name[..8]].concat()),
            (
                "a name after the CRC-32 and size",
                [&packed[..], &end, &name].concat(),
            ),
        ] {
            std::fs::copy(&hwp, &input).unwrap();
            hwp5::container::replace_stream(&input, stream, &bytes).unwrap();
            eprintln!("case: {case} in {stream}");
            assert_unreadable(&input, &dir);
        }
        // Genuine files end in these ways, or with nothing.
        for (case, tail) in [
            ("CRC-32 and size", end.clone()),
            ("zeros", vec![0; 20]),
            ("CRC-32, size and zeros", [&end[..], &[0; 8]].concat()),
        ] {
            std::fs::copy(&hwp, &input).unwrap();
            let bytes = [&packed[..], &tail].concat();
            hwp5::container::replace_stream(&input, stream, &bytes).unwrap();
            let output = dir.join("accepted.hwp");
            let (run, _) = redact(&input, &output, &["--metadata-only"]);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "{case} in {stream}: {stderr}");
            std::fs::remove_file(&output).unwrap();
        }
    }
}

/// A `/ViewText/` stream that holds `plain` followed by zeros up to a 16-byte block. The key comes
/// from a payload that decodes to zeros after its seed (see `hwp5::distdoc`).
fn view_text(mut plain: Vec<u8>) -> Vec<u8> {
    use aes::cipher::{Array, BlockCipherEncrypt, KeyInit};
    let mut random = 0_u32;
    let mut next = || {
        random = random.wrapping_mul(214_013).wrapping_add(2_531_011);
        random >> 16 & 0x7fff
    };
    let mut payload = Vec::new();
    while payload.len() < 256 {
        let byte = next() as u8;
        let run = (next() & 0xf) as usize + 1;
        payload.resize(payload.len() + run, byte);
    }
    payload.truncate(256);
    payload[..4].fill(0);
    plain.resize(plain.len().next_multiple_of(16), 0);
    let cipher = aes::Aes128::new(&Array::from([0; 16]));
    for block in plain.as_chunks_mut::<16>().0 {
        let mut encrypted = Array::from(*block);
        cipher.encrypt_block(&mut encrypted);
        block.copy_from_slice(&encrypted);
    }
    let mut stream = record(hwp5::record::tag::DISTRIBUTE_DOC_DATA, &payload);
    stream.extend(plain);
    stream
}

#[test]
fn a_readable_distribution_document_cannot_be_rewritten() {
    let dir = workdir("distribution");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let mut container = hwp5::Hwp5Container::open(&hwp).unwrap();
    let records = container.read_record_stream("/BodyText/Section0").unwrap();
    let mut header = container.read_stream_raw("/FileHeader").unwrap();
    drop(container);
    header[36] |= 4;
    hwp5::container::replace_stream(&hwp, "/FileHeader", &header).unwrap();
    let mut file = cfb::open_rw(&hwp).unwrap();
    file.create_storage("/ViewText").unwrap();
    file.flush().unwrap();
    drop(file);

    let mut crc = flate2::Crc::new();
    crc.update(&records);
    let mut plain = hwp5::codec::compress(&records);
    for value in [crc.sum(), crc.amount()] {
        plain.resize(plain.len().next_multiple_of(16), 0);
        plain.extend(value.to_le_bytes());
    }
    hwp5::container::replace_stream(&hwp, "/ViewText/Section0", &view_text(plain)).unwrap();
    ok(
        ahwp(&["cat".as_ref(), hwp.as_ref()]),
        "read distribution body",
    );
    assert_protected(
        &hwp,
        &dir.join("out.hwp"),
        json!({
            "writable": false, "reasons": ["distribution"], "unclassified": []
        }),
    );
}

#[test]
fn an_unclassified_hwpx_signature_entry_blocks_writes() {
    let dir = workdir("signature");
    let [hwpx, _] = inputs(&dir, "# 제목\n\n본문\n");
    rewrite_zip(
        &hwpx,
        |_, text| text,
        &[("META-INF/documentsignatures.xml", "<synthetic/>")],
    );
    assert_protected(
        &hwpx,
        &dir.join("out.hwpx"),
        json!({
            "writable": false, "reasons": [], "unclassified": ["signature_entry"]
        }),
    );
    let original = std::fs::read(&hwpx).unwrap();
    let run = ahwp(&[
        "edit".as_ref(),
        hwpx.as_ref(),
        "-o".as_ref(),
        hwpx.as_ref(),
        "--replace".as_ref(),
        "본문=>교체".as_ref(),
    ]);
    assert!(!run.status.success());
    assert!(String::from_utf8_lossy(&run.stderr).contains("HWP_DOCUMENT_NOT_WRITABLE"));
    assert_eq!(std::fs::read(&hwpx).unwrap(), original);
}

#[test]
fn unreadable_manifest_is_reported_by_info_after_archive_read_error() {
    let dir = workdir("manifest-crc");
    let input = dir.join("in.hwpx");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let manifest = b"<manifest fixture='crc-check'/>";
    for (name, payload) in [
        ("mimetype", b"application/hwp+zip".as_slice()),
        ("version.xml", b"<version/>".as_slice()),
        ("META-INF/manifest.xml", manifest.as_slice()),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(payload).unwrap();
    }
    let mut bytes = zip.finish().unwrap().into_inner();
    let at = bytes
        .windows(manifest.len())
        .position(|window| window == manifest)
        .unwrap();
    // Keep the listed entry and its size intact, but cause its CRC check to fail on read.
    bytes[at + 1] = b'M';
    std::fs::write(&input, bytes).unwrap();
    let mut package = hwpx::HwpxPackage::open(&input).unwrap();
    assert!(matches!(
        package.read_entry("META-INF/manifest.xml"),
        Err(error) if !matches!(error, hwpx::HwpxError::EntryNotFound(_))
    ));
    drop(package);
    assert_protected(
        &input,
        &dir.join("out.hwpx"),
        json!({
            "writable": false, "reasons": [], "unclassified": ["malformed_manifest"]
        }),
    );
}

fn assert_protected(input: &Path, output: &Path, expected: Value) {
    let original = std::fs::read(input).unwrap();
    let info = ok(
        ahwp(&["info".as_ref(), input.as_ref(), "--json".as_ref()]),
        "info",
    );
    let info: Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(info["protection"], expected);
    for flags in [
        &["--metadata-only"][..],
        &["--metadata-only", "--dry-run"][..],
    ] {
        let (run, report) = redact(input, output, flags);
        assert!(!run.status.success());
        assert!(String::from_utf8_lossy(&run.stderr).contains("HWP_DOCUMENT_NOT_WRITABLE"));
        assert_eq!(report["protection"], expected);
        assert_eq!(report["refusal"]["code"], "HWP_DOCUMENT_NOT_WRITABLE");
        assert!(!output.exists());
        assert_eq!(std::fs::read(input).unwrap(), original);
    }
}

/// The document chooses its stream names, so one can hold a person's name.
#[test]
fn a_refusal_does_not_show_a_stream_name() {
    let dir = workdir("stream-name");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let packed = [&hwp5::codec::compress(b"")[..], b"x"].concat();
    let mut container = cfb::open_rw(&hwp).unwrap();
    container
        .create_stream("/BodyText/Walrusson")
        .unwrap()
        .write_all(&packed)
        .unwrap();
    container.flush().unwrap();
    drop(container);
    assert_unreadable(&hwp, &dir);
}

/// Nothing after a record that is cut short can be checked.
#[test]
fn refuses_records_that_cannot_be_read_to_the_end() {
    let dir = workdir("cut-short");
    let [_, hwp] = inputs(&dir, "# 제목\n\n본문\n");
    let name: Vec<u8> = "Walrusson"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // This header says that 4094 bytes follow it.
    let cut_short = (0x3fe_u32 | 0xffe << 20).to_le_bytes();
    for (stream, tag) in [
        ("/BodyText/Section0", hwp5::record::tag::MEMO_LIST),
        ("/DocInfo", hwp5::record::tag::TRACK_CHANGE_AUTHOR),
    ] {
        for tail in [[&cut_short[..], &record(tag, &name)].concat(), vec![0; 3]] {
            let input = dir.join("cut.hwp");
            std::fs::copy(&hwp, &input).unwrap();
            append(&input, stream, &tail);
            eprintln!("case: {} more bytes in {stream}", tail.len());
            assert_unreadable(&input, &dir);
        }
    }
}

#[test]
fn refuses_genuine_memo_files() {
    let dir = workdir("genuine-memos");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for n in 1..=4 {
        for name in [format!("hwp5/memo{n}.hwp"), format!("hwpx/memo{n}.hwpx")] {
            let input = root.join(name);
            if fixture_skip::fixture_missing(&input) {
                continue;
            }
            assert_refused(&input, &dir, "memos");
        }
    }
}

#[test]
fn refuses_change_tracking_authors() {
    let dir = workdir("track-changes");
    let [hwpx, hwp] = inputs(&dir, "# 제목\n\n본문\n");

    let mut doc = hwp5::read_document(&hwp).unwrap().document;
    doc.header.id_extras.push(hwp_model::OpaqueRecord {
        tag: hwp5::record::tag::TRACK_CHANGE_AUTHOR,
        data: "Walrusson"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
        children: Vec::new(),
    });
    let tracked = dir.join("tracked.hwp");
    let options = hwp5::WriteOptions {
        preserve_linesegs: true,
        ..Default::default()
    };
    hwp5::write_document(&doc, &tracked, &options).unwrap();
    assert_refused(&tracked, &dir, "track_change_authors");

    rewrite_zip(
        &hwpx,
        |name, text| {
            if name != "Contents/header.xml" {
                return text;
            }
            assert_eq!(text.matches("</hh:head>").count(), 1);
            text.replace(
                "</hh:head>",
                r#"<hh:trackChangeAuthors itemCnt="1"><hh:trackChangeAuthor name="Walrusson"/></hh:trackChangeAuthors></hh:head>"#,
            )
        },
        &[],
    );
    assert_refused(&hwpx, &dir, "track_change_authors");
}

#[test]
fn refuses_document_history() {
    let dir = workdir("history");
    let [hwpx, hwp] = inputs(&dir, "# 제목\n\n본문\n");

    for storage in ["/DocHistory", "/dochistory"] {
        let input = dir.join("history.hwp");
        std::fs::copy(&hwp, &input).unwrap();
        let mut container = cfb::open_rw(&input).unwrap();
        container.create_storage(storage).unwrap();
        container
            .create_stream(format!("{storage}/VersionLog0"))
            .unwrap()
            .write_all(b"Walrusson")
            .unwrap();
        container.flush().unwrap();
        drop(container);
        eprintln!("case: {storage}");
        assert_refused(&input, &dir, "document_history");
    }

    // An element in the history namespace under another prefix or with a character reference in
    // the namespace, then a part known by its name.
    for (part, xml) in [
        (
            "Contents/log1.xml",
            r#"<x:log xmlns:x="http://www.hancom.co.kr/hwpml/2011/histor&#121;"/>"#,
        ),
        (
            "Contents/log0.xml",
            r#"<x:log xmlns:x="http://www.hancom.co.kr/hwpml/2011/history"/>"#,
        ),
        ("Contents/history0.xml", "<log/>"),
    ] {
        let input = dir.join("history.hwpx");
        std::fs::copy(&hwpx, &input).unwrap();
        rewrite_zip(&input, |_, text| text, &[(part, xml)]);
        assert_refused(&input, &dir, "document_history");
    }
}

#[test]
fn an_attached_file_named_history_is_not_document_history() {
    let dir = workdir("history-name");
    let [hwpx, _] = inputs(&dir, "# 제목\n\n본문\n");
    rewrite_zip(&hwpx, |_, text| text, &[("BinData/history.txt", "첨부")]);
    let output = dir.join("out.hwpx");
    let (run, report) = redact(&hwpx, &output, &["--metadata-only"]);
    ok(run, "redact --metadata-only");
    assert_eq!(report["metadata"]["refused_locations"], json!({}));
    assert!(output.exists());
}

/// Both modes refuse `input` with a next step and none of its text, and publish nothing.
fn assert_unreadable(input: &Path, dir: &Path) {
    for mode in ["--metadata", "--metadata-only"] {
        let output = dir.join(format!("unreadable.{}", ext(input)));
        let (run, _) = redact(input, &output, &[mode]);
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success() && !output.exists(), "{mode}");
        assert!(
            stderr.contains("한컴에서 사본을 다시 저장"),
            "{mode}: {stderr}"
        );
        assert!(!stderr.contains("Walrusson"), "{mode}: {stderr}");
    }
}

#[test]
fn redact_counts_reader_warnings_without_printing_their_text() {
    let dir = workdir("reader-warning-counts");
    let [hwpx, _] = inputs(&dir, "본문");
    rewrite_zip(
        &hwpx,
        |name, text| {
            if name == "Contents/header.xml" {
                text.replace(
                    "</hh:head>",
                    r#"<hh:numbering id="52341"/><hh:numbering id="52341"/></hh:head>"#,
                )
            } else {
                text
            }
        },
        &[],
    );
    let output = dir.join("out.hwpx");
    let (run, _) = redact(&hwpx, &output, &[]);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{stderr}");
    assert!(stderr.contains("입력 읽기 경고"), "{stderr}");
    assert!(stderr.contains("출력 읽기 경고"), "{stderr}");
    assert!(!stderr.contains("52341"), "{stderr}");
}

/// A part that cannot be fully read is refused.
#[test]
fn refuses_a_package_part_that_cannot_be_read() {
    let dir = workdir("bad-xml");
    let [hwpx, _] = inputs(&dir, "# 제목\n\n본문\n");
    // Deep enough to overflow the stack of a parser that recurses.
    let deep = "<a>".repeat(5000) + &"</a>".repeat(5000);
    for xml in [
        "<a>Walrusson</b>",
        r#"<!DOCTYPE a [<!ENTITY m "Walrusson">]><a/>"#,
        r#"<a><fieldBegin type="&m;"/>Walrusson</a>"#,
        "<hhs:entry>Walrusson</hhs:entry>",
        // Not one complete document.
        "<a><b/>Walrusson",
        "<a/><a>Walrusson</a>",
        "<a/>Walrusson",
        "<a/><![CDATA[Walrusson]]>",
        "<a/>&amp;",
        "<!--Walrusson-->",
        "<a/><?xml version=\"1.0\"?>",
        "<a/><?xml\nversion=\"1.0\"?>",
        // Content that is not resolved or not allowed.
        "<a>&m;Walrusson</a>",
        r#"<a b="&m;">Walrusson</a>"#,
        r#"<a b="<">Walrusson</a>"#,
        "<\0a\0>\0W\0a\0<\0/\0a\0>\0",
        &deep,
    ] {
        let input = dir.join("bad.hwpx");
        std::fs::copy(&hwpx, &input).unwrap();
        rewrite_zip(&input, |_, text| text, &[("Contents/extra.xml", xml)]);
        let start: String = xml.chars().take(60).collect();
        eprintln!("case: {}", start.escape_default());
        assert_unreadable(&input, &dir);
    }
}

#[test]
fn mcp_matches_the_cli_and_rejects_both_options() {
    use std::io::BufRead as _;
    let dir = workdir("mcp");
    for input in inputs(&dir, &format!("# 제목\n\n연락처 {BODY_PHONE}\n")) {
        let cli = dir.join(format!("cli.{}", ext(&input)));
        let (run, expected) = redact(&input, &cli, &["--metadata-only"]);
        ok(run, "redact --metadata-only");

        let output = dir.join(format!("mcp.{}", ext(&input)));
        let refused = dir.join(format!("mcp-both.{}", ext(&input)));
        let mut child = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .args(["mcp", "--root"])
            .arg(&*dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for message in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                "protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"hwp_redact","arguments":{
                "input": input, "output": output, "metadata_only": true}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"hwp_redact","arguments":{
                "input": input, "output": refused, "metadata": true, "metadata_only": true}}}),
        ] {
            writeln!(stdin, "{message}").unwrap();
        }
        stdin.flush().unwrap();
        let mut replies = BTreeMap::new();
        for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
            let reply: Value = serde_json::from_str(&line.unwrap()).unwrap();
            replies.insert(reply["id"].as_u64(), reply);
            if replies.contains_key(&Some(2)) && replies.contains_key(&Some(3)) {
                break;
            }
        }
        drop(stdin);
        let _ = child.wait();

        let reply = &replies[&Some(2)]["result"];
        assert_eq!(reply["isError"], false, "{reply}");
        let report: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_valid(&report);
        assert_eq!(report, expected);
        assert!(parts(&output) == parts(&cli), "MCP and CLI outputs differ");

        assert_eq!(replies[&Some(3)]["result"]["isError"], true);
        assert!(!refused.exists());
    }
}
