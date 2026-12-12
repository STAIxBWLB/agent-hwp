//! `ahwp validate` rejects captioned HWP5 objects missing either Hancom-required flag.

use std::path::Path;
use std::process::{Command, Output};

use hwp_model::{Caption, CaptionDirection, CaptionSide, Control, HwpChar, Paragraph};
use hwp5::record::{RecordNode, ScanMode, scan_stream, tag};

#[path = "common/temp_path.rs"]
mod temp_path;

const CAPTION_OBJECT_BIT: u32 = 0x2000_0000;

fn captioned_table() -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("| Field | Value |\n| --- | --- |\n| alpha | one |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("markdown table");
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![Paragraph {
            chars: "Table caption".chars().map(HwpChar::Text).collect(),
            ..Paragraph::default()
        }],
    });
    doc
}

fn table_control_mut(nodes: &mut [RecordNode]) -> Option<&mut RecordNode> {
    for node in nodes {
        if node.tag == tag::CTRL_HEADER && node.data.starts_with(b" lbt") {
            return Some(node);
        }
        if let Some(table) = table_control_mut(&mut node.children) {
            return Some(table);
        }
    }
    None
}

fn write_fixture(label: &str, missing: Option<&str>) -> temp_path::TempPath {
    let path = temp_path::TempPath::new("ahwp-validate-caption-flags", label);
    hwp5::write_document(&captioned_table(), &path, &hwp5::WriteOptions::default()).unwrap();
    if let Some(missing) = missing {
        let mut container = hwp5::Hwp5Container::open(&path).unwrap();
        let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
        let mut roots = scan_stream(&bytes, ScanMode::Strict).unwrap().roots;
        let table = table_control_mut(&mut roots).expect("serialized table control");
        match missing {
            "bit 29" => {
                let attr = u32::from_le_bytes(table.data[4..8].try_into().unwrap());
                table.data[4..8].copy_from_slice(&(attr & !CAPTION_OBJECT_BIT).to_le_bytes());
            }
            "bit 31" => {
                let caption_index = table
                    .children
                    .iter()
                    .position(|node| node.tag == tag::LIST_HEADER)
                    .expect("caption list header");
                let paragraph = table.children[caption_index + 1..]
                    .iter_mut()
                    .find(|node| node.tag == tag::PARA_HEADER)
                    .expect("caption paragraph header");
                let nchars = u32::from_le_bytes(paragraph.data[0..4].try_into().unwrap());
                paragraph.data[0..4].copy_from_slice(&(nchars & 0x7fff_ffff).to_le_bytes());
            }
            _ => unreachable!("test only mutates a required caption flag"),
        }
        let serialized = RecordNode::serialize_forest(&roots);
        hwp5::container::replace_stream(
            &path,
            "/BodyText/Section0",
            &hwp5::codec::compress(&serialized),
        )
        .unwrap();
    }
    path
}

fn validate(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("validate")
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn validate_reports_missing_caption_object_bit_29() {
    let path = write_fixture("missing-object-bit", Some("bit 29"));
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(report.contains("bit 29"), "{report}");
}

#[test]
fn validate_reports_missing_final_caption_paragraph_bit_31() {
    let path = write_fixture("missing-caption-paragraph-bit", Some("bit 31"));
    let output = validate(&path);
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{report}");
    assert!(report.contains("bit 31"), "{report}");
}

#[test]
fn validate_accepts_captioned_hwp5_written_by_the_current_writer() {
    let path = write_fixture("valid-caption-flags", None);
    let output = validate(&path);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
