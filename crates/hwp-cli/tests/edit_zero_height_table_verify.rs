//! #895 and #916: verify zero-height tables against each writer's geometry.
//! Inspect the HWPX XML and HWP5 readback, with and without verification.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

fn ahwp() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command.env("LANG", "en_US.UTF-8");
    for key in ["LC_ALL", "LC_MESSAGES", "HWP_LANG"] {
        command.env_remove(key);
    }
    command
}

#[path = "common/temp_path.rs"]
mod temp_path;

fn scratch(name: &str) -> temp_path::TempPath {
    let dir = temp_path::TempPath::new("ahwp-895", name);
    std::fs::create_dir(&dir).unwrap();
    dir
}

fn section0(path: &Path) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

/// The first table's `hp:sz height`.
fn table_height(path: &Path) -> i64 {
    let xml = section0(path);
    let tail = &xml[xml.find("<hp:tbl ").expect("a table")..];
    let size = tail.find("<hp:sz ").unwrap();
    let at = size + tail[size..].find(" height=\"").unwrap() + " height=\"".len();
    let end = at + tail[at..].find('"').unwrap();
    tail[at..end].parse().unwrap()
}

/// `ahwp new --from` the markdown, then the first table's `hp:sz height` set to 0 and repacked.
fn zero_height(dir: &Path, markdown: &str, name: &str) -> PathBuf {
    let md = dir.join(format!("{name}.md"));
    std::fs::write(&md, markdown).unwrap();
    let fresh = dir.join(format!("{name}-fresh.hwpx"));
    let out = ahwp()
        .args(["new", "-o"])
        .arg(&fresh)
        .arg("--from")
        .arg(&md)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let dst = dir.join(format!("{name}-h0.hwpx"));
    let mut zin = zip::ZipArchive::new(std::fs::File::open(&fresh).unwrap()).unwrap();
    let mut zout = zip::ZipWriter::new(std::fs::File::create(&dst).unwrap());
    for i in 0..zin.len() {
        let mut entry = zin.by_index(i).unwrap();
        let entry_name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if entry_name == "Contents/section0.xml" {
            let xml = String::from_utf8(bytes).unwrap();
            let at = xml.find("<hp:tbl ").unwrap();
            let (head, tail) = xml.split_at(at);
            let size = tail.find("<hp:sz ").unwrap();
            let h = size + tail[size..].find(" height=\"").unwrap() + " height=\"".len();
            let end = h + tail[h..].find('"').unwrap();
            bytes = format!("{head}{}0{}", &tail[..h], &tail[end..]).into_bytes();
        }
        let options =
            zip::write::SimpleFileOptions::default().compression_method(entry.compression());
        zout.start_file(entry_name, options).unwrap();
        zout.write_all(&bytes).unwrap();
    }
    zout.finish().unwrap();
    assert_eq!(table_height(&dst), 0, "built the zero-height input");
    dst
}

/// The #895 reproduction table: a two-row `rowspan` cell beside two single cells.
const SPANNED: &str =
    "<table><tr><td rowspan=\"2\">A</td><td>B</td></tr><tr><td>c</td></tr></table>\n";
/// A plain 2x2 table, for the row and column operations a merged row refuses.
const PLAIN: &str = "| a | b |\n|---|---|\n| c | d |\n";

fn edit(input: &Path, output: &Path, op: &[&str], verify: bool) -> std::process::Output {
    let mut command = ahwp();
    command
        .arg("edit")
        .arg(input)
        .arg("-o")
        .arg(output)
        .args(op);
    if verify {
        command.arg("--verify");
    }
    command.output().unwrap()
}

fn hwp_size(path: &Path) -> (i32, i32) {
    let doc = hwp5::read_document(path).unwrap().document;
    let table = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    let placement = table.placement.as_ref().unwrap();
    let size = (placement.width, placement.height);
    assert_eq!(size, hwp5::write::table_grid_totals(table), "{path:?}");
    size
}

#[test]
fn table_shape_edits_of_a_zero_height_table_pass_verify() {
    let scratch_dir = scratch("ops");
    let dir: &Path = &scratch_dir;
    let spanned = zero_height(dir, SPANNED, "spanned");
    let plain = zero_height(dir, PLAIN, "plain");
    let cases: [(&Path, &[&str]); 8] = [
        (&plain, &["--replace", "a=>alpha"]),
        (&spanned, &["--split-cell", "0:0:0"]),
        // A vertical (0,0)-(1,0) merge in the 2x2 table: b and d stay single-row cells, so
        // every row keeps a measured height and the written total is positive.
        (&plain, &["--merge-cells", "0:0:0:1:0"]),
        (&plain, &["--merge-cells", "0:0:0:0:1"]),
        (&plain, &["--add-row", "0"]),
        (&plain, &["--add-col", "0"]),
        (&plain, &["--delete-row", "0:1"]),
        (&plain, &["--delete-col", "0:1"]),
    ];
    // Every operation runs before the verification assertion, so a failure lists all of them.
    let mut refused = Vec::new();
    for (index, (input, op)) in cases.into_iter().enumerate() {
        for ext in ["hwpx", "hwp"] {
            let verified = dir.join(format!("op{index}-verified.{ext}"));
            let out = edit(input, &verified, op, true);
            if !out.status.success() {
                refused.push(format!(
                    "{op:?} to .{ext}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
                continue;
            }
            let plain_out = dir.join(format!("op{index}-plain.{ext}"));
            let unverified = edit(input, &plain_out, op, false);
            assert!(unverified.status.success(), "{unverified:?}");
            if ext == "hwp" {
                assert_eq!(hwp_size(&verified), hwp_size(&plain_out), "{op:?}");
                continue;
            }
            let height = table_height(&verified);
            if op[0] == "--replace" {
                // The text-only HWPX patch preserves the source table XML.
                assert_eq!(height, 0);
            } else {
                assert!(height > 0, "{op:?}: the written height is the row total");
            }
            assert_eq!(
                height,
                table_height(&plain_out),
                "{op:?}: --verify writes the height the edit writes without it"
            );
        }
    }
    assert!(
        refused.is_empty(),
        "every table-shape edit passes --verify:\n{}",
        refused.join("\n")
    );
}
