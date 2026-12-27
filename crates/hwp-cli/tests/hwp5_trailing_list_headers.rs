//! #913: a `.hwp` table may carry a list header after its declared cells. A cell header there is a
//! cell the row counts leave out; a caption header is a caption stored last. The caption bit of the
//! object-common attribute (bit 29) does not tell them apart: Hancom also sets it on uncaptioned
//! objects, and a caption without it is a defect `validate` has to report (rule A14).

#[path = "common/covered_row_input.rs"]
mod covered_row_input;
use covered_row_input::{ahwp, scratch};

use std::io::Write as _;
use std::path::Path;

use hwp_model::{Control, Document, Table};
use hwp5::record::{RecordNode, ScanMode, scan_stream, tag};
use hwp5::{WriteOptions, read_document, rewrite_document_with_report, write_document};
use serde_json::Value;

const CAPTION_BIT: u32 = 0x2000_0000;

/// Hancom-saved caption headers have 22 or 30 bytes.
const CAPTION_SIZES: [usize; 2] = [22, 30];

fn section0(path: &Path) -> Vec<RecordNode> {
    let mut container = hwp5::Hwp5Container::open(path).unwrap();
    let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
    scan_stream(&bytes, ScanMode::Strict).unwrap().roots
}

/// The control record of the first table below `nodes`.
fn table_node(nodes: &mut [RecordNode]) -> Option<&mut RecordNode> {
    nodes.iter_mut().find_map(|node| {
        if node.tag == tag::CTRL_HEADER && node.data.starts_with(b" lbt") {
            Some(node)
        } else {
            table_node(&mut node.children)
        }
    })
}

/// Writes a document with a paragraph and a table of one row and one cell, then adds the list
/// `header` with one paragraph after the cell and sets the caption bit to `bit`.
fn write_with_trailing_list(path: &Path, bit: bool, header: impl FnOnce(&[u8]) -> Vec<u8>) {
    let document = hwp_convert::from_markdown("Body.\n\n| A |\n|---|\n");
    write_document(&document, path, &WriteOptions::default()).unwrap();
    let container = hwp5::Hwp5Container::open(path).unwrap();
    let compressed = container.file_header().is_compressed();
    drop(container);
    let mut roots = section0(path);
    let table = table_node(&mut roots).expect("a table");
    let tags: Vec<u16> = table.children.iter().map(|child| child.tag).collect();
    assert_eq!(
        tags,
        [tag::TABLE, tag::LIST_HEADER, tag::PARA_HEADER],
        "fixture: one cell with one paragraph"
    );
    let attr = u32::from_le_bytes(table.data[4..8].try_into().unwrap()) & !CAPTION_BIT;
    let attr = if bit { attr | CAPTION_BIT } else { attr };
    table.data[4..8].copy_from_slice(&attr.to_le_bytes());
    let list = RecordNode {
        tag: tag::LIST_HEADER,
        data: header(&table.children[1].data),
        children: Vec::new(),
    };
    let paragraph = table.children[2].clone();
    table.children.extend([list, paragraph]);
    let raw = RecordNode::serialize_forest(&roots);
    let encoded = if compressed {
        hwp5::codec::compress(&raw)
    } else {
        raw
    };
    let mut cfb = cfb::open_rw(path).unwrap();
    cfb.create_stream("/BodyText/Section0")
        .unwrap()
        .write_all(&encoded)
        .unwrap();
    cfb.flush().unwrap();
}

/// A caption header of `size` bytes with one paragraph, below the table, `width` wide.
fn caption_header(size: usize, width: u32) -> Vec<u8> {
    let mut data = vec![0u8; size];
    data[0] = 1;
    data[8] = 3;
    data[12..16].copy_from_slice(&width.to_le_bytes());
    data
}

fn table(document: &Document) -> &Table {
    document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("a table")
}

fn validate(path: &Path) -> (bool, String) {
    let result = ahwp()
        .args(["validate", "--json"])
        .arg(path)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    (
        report["valid"].as_bool().unwrap(),
        report["errors"].to_string(),
    )
}

#[test]
fn a_stray_cell_is_reported_when_an_uncaptioned_table_has_the_caption_bit() {
    let dir = scratch("trailing-stray");
    let path = dir.join("stray.hwp");
    write_with_trailing_list(&path, true, |cell| {
        let mut stray = cell.to_vec();
        stray[10..12].copy_from_slice(&5u16.to_le_bytes());
        stray
    });
    let (valid, errors) = validate(&path);
    assert!(
        !valid && errors.contains("셀을 버립니다"),
        "the lost cell is reported: {errors}"
    );
    let document = read_document(&path).unwrap().document;
    assert_eq!(table(&document).cells.len(), 2);
    assert!(table(&document).caption.is_none());
}

#[test]
fn a_trailing_caption_without_the_caption_bit_is_still_reported() {
    for size in CAPTION_SIZES {
        let dir = scratch(&format!("caption-bit-{size}"));
        let path = dir.join("caption.hwp");
        write_with_trailing_list(&path, false, |_| caption_header(size, 8504));
        let (valid, errors) = validate(&path);
        assert!(
            !valid && errors.contains("bit 29"),
            "{size}-byte caption: the missing bit is reported: {errors}"
        );
        let document = read_document(&path).unwrap().document;
        assert_eq!(table(&document).cells.len(), 1, "{size}-byte caption");
        assert!(table(&document).caption.is_some(), "{size}-byte caption");
    }
}

/// The bytes that hold a cell's row span are the high half of a caption's width.
#[test]
fn a_rewrite_leaves_the_width_of_a_trailing_caption_alone() {
    for size in CAPTION_SIZES {
        let dir = scratch(&format!("caption-width-{size}"));
        let path = dir.join("caption.hwp");
        let output = dir.join("edited.hwp");
        let caption = caption_header(size, 131_072);
        write_with_trailing_list(&path, true, |_| caption.clone());
        let original = read_document(&path).unwrap().document;
        let mut edited = original.clone();
        edited.sections[0].paragraphs[0].para_shape.0 += 1;
        let report = rewrite_document_with_report(
            &path,
            &original,
            &edited,
            &output,
            &WriteOptions::default(),
        )
        .unwrap();
        let mut roots = section0(&output);
        let written = table_node(&mut roots).expect("a table");
        assert_eq!(written.children[3].data, caption, "{size}-byte caption");
        let warnings = report.into_legacy_warnings();
        assert!(
            !warnings.iter().any(|warning| warning.contains("행 병합")),
            "{size}-byte caption: no cell was repaired: {warnings:?}"
        );
    }
}
