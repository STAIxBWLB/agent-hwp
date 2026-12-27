//! Inputs that hold a table with a row in which no cell starts (#877, #904), shared by
//! `hwpx_covered_row.rs` and `hwpx_covered_row_guard.rs`.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

#[path = "temp_path.rs"]
mod temp_path;

/// (rowCnt, rows with a starting cell, `<hp:tr>` count, (row, rowSpan) per cell, cell count).
pub struct Shape {
    pub row_cnt: u32,
    pub owned_rows: usize,
    pub tr: usize,
    pub spans: Vec<(u32, u32)>,
    pub cells: usize,
}

pub fn ahwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.env("LANG", "en_US.UTF-8");
    for key in ["LC_ALL", "LC_MESSAGES", "HWP_LANG"] {
        command.env_remove(key);
    }
    command
}

/// A fresh directory for one test, created exclusively (`create_dir` fails if it already exists)
/// and removed when the test passes.
pub fn scratch(name: &str) -> temp_path::TempPath {
    let dir = temp_path::TempPath::new("ahwp-877", name);
    std::fs::create_dir(&dir).unwrap();
    dir
}

/// Writes `markdown` and runs `ahwp new -o <out> --from <md>`.
pub fn new_from(dir: &Path, markdown: &str, out: &str) -> PathBuf {
    let md = dir.join("in.md");
    std::fs::write(&md, markdown).unwrap();
    let path = dir.join(out);
    let status = ahwp()
        .args(["new", "-o"])
        .arg(&path)
        .arg("--from")
        .arg(&md)
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");
    path
}

