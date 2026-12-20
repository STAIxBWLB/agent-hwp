//! #876: a two-column `.hwpx` written as `.hwp` keeps its columns, through `convert` and through
//! `paper build` with an `.hwpx` template.

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{ColumnDef, Control, Document};

#[path = "common/temp_path.rs"]
mod temp_path;

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn run(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn samples(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples")
        .join(name)
}

/// Every column definition of a document, in reading order.
fn column_defs(doc: &Document) -> Vec<ColumnDef> {
    doc.sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|para| &para.controls)
        .filter_map(|control| match control {
            Control::Generic(g) if g.ctrl_id == *b"cold" => g.column_def.clone(),
            _ => None,
        })
        .collect()
}

fn hwpx_template(dir: &Path) -> PathBuf {
    let template = dir.join("tpl.hwpx");
    run(ahwp()
        .arg("convert")
        .arg(samples("journal-template.hwp"))
        .arg("-o")
        .arg(&template));
    template
}

fn two_column(defs: &[ColumnDef]) -> Option<(u16, i32, u8, u8)> {
    defs.iter()
        .find(|def| def.count > 1)
        .map(|def| (def.count, def.gap, def.kind, def.direction))
}

/// AC1: `.hwpx` -> `.hwp` keeps count, gap, kind and direction (read back from the `.hwp`).
#[test]
fn hwpx_to_hwp_keeps_two_columns() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "convert");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let template = hwpx_template(dir);
    let source = two_column(&column_defs(
        &hwpx::read_structure(&template).unwrap().document,
    ));
    assert_eq!(source.map(|(count, gap, ..)| (count, gap)), Some((2, 2268)));
    let plain = dir.join("plain.hwp");
    run(ahwp().arg("convert").arg(&template).arg("-o").arg(&plain));
    let written = two_column(&column_defs(&hwp5::read_document(&plain).unwrap().document));
    assert_eq!(written, source, "the .hwp keeps the .hwpx columns");
}

/// AC6: `paper build` from the `.hwpx` template to `.hwp` gives a two-column paper.
#[test]
fn paper_build_from_an_hwpx_template_to_hwp_keeps_two_columns() {
    let scratch = temp_path::TempPath::new("hwp5-columns", "paper");
    std::fs::create_dir(&scratch).unwrap();
    let dir: &Path = &scratch;
    let template = hwpx_template(dir);
    let map = dir.join("map.json");
    run(ahwp()
        .args(["paper", "inspect"])
        .arg(&template)
        .arg("--json")
        .arg("-o")
        .arg(&map));
    let paper = dir.join("paper.hwp");
    run(ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&map)
        .arg("--from")
        .arg(samples("journal-manuscript.md"))
        .arg("-o")
        .arg(&paper));
    let written = two_column(&column_defs(&hwp5::read_document(&paper).unwrap().document));
    assert_eq!(
        written.map(|(count, gap, ..)| (count, gap)),
        Some((2, 2268)),
        "the built paper has two columns"
    );
}
