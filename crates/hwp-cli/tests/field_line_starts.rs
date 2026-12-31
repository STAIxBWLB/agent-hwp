//! A saved `.hwp` line of a paragraph with closed fields starts at the same character as the line of
//! the same text without fields (#1009), in the body, in a table cell and in a column.

#[path = "common/temp_path.rs"]
mod temp_path;

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, HwpChar, Paragraph};
use serde_json::{Value, json};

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
    let table: Value = json!({"type": "table", "columns": [{"width_mm": 60}],
        "rows": [{"cells": [{"blocks": [para]}]}]});
    let spec = json!({"version": "1.0", "sections": [
        {"blocks": [para, table, {"type": "columns", "count": 2, "gap_mm": 8}, para]}
    ]});
    let input = dir.join(format!("{name}.json"));
    let output = dir.join(format!("{name}.hwp"));
    std::fs::write(&input, spec.to_string()).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("compose")
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let document = hwp5::read_document(&output).unwrap().document;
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
    assert_eq!(plain.len(), 3, "body, cell and column paragraphs wrap");
    assert!(
        plain.iter().all(|lines| lines.iter().any(|&at| at > 94)),
        "every paragraph also breaks after the last field: {plain:?}"
    );
    assert_eq!(line_starts(&dir, "linked", true), plain);
}
