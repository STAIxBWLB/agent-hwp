//! #909: a style's `margin_left_mm`, `margin_right_mm`, `spacing_before_pt` and
//! `spacing_after_pt` reach the paragraph shape at twice the HWPUNIT value, because a paragraph
//! shape keeps HWP 5.0 storage units.
//!
//! The pins are the numbers the two native formats carry for 20 mm / 20 mm / 30 pt / 10 pt, taken
//! from the format rule rather than from a relation between two composed documents:
//!
//! - OWPML paragraph property `<hh:margin>`: 5669 / 5669 / 3000 / 1000 HWPUNIT.
//!   `crates/hwpx/src/write/header.rs` writes `IR / 2` there, and
//!   `crates/hwpx/src/read/header.rs` doubles the value back.
//! - HWP 5.0 `PARA_SHAPE`, and the IR both readers produce: 11338 / 11338 / 6000 / 2000.
//! - The drawn line: the page's 20 mm margin plus the style's 20 mm left margin, so the first
//!   glyph sits 40 mm from the paper edge, whatever font is installed.
//! - The paragraph box: with a background on the paragraph shape, layout paints one rectangle
//!   over the paragraph's text area, the page column less both style margins. It runs from 40 mm
//!   to 170 mm from the paper edge. Glyph positions alone cannot show `margin_right`, because a
//!   line only reaches its right edge by accident of the font's advance widths.
//!
//! The style has to take effect everywhere a block can live: the section body, a table cell, a
//! `based_on` child, and a header and a footer in every variant a spec can carry (default, odd,
//! even — a distinct first-page variant is not representable by both writers and is rejected by
//! validation).

#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{BorderFill, Control, Document, Paragraph};
use hwp_render::display::{DisplayList, Item};
use hwp_render::{FontStore, RenderIssueAccumulator};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use temp_path::TempPath;

/// `margin_left_mm` and `margin_right_mm` 20 mm.
const SIDES_IR: i32 = 11338;
/// `spacing_before_pt` 30 pt.
const BEFORE_IR: i32 = 6000;
/// `spacing_after_pt` 10 pt.
const AFTER_IR: i32 = 2000;

/// The same two margins in the OWPML paragraph property.
const SIDES_OWPML: &str =
    "<hc:left value=\"5669\" unit=\"HWPUNIT\"/><hc:right value=\"5669\" unit=\"HWPUNIT\"/>";
/// The same two spacings in the OWPML paragraph property.
const SPACING_OWPML: &str =
    "<hc:prev value=\"3000\" unit=\"HWPUNIT\"/><hc:next value=\"1000\" unit=\"HWPUNIT\"/>";

/// 40 mm in points: the 20 mm page margin plus the style's 20 mm left margin.
const FIRST_LINE_X_PT: f32 = 113.385_83;

/// 170 mm in points: the A4 page's 210 mm less the 20 mm page margin and the style's 20 mm right
/// margin, so the right edge of the styled paragraph's box.
const PARAGRAPH_BOX_RIGHT_PT: f32 = 481.889_77;

/// Where a styled paragraph is expected to live, and the text that identifies it.
const EXPECTED: [(&str, &str); 9] = [
    ("section", "본문 넓은 여백"),
    ("section", "상속 넓은 여백"),
    ("table cell", "셀 넓은 여백"),
    ("header.default", "머리말 기본"),
    ("header.even", "머리말 짝수"),
    ("header.odd", "머리말 홀수"),
    ("footer.default", "꼬리말 기본"),
    ("footer.even", "꼬리말 짝수"),
    ("footer.odd", "꼬리말 홀수"),
];

fn work(name: &str) -> TempPath {
    let dir = TempPath::new("hwp-cli-compose-margin-units", name);
    std::fs::create_dir_all(&*dir).unwrap();
    dir
}

fn paragraph(style: &str, text: &str) -> Value {
    let mut value = json!({
        "type": "paragraph",
        "runs": [{ "type": "text", "text": text }]
    });
    if !style.is_empty() {
        value["style"] = json!(style);
    }
    value
}

fn header_footer(default: &str, odd: &str, even: &str) -> Value {
    json!({
        "default": [paragraph("Wide", default)],
        "odd": [paragraph("Wide", odd)],
        "even": [paragraph("Wide", even)]
    })
}