pub fn section0(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

pub fn attr_values(xml: &str, attr: &str) -> Vec<u32> {
    let needle = format!(" {attr}=\"");
    xml.match_indices(&needle)
        .map(|(i, _)| {
            let rest = &xml[i + needle.len()..];
            rest[..rest.find('"').unwrap()].parse().unwrap()
        })
        .collect()
}

pub fn shape(xml: &str) -> Shape {
    let rows = attr_values(xml, "rowAddr");
    let spans = attr_values(xml, "rowSpan");
    let mut owned = rows.clone();
    owned.sort_unstable();
    owned.dedup();
    Shape {
        row_cnt: attr_values(xml, "rowCnt")[0],
        owned_rows: owned.len(),
        tr: xml.matches("<hp:tr>").count(),
        spans: rows.iter().copied().zip(spans).collect(),
        cells: xml.matches("<hp:tc ").count(),
    }
}

/// Rewrites `Contents/section0.xml` of `src` into `dst` through `edit`, keeping entry order.
pub fn rewrite_section(src: &Path, dst: &Path, edit: impl Fn(&str) -> String) {
    let mut zin = zip::ZipArchive::new(std::fs::File::open(src).unwrap()).unwrap();
    let mut zout = zip::ZipWriter::new(std::fs::File::create(dst).unwrap());
    for i in 0..zin.len() {
        let mut entry = zin.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "Contents/section0.xml" {
            bytes = edit(std::str::from_utf8(&bytes).unwrap()).into_bytes();
        }
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        zout.start_file(name, options).unwrap();
        zout.write_all(&bytes).unwrap();
    }
    zout.finish().unwrap();
}

/// Replaces the first `count` occurrences of `from` in `text` (all when `count` is `usize::MAX`).
pub fn replace_n(text: &str, from: &str, to: &str, count: usize) -> String {
    text.replacen(from, to, count)
}

/// The pre-#877 covered-middle-row shape (what 2.7.0 wrote for `gap.md`): `rowCnt="3"`, the first
/// row's cells `rowSpan="2"`, the last row at `rowAddr="2"`.
/// With `author`, the file also carries a custom author (set before the section is rewritten, so
/// the section keeps the old shape).
pub fn old_gap(dir: &Path, author: bool) -> PathBuf {
    old_gap_with(dir, author, "c")
}

/// [`old_gap`] with `last` as the text of the last row's first cell.
pub fn old_gap_with(dir: &Path, author: bool, last: &str) -> PathBuf {
    let mut fresh = new_from(
        dir,
        &format!(
            "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr><tr><td>{last}</td><td>d</td></tr></table>\n"
        ),
        "fresh-gap.hwpx",
    );
    if author {
        let authored = dir.join("fresh-gap-author.hwpx");
        let status = ahwp()
            .arg("edit")
            .arg(&fresh)
            .arg("-o")
            .arg(&authored)
            .args(["--set-meta", "author=Probe"])
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
        fresh = authored;
    }
    let old = dir.join("old-gap.hwpx");
    rewrite_section(&fresh, &old, |xml| {
        // 2.7.0 took the height from the last row alone, the only one with single-row cells.
        let height =
            |value: &str| format!(r#"<hp:sz width="42520" widthRelTo="ABSOLUTE" height="{value}""#);
        assert!(
            xml.contains(&height("5100")),
            "the height of the native form"
        );
        replace_n(
            &xml.replace(&height("5100"), &height("1700"))
                .replace("rowCnt=\"2\"", "rowCnt=\"3\"")
                .replace("rowAddr=\"1\"", "rowAddr=\"2\""),
            "rowSpan=\"1\"",
            "rowSpan=\"2\"",
            2,
        )
    });
    assert_eq!(
        shape(&section0(&old)).row_cnt,
        3,
        "built the pre-collapse shape"
    );
    old
}

/// [`old_gap`] with `=SUM(A3,B3)` in the last row's first cell: a covered-row `.hwpx` whose table
/// holds a formula field.
pub fn gap_formula(dir: &Path) -> PathBuf {
    let gap = old_gap_with(dir, false, "FMLCELL");
    let src = dir.join("gap-formula.hwpx");
    rewrite_section(&gap, &src, |xml| {
        xml.replacen(
            r#"<hp:t xml:space="preserve">FMLCELL</hp:t>"#,
            r#"<hp:ctrl><hp:fieldBegin id="7" type="FORMULA" name="" editable="1" dirty="0" zorder="-1" fieldid="7" metaTag=""><hp:parameters cnt="1" name=""><hp:stringParam name="Command">=SUM(A3,B3)</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t xml:space="preserve">FMLCELL</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="7" fieldid="7"/></hp:ctrl>"#,
            1,
        )
    });
    assert!(
        section0(&src).contains("type=\"FORMULA\""),
        "built the input"
    );
    src
}

pub fn mcp_call(root: &Path, name: &str, arguments: Value) -> Value {
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":name,"arguments":arguments}});
    let mut child = ahwp()
        .arg("mcp")
        .arg("--root")
        .arg(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    serde_json::to_writer(&mut stdin, &request).unwrap();
    writeln!(stdin).unwrap();
    drop(stdin);
    let response = child.wait_with_output().unwrap();
    serde_json::from_slice(&response.stdout).unwrap()
}

pub fn template_reference(dir: &Path, mode: &str) -> (PathBuf, PathBuf) {
    let reference = old_gap_with(dir, false, "{{기관명}}");
    std::fs::rename(&reference, dir.join("reference.hwpx")).unwrap();
    let template = dir.join(format!("{mode}.json"));
    let source = if mode == "reference_hwpx" {
        json!({"mode":"reference_hwpx","path":"reference.hwpx","bindings":[{
            "region":"institution_region","variable":"institution","target":"placeholder","name":"기관명"}]})
    } else {
        json!({"mode":"reference_regenerate","path":"reference.hwpx","strict_unsupported_objects":true,
            "document":{"version":"1.0","sections":[{"blocks":[{"type":"paragraph","runs":[{
                "type":"text","text":{"node":"value","pointer":"/values/institution","as":"text"}}]}]}]}})
    };
    let spec = json!({"version":"1.0","variables":{"institution":{"type":"string","required":true}},"source":source});
    std::fs::write(&template, serde_json::to_vec(&spec).unwrap()).unwrap();
    let data = dir.join("data.json");
    std::fs::write(
        &data,
        r#"{"version":"1.0","values":{"institution":"Probe"}}"#,
    )
    .unwrap();
    (template, data)
}
