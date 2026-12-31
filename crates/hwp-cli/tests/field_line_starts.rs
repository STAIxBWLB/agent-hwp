//! A saved `.hwp` line of a paragraph with closed fields starts at the same character as the line of
//! the same text without fields (#1009), in the body, in a table cell and in a column. The preview
//! of the reopened file ends every line inside the same three places.

#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, Document, HwpChar, Paragraph};
use serde_json::{Value, json};

/// Compose `spec` with the fonts in `dir` and read the result back.
fn compose(dir: &Path, file: &str, spec: &Value) -> Document {
    let input = dir.join(format!("{file}.json"));
    let output = dir.join(file);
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
    if file.ends_with(".hwp") {
        hwp5::read_document(&output).unwrap().document
    } else {
        hwpx::read_document(&output).unwrap().document
    }
}

/// The saved lines of every wrapping paragraph, each as the count of characters before the line.
fn line_starts(dir: &Path, name: &str, linked: bool) -> Vec<Vec<usize>> {
    let run = |text: String| {
        if linked {
            json!({"type": "hyperlink", "text": text, "url": "https://example.org/"})
        } else {
            json!({"type": "text", "text": text})
        }
    };
    // Two adjacent closed fields, then text that wraps after the last one.
    let para = json!({"type": "paragraph", "runs": [
        run("가".repeat(4)),
        run("나".repeat(90)),
        {"type": "text", "text": "다".repeat(150)}
    ]});
    // One short closed field, then text that wraps.
    let single = json!({"type": "paragraph", "runs": [
        run("가".repeat(4)),
        {"type": "text", "text": "다".repeat(150)}
    ]});
    let table: Value = json!({"type": "table", "columns": [{"width_mm": 60}],
        "rows": [{"cells": [{"blocks": [para]}]}]});
    let spec = json!({"version": "1.0", "sections": [
        {"blocks": [para, single, table, {"type": "columns", "count": 2, "gap_mm": 8}, para]}
    ]});
    let document = compose(dir, &format!("{name}.hwp"), &spec);
    let mut found = Vec::new();
    for paragraph in &document.sections[0].paragraphs {
        collect(paragraph, &mut found);
    }
    found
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
fn closed_fields_do_not_move_the_saved_line_starts() {
    let dir = temp_path::TempPath::new("ahwp-field-lines", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    let plain = line_starts(&dir, "plain", false);
    assert_eq!(
        plain.len(),
        4,
        "both body paragraphs and the cell and column paragraphs wrap"
    );
    assert!(
        plain.iter().all(|lines| lines.iter().any(|&at| at > 94)),
        "every paragraph also breaks after the last field: {plain:?}"
    );
    assert_eq!(line_starts(&dir, "linked", true), plain);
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

/// The synthetic face covers only "A", so no installed font decides a width.
#[test]
fn the_preview_ends_every_line_inside_its_container() {
    const FAMILY: &str = "HWP Layout Fixture";
    let mm = |value: f32| value * 72.0 / 25.4;
    let dir = temp_path::TempPath::new("ahwp-field-fit", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("fixture.ttf"), font::weight_font(FAMILY, 400)).unwrap();
    let mut fonts = hwp_render::FontStore::new_isolated();
    fonts.load_dir(&dir);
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
        let mut composed = compose(&dir, &format!("{name}.hwpx"), &spec);
        for face in composed.header.fonts.iter_mut().flatten() {
            face.name = FAMILY.into();
            face.default_name = None;
        }
        for paragraph in &mut composed.sections[0].paragraphs {
            clear_lines(paragraph);
        }
        // The lines that the writer saves, read back from the file.
        let mut measured = composed.clone();
        hwp_render::lineseg::synthesize_linesegs(
            &mut measured,
            &mut fonts,
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let output = dir.join(format!("{name}.hwp"));
        hwp5::write::write_document(&measured, &output, &Default::default()).unwrap();
        let saved = hwp5::read_document(&output).unwrap().document;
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
                &mut hwp_render::RenderIssueAccumulator::new(),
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
