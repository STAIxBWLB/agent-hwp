//! #888: a table cell paragraph that holds only an inline picture gets a line as tall as the
//! picture in the composed `.hwp` line cache, as Hangul saves it (Hancom Save As probes in
//! `corpus/hancom-repro/issue-888/`: an 18 x 12 mm picture alone in its cell paragraph is stored
//! as line height 3402, text height 3402, baseline gap 2892, line spacing 600 at 160%). Before
//! the fix the cache kept the text-only line (1000/1000/850), so layout read the picture as
//! overflowing its row. Font-free: only line heights derived from the size and the picture.

use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{Control, LineSeg, Paragraph};

fn hwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ahwp-888-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 2x1 transparent GIF89a.
const PIXEL_GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x02, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

/// Composes a one-column table whose rows hold: picture + text, picture alone, text alone.
fn compose(dir: &Path, height_mm: f64) -> hwp_model::Document {
    std::fs::write(dir.join("pixel.gif"), PIXEL_GIF).unwrap();
    let image = serde_json::json!({
        "type": "image", "path": "pixel.gif", "width_mm": 18, "height_mm": height_mm
    });
    let text =
        |t: &str| serde_json::json!({"type": "paragraph", "runs": [{"type": "text", "text": t}]});
    let spec = serde_json::json!({
        "version": "1.0",
        "sections": [{"blocks": [{
            "type": "table",
            "columns": [{"width_mm": 50}],
            "rows": [
                {"cells": [{"blocks": [image.clone(), text("Caption")]}]},
                {"cells": [{"blocks": [image]}]},
                {"cells": [{"blocks": [text("Text only")]}]}
            ]
        }]}]
    });
    let spec_path = dir.join("spec.json");
    std::fs::write(&spec_path, serde_json::to_vec(&spec).unwrap()).unwrap();
    let out = dir.join("out.hwp");
    let result = hwp()
        .arg("compose")
        .arg(&spec_path)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "compose: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    hwp5::read_document(&out).unwrap().document
}

/// The paragraphs of each cell of the document's first table, in row order.
fn cell_paragraphs(document: &hwp_model::Document) -> Vec<Vec<Paragraph>> {
    let table = document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("a table");
    let mut cells: Vec<_> = table.cells.iter().collect();
    cells.sort_by_key(|c| (c.row, c.col));
    cells.iter().map(|c| c.paragraphs.clone()).collect()
}

fn only_line(paragraph: &Paragraph) -> &LineSeg {
    assert_eq!(paragraph.line_segs.len(), 1, "{:?}", paragraph.line_segs);
    &paragraph.line_segs[0]
}

fn has_picture(paragraph: &Paragraph) -> bool {
    paragraph
        .controls
        .iter()
        .any(|c| matches!(c, Control::Picture(_)))
}

#[test]
fn a_picture_alone_in_a_cell_paragraph_gets_a_picture_tall_line() {
    let dir = temp_dir("tall");
    let cells = cell_paragraphs(&compose(&dir, 12.0));
    assert_eq!(cells.len(), 3);

    // Row 0: picture paragraph, then the text paragraph below it.
    assert!(has_picture(&cells[0][0]));
    let picture_line = only_line(&cells[0][0]);
    assert_eq!(
        (
            picture_line.v_pos,
            picture_line.line_height,
            picture_line.text_height,
            picture_line.baseline_gap,
            picture_line.line_spacing,
        ),
        (0, 3402, 3402, 2892, 600),
        "the Hangul-saved picture line (probe-888.hwp)"
    );
    let caption = only_line(&cells[0][1]);
    assert!(
        caption.v_pos >= 3402 + 600,
        "the text starts below the picture line, got {}",
        caption.v_pos
    );

    // #933: the picture paragraph has another 300 HU of space-after.
    assert_eq!(caption.v_pos, 4302);

    // Row 1: the picture alone.
    let alone = only_line(&cells[1][0]);
    assert_eq!(
        (alone.line_height, alone.text_height, alone.baseline_gap),
        (3402, 3402, 2892)
    );

    // Row 2: a text-only cell keeps its text line.
    let text = only_line(&cells[2][0]);
    assert_eq!(
        (text.line_height, text.text_height, text.baseline_gap),
        (1000, 1000, 850)
    );
}

/// No sample covers a picture shorter than the text line, so that shape keeps the text line.
#[test]
fn a_picture_shorter_than_the_text_line_keeps_the_text_line() {
    let dir = temp_dir("short");
    let cells = cell_paragraphs(&compose(&dir, 2.0));
    assert!(has_picture(&cells[1][0]));
    let line = only_line(&cells[1][0]);
    assert_eq!((line.line_height, line.baseline_gap), (1000, 850));
}

#[test]
fn uncached_picture_row_matches_the_saved_line_advance() {
    fn first_height(doc: &hwp_model::Document) -> f64 {
        let mut fonts = hwp_render::FontStore::new_isolated();
        let mut warnings = hwp_render::RenderIssueAccumulator::new();
        let (list, map) =
            hwp_render::layout::layout_document_with_segments(doc, &mut fonts, &mut warnings);
        let layout = hwp_cli::render_layout::layout_json(&list, &map, &[1]);
        let cell = layout["pages"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["kind"] == "cell")
            .unwrap();
        cell["box"]["y1"].as_f64().unwrap() - cell["box"]["y0"].as_f64().unwrap()
    }
    let dir = temp_dir("uncached");
    let cached = compose(&dir, 12.0);
    let out = dir.join("out.hwpx");
    assert!(
        hwp()
            .arg("compose")
            .arg(dir.join("spec.json"))
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap()
            .success()
    );
    let uncached = hwpx::read_document(&out).unwrap().document;
    assert!(
        cell_paragraphs(&uncached)[0]
            .iter()
            .all(|p| p.line_segs.is_empty())
    );
    let expected = first_height(&cached);
    let actual = first_height(&uncached);
    assert!(
        (actual - expected).abs() < 0.01,
        "picture row including line spacing and space-after: {actual} vs {expected}"
    );
}
