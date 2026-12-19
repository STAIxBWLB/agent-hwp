//! #895: an HWPX table whose stored height (`hp:sz height`) is zero. The HWPX writer stores such a
//! table at the sum of its row heights; `edit --verify` must expect that value, so every
//! table-shape operation passes verification and writes the same height as without `--verify`.
//! `.hwpx` output only (see the note in the test). Inputs are built inside the test (no fixture file); assertions read package XML only.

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

#[test]
fn table_shape_edits_of_a_zero_height_table_pass_verify() {
    let scratch_dir = scratch("ops");
    let dir: &Path = &scratch_dir;
    let spanned = zero_height(dir, SPANNED, "spanned");
    let plain = zero_height(dir, PLAIN, "plain");
    let cases: [(&Path, &[&str]); 7] = [
        (&spanned, &["--split-cell", "0:0:0"]),
        // A merge that leaves a row with no starting cell (all cells span every row) is the
        // #877 shape; its height falls back to zero and #904 tracks what edit does with it.
        (&plain, &["--merge-cells", "0:0:0:1:0"]),
        (&plain, &["--merge-cells", "0:0:0:0:1"]),
        (&plain, &["--add-row", "0"]),
        (&plain, &["--add-col", "0"]),
        (&plain, &["--delete-row", "0:1"]),
        (&plain, &["--delete-col", "0:1"]),
    ];
    // Every operation and target runs before the verification assertion, so a failure lists all
    // of them.
    let mut refused = Vec::new();
    for (index, (input, op)) in cases.into_iter().enumerate() {
        // `.hwp` output is not covered here: the HWP5 writer replaces a placement whose width or
        // height is not positive with the grid totals for both, so a positive stored width is
        // lost and the comparison refuses that by design, for every edit of such a table
        // (`--replace` included). See the pull request body.
        {
            let ext = "hwpx";
            let verified = dir.join(format!("op{index}-verified.{ext}"));
            let out = edit(input, &verified, op, true);
            if !out.status.success() {
                refused.push(format!(
                    "{op:?} to .{ext}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
                continue;
            }
            if ext == "hwpx" {
                let plain_out = dir.join(format!("op{index}-plain.{ext}"));
                let unverified = edit(input, &plain_out, op, false);
                assert!(unverified.status.success(), "{unverified:?}");
                let height = table_height(&verified);
                assert!(height > 0, "{op:?}: the written height is the row total");
                assert_eq!(
                    height,
                    table_height(&plain_out),
                    "{op:?}: --verify writes the height the edit writes without it"
                );
            }
        }
    }
    assert!(
        refused.is_empty(),
        "every table-shape edit passes --verify:\n{}",
        refused.join("\n")
    );
}
