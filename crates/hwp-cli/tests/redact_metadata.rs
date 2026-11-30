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
    if format == "hwpx" {
        // The HWPX writer names itself when there is no author.
        fields.insert("author".into(), "hwp-cli".into());
    }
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

    let mut container = cfb::open_rw(&hwp).unwrap();
    container.create_storage("/DocHistory").unwrap();
    container
        .create_stream("/DocHistory/VersionLog0")
        .unwrap()
        .write_all(b"Walrusson")
        .unwrap();
    container.flush().unwrap();
    drop(container);
    assert_refused(&hwp, &dir, "document_history");

    // An element in the history namespace under another prefix, then a part known by its name.
    for (part, xml) in [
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

/// A part that cannot be parsed is refused with a next step and none of its text.
#[test]
fn refuses_a_package_part_that_is_not_xml() {
    let dir = workdir("bad-xml");
    let [hwpx, _] = inputs(&dir, "# 제목\n\n본문\n");
    rewrite_zip(
        &hwpx,
        |_, text| text,
        &[("Contents/extra.xml", "<a>Walrusson</b>")],
    );
    for mode in ["--metadata", "--metadata-only"] {
        let output = dir.join("out.hwpx");
        let (run, _) = redact(&hwpx, &output, &[mode]);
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
