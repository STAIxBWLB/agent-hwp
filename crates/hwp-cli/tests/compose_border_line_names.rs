//! Hangul's HWPX edge names differ from the HWP5 stroke names (#892).

#[path = "common/nested_tables.rs"]
mod nested_tables;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, Paragraph, Table};
use std::{fs, path::Path, process::Command};
use temp_path::TempPath;

const HEADER: &str = "Contents/header.xml";
const SPEC: &str = r#"
version: "1.0"
sections:
  - blocks:
      - type: table
        columns: [{width_mm: 60}]
        cell_defaults:
          borders:
            left: {style: dashed, width_mm: 0.4}
            right: {style: dotted, width_mm: 0.4}
            top: {style: dotted, width_mm: 0.4}
            bottom: {style: dotted, width_mm: 0.4}
        rows:
          - header: true
            cells:
              - blocks: [{type: paragraph, runs: [{type: text, text: "Dashed left"}]}]
          - cells:
              - blocks: [{type: paragraph, runs: [{type: text, text: "Dotted right"}]}]
"#;

fn header(file: &Path) -> String {
    hwpx::HwpxPackage::open(file)
        .unwrap()
        .read_entry_string(HEADER)
        .unwrap()
}

fn table(paragraphs: &[Paragraph]) -> &Table {
    paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("missing table")
}

fn assert_codes(doc: &Document, t: &Table) {
    assert!(!t.cells.is_empty());
    for cell in &t.cells {
        let fill = &doc.header.border_fills[usize::from(cell.border_fill.0) - 1];
        assert_eq!(fill.sides.each_ref().map(|s| s.line_type), [2, 3, 3, 3]);
    }
}

#[test]
fn compose_and_hwp5_conversion_write_hangul_edge_names() {
    let dir = TempPath::new("edge", "compose");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("edges.yaml"), SPEC).unwrap();
    for file in ["edges.hwp", "edges.hwpx"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&dir)
            .args(["compose", "edges.yaml", "-o", file])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let doc = hwp5::read_document(&dir.join("edges.hwp"))
        .unwrap()
        .document;
    let t = table(&doc.sections[0].paragraphs);
    assert!(t.cells[0].is_header() && !t.cells[1].is_header());
    assert_codes(&doc, t);
    hwpx::write_document(&doc, &dir.join("converted.hwpx")).unwrap();
    for file in ["edges.hwpx", "converted.hwpx"] {
        let file = dir.join(file);
        let xml = header(&file);
        let reread = hwpx::read_document(&file).unwrap().document;
        let t = table(&reread.sections[0].paragraphs);
        assert!(t.cells[0].is_header() && !t.cells[1].is_header());
        for cell in &t.cells {
            let id = cell.border_fill.0;
            let fill = xml
                .split_once(&format!(r#"<hh:borderFill id="{id}""#))
                .unwrap()
                .1
                .split_once("</hh:borderFill>")
                .unwrap()
                .0;
            for (edge, name) in [
                ("left", "DOT"),
                ("right", "DASH"),
                ("top", "DASH"),
                ("bottom", "DASH"),
            ] {
                assert!(
                    fill.contains(&format!(r#"<hh:{edge}Border type="{name}" width="0.4 mm""#)),
                    "{file:?} {edge} must be {name}: {fill}"
                );
            }
        }
        assert_codes(&reread, t);
    }
}

#[test]
fn hangul_names_survive_nested_cells_and_both_conversions() {
    let dir = TempPath::new("edge", "nested");
    fs::create_dir_all(&dir).unwrap();
    let flat = dir.join("flat.hwpx");
    let source = dir.join("nested.hwpx");
    hwpx::write_document(
        &hwp_convert::from_markdown(nested_tables::TABLE_MARKDOWN),
        &flat,
    )
    .unwrap();
    nested_tables::write_nested_tables(&flat, 2, &source);

    // Seed the input independently of the mapping under test. A symmetric
    // reader/writer error would otherwise survive a round trip unnoticed.
    let mut xml = header(&source);
    for edge in ["left", "right", "top", "bottom"] {
        let name = if edge == "left" { "DOT" } else { "DASH" };
        let pattern = regex::Regex::new(&format!(r#"<hh:{edge}Border type="[^"]+""#)).unwrap();
        xml = pattern
            .replace_all(&xml, format!(r#"<hh:{edge}Border type="{name}""#))
            .into_owned();
    }
    hwpx::patch::replace_entry(&source, HEADER, xml.as_bytes()).unwrap();
    let doc = hwpx::read_document(&source).unwrap().document;
    let converted = dir.join("converted.hwp");
    hwp5::write::write_document(&doc, &converted, &Default::default()).unwrap();
    let hwp = hwp5::read_document(&converted).unwrap().document;
    let names = regex::Regex::new(r#"<hh:(left|right|top|bottom)Border type="[^"]+""#).unwrap();
    let edges = |s: &str| {
        names
            .find_iter(s)
            .map(|m| m.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    for (file, model) in [("rewritten.hwpx", &doc), ("roundtrip.hwpx", &hwp)] {
        let outer = table(&model.sections[0].paragraphs);
        assert_codes(model, outer);
        assert_codes(model, table(&outer.cells[0].paragraphs));
        let output = dir.join(file);
        hwpx::write_document(model, &output).unwrap();
        assert_eq!(edges(&header(&output)), edges(&xml));
    }
}

#[test]
fn border_fill_edges_preserve_other_header_properties() {
    let xml = r#"<hh:head>
        <hh:charPr id="0"><hh:underline type="BOTTOM" shape="DASH"/></hh:charPr>
        <hh:tabPr id="0">
          <hh:tabItem pos="1000" type="LEFT" leader="DOT"/>
          <hh:tabItem pos="2000" type="LEFT" leader="DASH"/>
        </hh:tabPr>
        <hh:borderFill id="1">
          <hh:leftBorder type="DASH"/><hh:rightBorder type="DOT"/>
          <hh:topBorder type="DASH_DOT"/><hh:bottomBorder type="DOUBLE_SLIM"/>
          <hh:diagonal type="DASH"/>
        </hh:borderFill></hh:head>"#;
    let (doc, _) = hwpx::read::header::parse_header(xml).unwrap();
    let fill = &doc.border_fills[0];
    assert_eq!(fill.sides.each_ref().map(|s| s.line_type), [3, 2, 4, 8]);
    assert_eq!(fill.diagonal.line_type, 2);
    assert_eq!(doc.char_shapes[0].underline_shape, 2);
    // Check stable leader names on the wire. The separate tab measurement
    // in #896 supersedes the old internal fill codes for these names.
    let stops = &doc.tab_stops[0].items;
    assert_eq!(stops.len(), 2);
    assert_ne!(stops[0].fill, stops[1].fill);
    let written = hwpx::write::header::write_header(&doc, 1, &mut Default::default());
    assert!(written.contains(r#"<hh:diagonal type="DASH""#));
    assert!(written.contains(r#"<hh:underline type="BOTTOM" shape="DASH""#));
    assert!(written.contains(r#"pos="1000" type="LEFT" leader="DOT" unit="HWPUNIT""#));
    assert!(written.contains(r#"pos="2000" type="LEFT" leader="DASH" unit="HWPUNIT""#));
}
