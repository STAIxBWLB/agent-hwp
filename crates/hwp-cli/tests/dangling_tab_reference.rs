//! #906: a paragraph property that references a tab definition the file does not define has an
//! empty definition (no automatic tabs, no stops), as Hangul reads it.
//!
//! The two `convert_to_hwp` cases are the regression: before #906 the writer gave the referenced
//! id the legacy default at that position (attr 1 or 2). The other tests pin behavior that was
//! already correct.

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{Document, TabDef, TabItem};

#[path = "common/temp_path.rs"]
mod temp_path;
use temp_path::TempPath;

const HEADER: &str = "Contents/header.xml";

fn run(args: &[&dyn AsRef<std::ffi::OsStr>]) {
    let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args.iter().map(|arg| arg.as_ref()))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("ahwp-906", name);
    std::fs::create_dir(&dir).unwrap();
    dir
}

/// A `.hwpx` with no tab table in which every paragraph property references tab definition `id`.
fn probe(dir: &Path, id: u16) -> PathBuf {
    use std::io::Read as _;
    let path = dir.join(format!("probe-{id}.hwpx"));
    hwpx::write_document(&hwp_convert::from_markdown("Probe"), &path).unwrap();
    let mut header = String::new();
    zip::ZipArchive::new(std::fs::File::open(&path).unwrap())
        .unwrap()
        .by_name(HEADER)
        .unwrap()
        .read_to_string(&mut header)
        .unwrap();
    let end_tag = "</hh:tabProperties>";
    let start = header.find("<hh:tabProperties ").unwrap();
    let end = header.find(end_tag).unwrap() + end_tag.len();
    header.replace_range(start..end, "");
    assert!(header.contains("tabPrIDRef=\"0\""));
    let header = header.replace("tabPrIDRef=\"0\"", &format!("tabPrIDRef=\"{id}\""));
    hwpx::patch::replace_entry(&path, HEADER, header.as_bytes()).unwrap();
    let read = hwpx::read_document(&path).unwrap().document.header;
    assert!(read.tab_stops.is_empty() && read.tab_defs.is_empty());
    assert!(read.para_shapes.iter().all(|shape| shape.tab_def_id == id));
    path
}

fn custom_stop() -> TabDef {
    TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 30_000,
            kind: 1,
            fill: 2,
        }],
    }
}

/// A `.hwpx` whose paragraphs use a custom stop.
fn custom(dir: &Path) -> PathBuf {
    let path = dir.join("custom.hwpx");
    let mut doc = hwp_convert::from_markdown("Custom");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![custom_stop()];
    for shape in &mut doc.header.para_shapes {
        shape.tab_def_id = 0;
    }
    hwpx::write_document(&doc, &path).unwrap();
    path
}

fn read(path: &Path) -> Document {
    if path.extension().is_some_and(|extension| extension == "hwp") {
        hwp5::read_document(path).unwrap().document
    } else {
        hwpx::read_document(path).unwrap().document
    }
}

/// The definition the paragraph holding `text` resolves to.
fn definition(doc: &Document, text: &str) -> TabDef {
    let paragraph = doc
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .find(|paragraph| paragraph.plain_text().contains(text))
        .unwrap();
    let shape = &doc.header.para_shapes[usize::from(paragraph.para_shape.0)];
    doc.header.tab_stops[usize::from(shape.tab_def_id)].clone()
}

fn convert_to_hwp(id: u16) {
    let dir = workspace(&format!("convert-{id}"));
    let out = dir.join("out.hwp");
    run(&[&"convert", &probe(&dir, id), &"-o", &out]);
    let doc = read(&out);
    // Every paragraph property, not only the one the paragraph uses.
    for (index, shape) in doc.header.para_shapes.iter().enumerate() {
        assert_eq!(
            doc.header.tab_stops[usize::from(shape.tab_def_id)],
            TabDef::default(),
            "paragraph property {index} references id {}",
            shape.tab_def_id
        );
    }
    // Rule A10: the three legacy defaults stay in the table.
    assert!(hwp5::write::is_materialized_default_tab_defs(
        &doc.header.tab_defs,
        &doc.header.tab_stops
    ));
}

/// Regression.
#[test]
fn convert_to_hwp_gives_undefined_id_1_an_empty_definition() {
    convert_to_hwp(1);
}

/// Regression.
#[test]
fn convert_to_hwp_gives_undefined_id_2_an_empty_definition() {
    convert_to_hwp(2);
}

/// Pins current behavior.
#[test]
fn convert_to_hwpx_gives_an_undefined_id_an_empty_definition() {
    let dir = workspace("convert-hwpx");
    for id in [1, 2] {
        let out = dir.join(format!("out-{id}.hwpx"));
        run(&[&"convert", &probe(&dir, id), &"-o", &out]);
        assert_eq!(definition(&read(&out), "Probe"), TabDef::default(), "{id}");
    }
}

/// Pins current behavior: both input orders, both output formats.
#[test]
fn merge_gives_an_undefined_id_an_empty_definition() {
    let dir = workspace("merge");
    let custom = custom(&dir);
    for id in [1, 2] {
        let probe = probe(&dir, id);
        for (order, inputs) in [("first", [&probe, &custom]), ("last", [&custom, &probe])] {
            for extension in ["hwp", "hwpx"] {
                let case = format!("{id}-{order}.{extension}");
                let out = dir.join(&case);
                run(&[&"merge", inputs[0], inputs[1], &"-o", &out]);
                let doc = read(&out);
                assert_eq!(definition(&doc, "Probe"), TabDef::default(), "{case}");
                assert_eq!(definition(&doc, "Custom"), custom_stop(), "{case}");
            }
        }
    }
}

/// Pins current behavior: `edit --verify` accepts the `.hwp` it writes for such a file.
#[test]
fn edit_verify_accepts_an_undefined_id() {
    let dir = workspace("verify");
    for id in [1, 2] {
        let out = dir.join(format!("out-{id}.hwp"));
        run(&[
            &"edit",
            &probe(&dir, id),
            &"-o",
            &out,
            &"--set-meta",
            &"title=Probe",
            &"--verify",
        ]);
    }
}

/// Pins rule A10: a file with no tab table that references only id 0 keeps its references and
/// gets the three legacy defaults, and a defined id 1 or 2 keeps its own definition.
#[test]
fn defined_references_are_unchanged() {
    let dir = workspace("defined");
    let out = dir.join("zero.hwp");
    run(&[&"convert", &probe(&dir, 0), &"-o", &out]);
    let doc = read(&out);
    assert!(doc.header.para_shapes.iter().all(|s| s.tab_def_id == 0));
    let records: Vec<&[u8]> = doc.header.tab_defs.iter().map(|r| &r.data[..]).collect();
    assert_eq!(
        records,
        [
            [0, 0, 0, 0, 0, 0, 0, 0],
            [1, 0, 0, 0, 0, 0, 0, 0],
            [2, 0, 0, 0, 0, 0, 0, 0]
        ]
    );

    // from_markdown defines ids 0, 1 and 2 itself.
    for id in [1, 2] {
        let mut source = hwp_convert::from_markdown("Probe");
        for shape in &mut source.header.para_shapes {
            shape.tab_def_id = id;
        }
        let input = dir.join(format!("defined-{id}.hwpx"));
        hwpx::write_document(&source, &input).unwrap();
        let out = dir.join(format!("defined-{id}.hwp"));
        run(&[&"convert", &input, &"-o", &out]);
        let doc = read(&out);
        assert!(doc.header.para_shapes.iter().all(|s| s.tab_def_id == id));
        assert_eq!(definition(&doc, "Probe").attr, u32::from(id));
    }
}
