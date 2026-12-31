//! A saved `.hwp` line of a paragraph with closed fields starts at the same character as the line of
//! the same text without fields (#1009), in the body, in a table cell and in a column, and so does
//! the line of a body or cell paragraph with bookmarks. The preview of the reopened file ends every line inside
//! the same three places. The synthetic face covers only "A", so no installed font decides a width.

#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, Document, GenericControl, HwpChar, OpaqueRecord, Paragraph};
use hwp_render::{FontStore, RenderIssueAccumulator};
use serde_json::{Value, json};

const FAMILY: &str = "HWP Layout Fixture";
/// HWPTAG_CTRL_DATA, the record that holds a bookmark's name.
const CTRL_DATA_TAG: u16 = 0x057;

/// A new directory with the synthetic face, and a store that holds only that face.
fn fixture(prefix: &str) -> (temp_path::TempPath, FontStore) {
    let dir = temp_path::TempPath::new(prefix, "dir");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fixture.ttf"), font::weight_font(FAMILY, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_dir(&dir);
    (dir, fonts)
}

/// Compose `spec` and read the result back in the synthetic face, without its saved lines.
fn compose(dir: &Path, name: &str, spec: &Value) -> Document {
    let input = dir.join(format!("{name}.json"));
    let output = dir.join(format!("{name}.hwpx"));
    std::fs::write(&input, spec.to_string()).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("compose")
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .env("HWP_FONT_DIR", dir)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let mut document = hwpx::read_document(&output).unwrap().document;
    for face in document.header.fonts.iter_mut().flatten() {
        face.name = FAMILY.into();
        face.default_name = None;
    }
    for paragraph in &mut document.sections[0].paragraphs {
        clear_lines(paragraph);
    }
    document
}

/// `document` with the lines that the writer saves, read back from the file.
fn saved(dir: &Path, name: &str, document: &Document, fonts: &mut FontStore) -> Document {
    let mut measured = document.clone();
    hwp_render::lineseg::synthesize_linesegs(
        &mut measured,
        fonts,
        &mut RenderIssueAccumulator::new(),
    );
    let output = dir.join(format!("{name}.hwp"));
    hwp5::write::write_document(&measured, &output, &Default::default()).unwrap();
    hwp5::read_document(&output).unwrap().document
}

/// What stands in the text of [`line_starts`].
#[derive(Clone, Copy, PartialEq)]
enum With {
    Nothing,
    /// The first runs are closed hyperlinks.
    Links,
    /// A point bookmark stands after each of the first runs.
    Bookmarks,
}

/// Letters before the end of the last field, by paragraph: body, one short field, cell, column.
const FIELD_ENDS: [usize; 4] = [94, 4, 94, 94];

/// The saved lines of every wrapping paragraph, each as the count of characters before the line.
fn line_starts(dir: &Path, name: &str, with: With, fonts: &mut FontStore) -> Vec<Vec<usize>> {
    let run = |count: usize| {
        let text = "A".repeat(count);
        if with == With::Links {
            json!({"type": "hyperlink", "text": text, "url": "https://example.org/"})
        } else {
            json!({"type": "text", "text": text})
        }
    };
    let rest = json!({"type": "text", "text": "A".repeat(150)});
    // Two adjacent closed fields, then text that wraps after the last one.
    let para = json!({"type": "paragraph", "runs": [run(4), run(90), rest]});
    // One short closed field, then text that wraps.
    let single = json!({"type": "paragraph", "runs": [run(4), rest]});
    let table: Value = json!({"type": "table", "columns": [{"width_mm": 60}],
        "rows": [{"cells": [{"blocks": [para]}]}]});
    let spec = json!({"version": "1.0", "sections": [
        {"blocks": [para, single, table, {"type": "columns", "count": 2, "gap_mm": 8}, para]}
    ]});
    let mut document = compose(dir, name, &spec);
    if with == With::Bookmarks {
        let mut ends = FIELD_ENDS.into_iter();
        for paragraph in &mut document.sections[0].paragraphs {
            add_bookmarks(paragraph, &mut ends);
        }
        assert_eq!(ends.next(), None, "every paragraph has its bookmarks");
    }
    let mut found = Vec::new();
    let saved = saved(dir, name, &document, fonts);
    if with == With::Bookmarks {
        let mut names = Vec::new();
        for paragraph in &saved.sections[0].paragraphs {
            bookmark_names(paragraph, &mut names);
        }
        assert_eq!(
            names,
            ["first", "last"].repeat(FIELD_ENDS.len()),
            "the reopened file has every bookmark, in body, cell and column"
        );
    }
    for paragraph in &saved.sections[0].paragraphs {
        collect(paragraph, &mut found);
    }
    found
}

