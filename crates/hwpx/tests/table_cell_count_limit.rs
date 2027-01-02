//! #901: a table row holds at most u16::MAX cells. The reader must refuse a
//! row with 65,536 cells with a typed error (no panic, no wrapped count),
//! naming the section entry that holds it, and the writer must refuse the
//! same table from IR before writing a file. The refusal is checked in every
//! container the walk visits (body, table cell, table/picture/generic
//! caption, generic paragraph list), from JSON IR as well as from a native
//! Document, and the package-rewrite path shares the same pre-write check.
//! The write check covers tables held in the model only: a table inside a
//! verbatim `hwpx_raw_xml` capture in hand-written JSON IR is not counted.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

const HEADER_XML: &str = r##"<?xml version="1.0" encoding="UTF-8"?><hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head"/>"##;

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hwpx-cell-count-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// One row (rowAddr=0) holding `n` cells in a section0.xml package.
fn write_hwpx_with_row_cells(path: &PathBuf, n: usize) {
    let mut cells = String::new();
    for i in 0..n {
        let _ = write!(
            cells,
            r##"<hp:tc><hp:cellAddr colAddr="{}" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="1000"/><hp:subList><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>x</hp:t></hp:run></hp:p></hp:subList></hp:tc>"##,
            i % 65535
        );
    }
    let section = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:tbl id="1" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="NONE" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="0" noAdjust="0"><hp:inMargin left="0" right="0" top="0" bottom="0"/>{cells}</hp:tbl></hp:run></hp:p></hs:sec>"##
    );
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/hwp+zip").unwrap();
    zip.start_file("version.xml", deflated).unwrap();
    zip.write_all(br#"<version major="1" minor="4" micro="0" buildNumber="0"/>"#)
        .unwrap();
    zip.start_file("Contents/header.xml", deflated).unwrap();
    zip.write_all(HEADER_XML.as_bytes()).unwrap();
    zip.start_file("Contents/section0.xml", deflated).unwrap();
    zip.write_all(section.as_bytes()).unwrap();
    zip.finish().unwrap();
}