fn spec() -> Value {
    json!({
        "version": "1.0",
        "styles": {
            "Wide": {
                "margin_left_mm": 20,
                "margin_right_mm": 20,
                "spacing_before_pt": 30,
                "spacing_after_pt": 10
            },
            "WideChild": {
                "based_on": "Wide",
                "italic": true
            }
        },
        "sections": [{
            "header": header_footer("머리말 기본", "머리말 홀수", "머리말 짝수"),
            "footer": header_footer("꼬리말 기본", "꼬리말 홀수", "꼬리말 짝수"),
            "blocks": [
                paragraph("Wide", "본문 넓은 여백"),
                paragraph("WideChild", "상속 넓은 여백"),
                {
                    "type": "table",
                    "columns": [{ "width_mm": 40 }, { "width_mm": 60 }],
                    "rows": [{
                        "height_mm": 10,
                        "cells": [
                            { "blocks": [paragraph("Wide", "셀 넓은 여백")] },
                            { "blocks": [paragraph("", "셀 그대로")] }
                        ]
                    }]
                }
            ]
        }]
    })
}

fn compose(dir: &Path, file: &str) -> PathBuf {
    let spec_path = dir.join("spec.json");
    std::fs::write(&spec_path, serde_json::to_vec(&spec()).unwrap()).unwrap();
    let output = dir.join(file);
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("compose")
        .arg(&spec_path)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "compose {file}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    output
}

/// A paragraph the style reaches, with the container it was found in.
struct Found {
    container: String,
    text: String,
    shape: u16,
}

fn walk(paragraph: &Paragraph, container: &str, found: &mut Vec<Found>) {
    let text = paragraph.plain_text();
    if !text.trim().is_empty() {
        found.push(Found {
            container: container.to_string(),
            text,
            shape: paragraph.para_shape.0,
        });
    }
    for control in &paragraph.controls {
        match control {
            Control::Table(table) => {
                for cell in &table.cells {
                    for child in &cell.paragraphs {
                        walk(child, "table cell", found);
                    }
                }
            }
            Control::Generic(generic) => {
                let container = match &generic.ctrl_id {
                    b"head" => "header",
                    b"foot" => "footer",
                    _ => continue,
                };
                // The control's payload starts with the apply flag: 0 both sides, 1 even, 2 odd.
                let apply = generic
                    .data
                    .get(..4)
                    .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
                    .unwrap_or_default();
                let variant = match apply {
                    0 => "default",
                    1 => "even",
                    2 => "odd",
                    _ => "other",
                };
                let container = format!("{container}.{variant}");
                for list in &generic.paragraph_lists {
                    for child in &list.paragraphs {
                        walk(child, &container, found);
                    }
                }
            }
            _ => {}
        }
    }
}

fn found(document: &Document) -> Vec<Found> {
    let mut found = Vec::new();
    for section in &document.sections {
        for paragraph in &section.paragraphs {
            walk(paragraph, "section", &mut found);
        }
    }
    found
}

/// The styled paragraph's shape in `document`, asserting it holds the doubled values.
fn assert_stored(document: &Document, format: &str) -> Vec<u16> {
    let found = found(document);
    let mut shapes = Vec::new();
    for (container, text) in EXPECTED {
        let entry = found
            .iter()
            .find(|entry| entry.text == text)
            .unwrap_or_else(|| {
                panic!(
                    "{format}: {container} paragraph {text:?} is missing; found {:?}",
                    found
                        .iter()
                        .map(|entry| (&entry.container, &entry.text))
                        .collect::<Vec<_>>()
                )
            });
        assert_eq!(entry.container, container, "{format}: {text:?} moved");
        let shape = document
            .header
            .para_shapes
            .get(usize::from(entry.shape))
            .unwrap_or_else(|| panic!("{format}: {text:?} names para shape {}", entry.shape));
        assert_eq!(
            (
                shape.margin_left,
                shape.margin_right,
                shape.spacing_top,
                shape.spacing_bottom
            ),
            (SIDES_IR, SIDES_IR, BEFORE_IR, AFTER_IR),
            "{format}: {container} paragraph {text:?} (para shape {}) is stored at half the \
             requested 20 mm / 20 mm / 30 pt / 10 pt",
            entry.shape
        );
        shapes.push(entry.shape);
    }
    shapes.sort_unstable();
    shapes.dedup();
    shapes
}

fn header_xml(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut entry = archive.by_name("Contents/header.xml").unwrap();
    let mut xml = String::new();
    entry.read_to_string(&mut xml).unwrap();
    xml
}