/// The names of the bookmarks that the text of `paragraph` anchors, in text order.
fn bookmark_names(paragraph: &Paragraph, names: &mut Vec<String>) {
    for c in &paragraph.chars {
        if let HwpChar::ExtCtrl {
            ctrl_id,
            ctrl_index: Some(index),
            ..
        } = c
            && ctrl_id == b"bokm"
        {
            names.extend(hwp_convert::bookmark_name(
                &paragraph.controls[*index as usize],
            ));
        }
    }
    for control in &paragraph.controls {
        if let Control::Table(table) = control {
            for inner in table.cells.iter().flat_map(|cell| &cell.paragraphs) {
                bookmark_names(inner, names);
            }
        }
    }
}

/// A bookmark after the fourth letter and at the next of `ends`, in each paragraph with text.
fn add_bookmarks(paragraph: &mut Paragraph, ends: &mut impl Iterator<Item = usize>) {
    for control in &mut paragraph.controls {
        if let Control::Table(table) = control {
            for inner in table.cells.iter_mut().flat_map(|cell| &mut cell.paragraphs) {
                add_bookmarks(inner, ends);
            }
        }
    }
    let Some(first) = paragraph
        .chars
        .iter()
        .position(|c| matches!(c, HwpChar::Text(_)))
    else {
        return;
    };
    let end = ends.next().expect("one end per paragraph");
    // The controls stand in the order of their anchors; the first anchor moves the end by one.
    for (at, name) in [(4, "first"), (end + 1, "last")] {
        paragraph.chars.insert(
            first + at,
            HwpChar::ExtCtrl {
                code: hwp_model::paragraph::ctrl_char::BOOKMARK,
                ctrl_id: *b"bokm",
                payload: b"mkob\0\0\0\0\0\0\0\0".to_vec(),
                ctrl_index: Some(paragraph.controls.len() as u32),
            },
        );
        paragraph.controls.push(Control::Generic(GenericControl {
            ctrl_id: *b"bokm",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            // Without its name record the writer drops the bookmark.
            raw_children: vec![OpaqueRecord {
                tag: CTRL_DATA_TAG,
                data: hwp_convert::make_bokm_ctrl_data(name),
                children: Vec::new(),
            }],
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
    }
}

fn collect(paragraph: &Paragraph, found: &mut Vec<Vec<usize>>) {
    if paragraph.line_segs.len() > 1 {
        let mut texts = Vec::new();
        let mut at = 0;
        for c in &paragraph.chars {
            if matches!(c, HwpChar::Text(_)) {
                texts.push(at);
            }
            at += c.wchar_width();
        }
        let before = |start: u32| texts.iter().filter(|&&text| text < start).count();
        found.push(
            paragraph
                .line_segs
                .iter()
                .map(|line| before(line.text_start))
                .collect(),
        );
    }
    for control in &paragraph.controls {
        if let Control::Table(table) = control {
            for inner in table.cells.iter().flat_map(|cell| &cell.paragraphs) {
                collect(inner, found);
            }
        }
    }
}

#[test]
fn closed_fields_and_bookmarks_do_not_move_the_saved_line_starts() {
    let (dir, mut fonts) = fixture("ahwp-field-lines");
    let plain = line_starts(&dir, "plain", With::Nothing, &mut fonts);
    assert_eq!(
        plain.len(),
        FIELD_ENDS.len(),
        "both body paragraphs and the cell and column paragraphs wrap"
    );
    for (lines, end) in plain.iter().zip(FIELD_ENDS) {
        assert!(
            lines.iter().any(|&at| at > end),
            "every paragraph also breaks after its last field, at {end}: {plain:?}"
        );
    }
    let linked = line_starts(&dir, "linked", With::Links, &mut fonts);
    assert_eq!(linked, plain);
    // A section with a bookmark is measured without its columns (#1038), so the last paragraph is left out.
    let marked = line_starts(&dir, "marked", With::Bookmarks, &mut fonts);
    assert_eq!(marked[..3], plain[..3]);
}

fn clear_lines(paragraph: &mut Paragraph) {
    paragraph.line_segs.clear();
    for control in &mut paragraph.controls {
        if let Control::Table(table) = control {
            for inner in table.cells.iter_mut().flat_map(|cell| &mut cell.paragraphs) {
                clear_lines(inner);
            }
        }
    }
}

#[test]
fn the_preview_ends_every_line_inside_its_container() {
    let mm = |value: f32| value * 72.0 / 25.4;
    let (dir, mut fonts) = fixture("ahwp-field-fit");
    let link = |count: usize| json!({"type": "hyperlink", "text": "A".repeat(count), "url": "https://example.org/"});
    let para = json!({"type": "paragraph", "runs": [
        link(4), link(140), {"type": "text", "text": "A".repeat(150)}
    ]});
    let table = json!({"type": "table", "columns": [{"width_mm": 60}],
        "rows": [{"cells": [{"blocks": [para]}]}]});
    let page = json!({"width_mm": 210, "height_mm": 297,
        "margin_left_mm": 25, "margin_right_mm": 25});
    // Name, spec and the left and right edges in mm that its lines must stay between.
    type Case<'a> = (&'a str, Value, &'a [(f32, f32)]);
    let cases: [Case; 3] = [
        (
            "body",
            json!({"page": page, "blocks": [para]}),
            &[(25.0, 185.0)],
        ),
        (
            "cell",
            json!({"page": page, "blocks": [table]}),
            &[(25.0, 85.0)],
        ),
        (
            "column",
            json!({"page": page, "columns": {"count": 2, "gap_mm": 8}, "blocks": [para]}),
            &[(25.0, 101.0), (109.0, 185.0)],
        ),
    ];
    for (name, section, places) in cases {
        let spec = json!({"version": "1.0", "sections": [section]});
        let composed = compose(&dir, name, &spec);
        let saved = saved(&dir, name, &composed, &mut fonts);
        let mut lines = Vec::new();
        for paragraph in &saved.sections[0].paragraphs {
            collect(paragraph, &mut lines);
        }
        assert_eq!(lines.len(), 1, "{name}: the file keeps the wrapped lines");
        for (file, document) in [("hwp", saved), ("hwpx", composed)] {
            let file = format!("{name}.{file}");
            let display = hwp_render::layout::layout_document(
                &document,
                &mut fonts,
                &mut RenderIssueAccumulator::new(),
            );
            let mut drawn = 0;
            for item in display.pages.iter().flat_map(|page| &page.items) {
                let hwp_render::display::Item::Glyphs { x, run, .. } = item else {
                    continue;
                };
                drawn += run.text.chars().filter(|&c| c == 'A').count();
                let end = x + run.width_pt;
                assert!(
                    places
                        .iter()
                        .any(|&(left, right)| *x >= mm(left) - 0.1 && end <= mm(right) + 0.1),
                    "{file}: {} letters from {x} to {end} pt leave {places:?} mm",
                    run.text.len()
                );
            }
            assert_eq!(drawn, 294, "{file}: every letter is drawn");
        }
    }
}