/// Writes a package whose `Contents/section0.xml` is the given section markup.
fn write_hwpx_with_section(path: &PathBuf, section: &str) {
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/hwp+zip").unwrap();
    zip.start_file("version.xml", deflated).unwrap();
    zip.write_all(br#"<version major="1" minor="4" micro="0" buildNumber="0"/>"#)
        .unwrap();
    zip.start_file("Contents/header.xml", deflated).unwrap();
    zip.write_all(HEADER_XML.as_bytes()).unwrap();
    zip.start_file("Contents/section0.xml", deflated).unwrap();
    zip.write_all(section.as_bytes()).unwrap();
    zip.finish().unwrap();
}

const SECTION_HEAD: &str = r##"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core">"##;
const PARA_OPEN: &str = r##"<hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0">"##;
const PARA_CLOSE: &str = "</hp:run></hp:p>";
const TBL_OPEN: &str = r##"<hp:tbl id="1" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="NONE" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="0" noAdjust="0"><hp:inMargin left="0" right="0" top="0" bottom="0"/>"##;
const TBL_CLOSE: &str = "</hp:tbl>";
const TC_OPEN: &str = r##"<hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="1000"/><hp:subList>"##;
const TC_CLOSE: &str = "</hp:subList></hp:tc>";

/// A 1x1 table whose only row holds `n` empty cells.
fn oversized_table_xml(n: usize) -> String {
    let mut cells = String::new();
    for i in 0..n {
        let _ = write!(
            cells,
            r##"<hp:tc><hp:cellAddr colAddr="{}" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="1000"/><hp:subList><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>x</hp:t></hp:run></hp:p></hp:subList></hp:tc>"##,
            i % 65535
        );
    }
    format!("{TBL_OPEN}{cells}{TBL_CLOSE}")
}

/// Asserts that reading `path` refuses with the typed overflow error naming
/// the section entry that holds the oversized table.
fn assert_nested_overflow(path: &std::path::Path) {
    let err = match hwpx::read_document(path) {
        Ok(_) => panic!("nested oversized table must be refused, not panic or wrap"),
        Err(err) => err,
    };
    match err {
        hwpx::HwpxError::TableRowCellCountOverflow {
            row,
            count,
            location,
        } => {
            assert_eq!(row, 0, "error must name the overflowing row");
            assert_eq!(count, 65_536, "error must name the offending count");
            assert_eq!(
                location, " (Contents/section0.xml)",
                "nested overflow must still name the section entry"
            );
        }
        other => panic!("expected TableRowCellCountOverflow, got: {other}"),
    }
}

fn find_table(doc: &hwp_model::Document) -> &hwp_model::Table {
    doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|c| match c {
            hwp_model::Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("table in first paragraph")
}

fn doc_with_row_cells(n: usize) -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("\n| cell |\n|---|\n| value |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            hwp_model::Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("table from Markdown");
    let template = table.cells[0].clone();
    table.rows = 1;
    table.cols = 1;
    table.cells = (0..n)
        .map(|i| {
            let mut cell = template.clone();
            cell.row = 0;
            cell.col = (i % 65535) as u16;
            cell
        })
        .collect();
    doc
}

// --- minimal synthetic containers ------------------------------------------------

fn empty_cell(row: u16, col: u16) -> hwp_model::Cell {
    hwp_model::Cell {
        origin: Default::default(),
        list_attr: 0,
        col,
        row,
        col_span: 1,
        row_span: 1,
        width: hwp_model::HwpUnit(1000),
        height: hwp_model::HwpUnit(1000),
        margins: [0; 4],
        border_fill: hwp_model::BorderFillId(0),
        header_tail: Vec::new(),
        paragraphs: Vec::new(),
    }
}

/// A 1x1 table whose only row holds `n` empty cells.
fn oversized_table(n: usize) -> hwp_model::Table {
    hwp_model::Table {
        common_data: Vec::new(),
        instance_id: None,
        placement: None,
        attr: 0,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: Vec::new(),
        border_fill: hwp_model::BorderFillId(0),
        table_tail: Vec::new(),
        cells: (0..n).map(|i| empty_cell(0, (i % 65535) as u16)).collect(),
        caption: None,
        extras: Vec::new(),
    }
}

fn caption_with(control: hwp_model::Control) -> hwp_model::Caption {
    hwp_model::Caption {
        side: hwp_model::CaptionSide::Top,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: vec![paragraph_with(control)],
    }
}

fn paragraph_with(control: hwp_model::Control) -> hwp_model::Paragraph {
    hwp_model::Paragraph {
        controls: vec![control],
        ..Default::default()
    }
}

fn generic_with(
    caption: Option<hwp_model::Caption>,
    lists: Vec<hwp_model::ParagraphList>,
) -> hwp_model::GenericControl {
    hwp_model::GenericControl {
        ctrl_id: *b"gso ",
        data: Vec::new(),
        paragraph_lists: lists,
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

fn doc_with_oversized_in(container: &str) -> hwp_model::Document {
    let table = oversized_table(65_536);
    let control = match container {
        "body" => hwp_model::Control::Table(table),
        "cell" => {
            let mut outer = oversized_table(1);
            outer.cells[0].paragraphs = vec![paragraph_with(hwp_model::Control::Table(table))];
            hwp_model::Control::Table(outer)
        }
        "table-caption" => {
            let mut outer = oversized_table(1);
            outer.caption = Some(caption_with(hwp_model::Control::Table(table)));
            hwp_model::Control::Table(outer)
        }
        "picture-caption" => hwp_model::Control::Picture(hwp_model::Picture {
            common_data: Vec::new(),
            instance_id: None,
            width: hwp_model::HwpUnit(1000),
            height: hwp_model::HwpUnit(1000),
            treat_as_char: true,
            z_order: 0,
            vert_offset: 0,
            horz_offset: 0,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: Some(caption_with(hwp_model::Control::Table(table))),
            bin_ref: hwp_model::BinRef::ItemRef(String::new()),
            extras: Vec::new(),
        }),
        "generic-caption" => hwp_model::Control::Generic(generic_with(
            Some(caption_with(hwp_model::Control::Table(table))),
            Vec::new(),
        )),
        "generic-list" => hwp_model::Control::Generic(generic_with(
            None,
            vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![paragraph_with(hwp_model::Control::Table(table))],
            }],
        )),
        other => panic!("unknown container {other}"),
    };
    hwp_model::Document {
        sections: vec![hwp_model::Section {
            paragraphs: vec![paragraph_with(control)],
            extras: Vec::new(),
        }],
        ..Default::default()
    }
}

// --- reader ----------------------------------------------------------------------

#[test]
fn read_refuses_65536_cells_in_one_row_with_typed_error() {
    let path = tmp("read-65536.hwpx");
    write_hwpx_with_row_cells(&path, 65_536);
    let err = match hwpx::read_document(&path) {
        Ok(_) => panic!("65,536 cells in one row must be refused, not panic or wrap"),
        Err(err) => err,
    };
    match err {
        hwpx::HwpxError::TableRowCellCountOverflow {
            row,
            count,
            location,
        } => {
            assert_eq!(row, 0, "error must name the overflowing row");
            assert_eq!(count, 65_536, "error must name the offending count");
            assert_eq!(
                location, " (Contents/section0.xml)",
                "error must name the section entry holding the table"
            );
        }
        other => panic!("expected TableRowCellCountOverflow, got: {other}"),
    }
    let _ = std::fs::remove_file(&path);
}

/// The oversized table sits in a cell of an outer table: the refusal must
/// still name the section entry, not an empty location.
#[test]
fn read_refuses_oversized_table_nested_in_a_cell() {
    let inner = oversized_table_xml(65_536);
    let section = format!(
        "{SECTION_HEAD}{PARA_OPEN}{TBL_OPEN}{TC_OPEN}{PARA_OPEN}{inner}{PARA_CLOSE}{TC_CLOSE}{TBL_CLOSE}{PARA_CLOSE}</hs:sec>"
    );
    let path = tmp("read-nested-cell.hwpx");
    write_hwpx_with_section(&path, &section);
    assert_nested_overflow(&path);
    let _ = std::fs::remove_file(&path);
}

/// The oversized table sits in a table caption: the refusal must still name
/// the section entry, not an empty location.
#[test]
fn read_refuses_oversized_table_nested_in_a_caption() {
    let inner = oversized_table_xml(65_536);
    let section = format!(
        "{SECTION_HEAD}{PARA_OPEN}{TBL_OPEN}<hp:caption side=\"TOP\" textDirection=\"HORIZONTAL\" width=\"1000\" lastWidth=\"1000\" gap=\"0\"><hp:subList>{PARA_OPEN}{inner}{PARA_CLOSE}</hp:subList></hp:caption>{TBL_CLOSE}{PARA_CLOSE}</hs:sec>"
    );
    let path = tmp("read-nested-caption.hwpx");
    write_hwpx_with_section(&path, &section);
    assert_nested_overflow(&path);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn read_accepts_65535_cells_in_one_row() {
    let path = tmp("read-65535.hwpx");
    write_hwpx_with_row_cells(&path, 65_535);
    let doc = hwpx::read_document(&path)
        .expect("65,535 cells in one row is the accepted neighbour")
        .document;
    assert_eq!(find_table(&doc).row_cell_counts, vec![u16::MAX]);
}

// --- writer ----------------------------------------------------------------------

#[test]
fn write_refuses_65536_cells_before_any_output() {
    let doc = doc_with_row_cells(65_536);
    let out = tmp("write-65536.hwpx");
    let _ = std::fs::remove_file(&out);
    let err = hwpx::write_document(&doc, &out)
        .expect_err("writer must refuse 65,536 cells in one row before writing");
    assert!(
        err.to_string().contains("65536"),
        "error must name the offending count, got: {err}"
    );
    assert!(
        err.to_string().contains("구역 0 문단"),
        "error must name the owning section and paragraph, got: {err}"
    );
    assert!(!out.exists(), "refused write must not publish any output");
}

#[test]
fn write_accepts_65535_cells_and_reads_back() {
    let doc = doc_with_row_cells(65_535);
    let out = tmp("write-65535.hwpx");
    hwpx::write_document(&doc, &out).expect("65,535 cells in one row must write");
    let back = hwpx::read_document(&out)
        .expect("written table must read back")
        .document;
    assert_eq!(find_table(&back).row_cell_counts, vec![u16::MAX]);
}

/// The write path reachable from JSON IR (hwp_convert::from_json) must hit the
/// same pre-write check, before any output is created.
#[test]
fn write_from_json_ir_refuses_65536_cells_before_any_output() {
    let doc = doc_with_oversized_in("body");
    let json = hwp_convert::to_json(&doc, false, false).expect("serialize IR to JSON");
    let from_json = hwp_convert::from_json(&json).expect("parse JSON IR back");
    let out = tmp("write-json-65536.hwpx");
    let _ = std::fs::remove_file(&out);
    let err = hwpx::write_document(&from_json, &out)
        .expect_err("writer must refuse a JSON-IR table with 65,536 cells in one row");
    assert!(
        err.to_string().contains("65536"),
        "error must name the offending count, got: {err}"
    );
    assert!(!out.exists(), "refused write must not publish any output");
}

/// One oversized table per container the write-side walk visits. Deleting any
/// one nested branch of the walk must fail one of these cases.
#[test]
fn write_refuses_oversized_table_in_every_container() {
    for container in [
        "body",
        "cell",
        "table-caption",
        "picture-caption",
        "generic-caption",
        "generic-list",
    ] {
        let doc = doc_with_oversized_in(container);
        let out = tmp(&format!("write-{container}.hwpx"));
        let _ = std::fs::remove_file(&out);
        let err = hwpx::write_document(&doc, &out)
            .expect_err("writer must refuse an oversized nested table");
        assert!(
            err.to_string().contains("65536"),
            "container {container}: error must name the offending count, got: {err}"
        );
        assert!(
            !out.exists(),
            "container {container}: refused write must not publish any output"
        );
    }
}

/// The package-rewrite path must run the same pre-write check, before opening
/// the package: an over-limit edited IR is refused with the typed error and no
/// output is published.
#[test]
fn rewrite_staged_refuses_65536_cells_before_any_output() {
    let src = tmp("rewrite-src.hwpx");
    write_hwpx_with_row_cells(&src, 1);
    let doc = doc_with_row_cells(65_536);
    let out = tmp("rewrite-65536.hwpx");
    let _ = std::fs::remove_file(&out);
    // No dirty sections: nothing is reserialized, so only the check at the top
    // of rewrite_document_staged can refuse this document.
    let dirty = hwpx::patch::DirtyEntries {
        sections: Some(Vec::new()),
        header: false,
        content_hpf: false,
    };
    let err = hwpx::patch::rewrite_document_staged(
        &src,
        &out,
        &doc,
        &dirty,
        &hwpx::PackageLimits::default(),
    )
    .expect_err("staged rewrite must refuse 65,536 cells in one row before writing");
    match err {
        hwpx::HwpxError::TableRowCellCountOverflow { row, count, .. } => {
            assert_eq!(row, 0, "error must name the overflowing row");
            assert_eq!(count, 65_536, "error must name the offending count");
        }
        other => panic!("expected TableRowCellCountOverflow, got: {other}"),
    }
    assert!(!out.exists(), "refused rewrite must not publish any output");
    let before = std::fs::read(&src).expect("source package must still be readable");
    let err = hwpx::patch::rewrite_document_staged(
        &src,
        &out,
        &doc,
        &dirty,
        &hwpx::PackageLimits::default(),
    )
    .expect_err("a second refused rewrite must refuse again");
    assert!(
        matches!(
            err,
            hwpx::HwpxError::TableRowCellCountOverflow {
                row: 0,
                count: 65_536,
                ..
            }
        ),
        "expected the typed overflow error on the retry, got: {err}"
    );
    assert_eq!(
        std::fs::read(&src).expect("source must be unchanged"),
        before,
        "refused rewrite must leave the input package byte-identical"
    );
    assert!(!out.exists(), "refused retry must not publish any output");
}

/// Cells with row >= table.rows are outside the declared grid: the reader does
/// not count them, and the writer must not refuse a table for them either.
#[test]
fn out_of_range_rows_read_and_write_agree() {
    let mut doc = hwp_convert::from_markdown("\n| cell |\n|---|\n| value |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            hwp_model::Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("table from Markdown");
    table.rows = 1;
    table.cols = 1;
    table.cells = (0..65_536)
        .map(|i| empty_cell(5, (i % 65535) as u16))
        .collect();
    let out = tmp("write-out-of-range-row.hwpx");
    let _ = std::fs::remove_file(&out);
    hwpx::write_document(&doc, &out).expect("cells past the declared grid must not refuse a write");
    let back = hwpx::read_document(&out)
        .expect("written table must read back")
        .document;
    assert_eq!(
        find_table(&back).row_cell_counts,
        vec![0u16],
        "out-of-range rows fill no row_cell_counts slot"
    );
}