fn para_property(xml: &str, id: u16) -> &str {
    let marker = format!("<hh:paraPr id=\"{id}\"");
    let start = xml
        .find(&marker)
        .unwrap_or_else(|| panic!("no paraPr id={id} in the HWPX header"));
    let end = start + xml[start..].find("</hh:paraPr>").unwrap();
    &xml[start..end]
}

/// The baseline origin of the first item whose text starts with `text`.
fn drawn(list: &DisplayList, text: &str) -> Option<(f32, f32)> {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .find_map(|item| match item {
            Item::Glyphs { x, y, run } if run.text.trim_start().starts_with(text) => Some((*x, *y)),
            _ => None,
        })
}

/// Gives every paragraph shape a background, so layout paints each paragraph's box.
///
/// A paragraph background is the only display item whose extent is paragraph geometry alone:
/// `crates/hwp-render/src/layout.rs::draw_para_bg_slice` spans the column's text width less the
/// paragraph shape's left and right margins, and it reads neither the text nor the font.
fn paint_paragraph_boxes(document: &mut Document) {
    document.header.border_fills.push(BorderFill {
        bg_color: Some(0x0000_00FF),
        ..BorderFill::default()
    });
    let fill = u16::try_from(document.header.border_fills.len()).unwrap();
    for shape in &mut document.header.para_shapes {
        shape.border_fill_id = fill;
    }
}

/// The box of the paragraph whose line carries `baseline_y`, as (left edge, right edge) in points.
fn paragraph_box(list: &DisplayList, baseline_y: f32) -> Option<(f32, f32)> {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .find_map(|item| match item {
            Item::Rect { x, y, w, h, .. } if *y <= baseline_y && baseline_y <= *y + *h => {
                Some((*x, *x + *w))
            }
            _ => None,
        })
}

#[test]
fn both_native_formats_store_twice_the_hwpunit() {
    let dir = work("formats");

    let hwpx_path = compose(&dir, "styled.hwpx");
    let hwpx = hwpx::read_document(&hwpx_path).unwrap().document;
    let hwpx_shapes = assert_stored(&hwpx, "HWPX");

    let hwp_path = compose(&dir, "styled.hwp");
    let hwp = hwp5::read_document(&hwp_path).unwrap().document;
    assert_stored(&hwp, "HWP5");

    let xml = header_xml(&hwpx_path);
    for id in hwpx_shapes {
        let property = para_property(&xml, id);
        assert!(
            property.contains(SIDES_OWPML),
            "HWPX paraPr id={id} does not carry 5669 / 5669 HWPUNIT: {property}"
        );
        assert!(
            property.contains(SPACING_OWPML),
            "HWPX paraPr id={id} does not carry 3000 / 1000 HWPUNIT: {property}"
        );
    }
}

#[test]
fn styled_margin_moves_the_drawn_line() {
    let dir = work("layout");
    let path = compose(&dir, "styled.hwpx");
    let mut document = hwpx::read_document(&path).unwrap().document;
    paint_paragraph_boxes(&mut document);
    let list = hwp_render::layout::layout_document(
        &document,
        &mut FontStore::new(),
        &mut RenderIssueAccumulator::new(),
    );
    let (x, baseline_y) =
        drawn(&list, "본문").expect("the section body paragraph is not on any page");
    assert!(
        (x - FIRST_LINE_X_PT).abs() < 0.5,
        "the body paragraph starts at {x} pt, not at 40 mm ({FIRST_LINE_X_PT} pt): the 20 mm \
         page margin plus a 20 mm left margin"
    );
    assert_eq!(
        drawn(&list, "상속").map(|(x, _)| (x - FIRST_LINE_X_PT).abs() < 0.5),
        Some(true),
        "the based_on child does not inherit the left margin"
    );
    let (box_left, box_right) = paragraph_box(&list, baseline_y)
        .expect("no paragraph background rectangle encloses the body paragraph's baseline");
    let box_spans_both_margins = (box_left - FIRST_LINE_X_PT).abs() < 0.5
        && (box_right - PARAGRAPH_BOX_RIGHT_PT).abs() < 0.5;
    assert!(
        box_spans_both_margins,
        "the body paragraph box runs {box_left}..{box_right} pt, not 40 mm..170 mm \
         ({FIRST_LINE_X_PT}..{PARAGRAPH_BOX_RIGHT_PT} pt): the box is the page column less both of \
         the style's 20 mm margins, so its right edge is what shows whether layout read \
         margin_right"
    );
}
