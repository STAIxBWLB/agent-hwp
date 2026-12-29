//! #1011: a table row that no single-row cell sizes is as tall as the merged cells leave it, in
//! both composed formats, and the next paragraph starts below the table.
//!
//! The expected borders were read from Hangul 12.30.0 on the composed `.hwpx` files at 10.2 px/mm.
//! Hangul lays these files out itself: they carry no saved lines.
//!
//! A table with content that the preview and the saved lines measure differently is left out
//! (#1013).

use std::process::Command;

use serde_json::{Value, json};

#[path = "common/temp_path.rs"]
mod temp_path;

use temp_path::TempPath;

const PT_PER_MM: f64 = 72.0 / 25.4;
/// The screen reading's precision.
const TOLERANCE_MM: f64 = 0.2;

fn run(args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ahwp {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn paragraph(text: &str) -> Value {
    json!({"type": "paragraph", "runs": [{"type": "text", "text": text}]})
}

/// A paragraph that ends in a forced line break.
fn broken() -> Value {
    json!({"type": "paragraph", "runs": [{"type": "text", "text": "cell"}, {"type": "line_break"}]})
}

/// A table with these row heights in mm, 0 for a row that states none; each column is its cells'
/// row spans from the top. The first cell holds `first`, the others a word.
fn table(heights: &[u32], columns: &[&[usize]], first: Value) -> Value {
    let mut rows: Vec<Vec<Value>> = vec![Vec::new(); heights.len()];
    for spans in columns {
        let mut row = 0;
        for &span in *spans {
            rows[row].push(json!({"row_span": span, "blocks": [paragraph("cell")]}));
            row += span;
        }
    }
    rows[0][0]["blocks"] = json!([first]);
    json!({
        "type": "table",
        "id": "t",
        "columns": vec![json!({"width_mm": 40}); columns.len()],
        "rows": heights
            .iter()
            .zip(rows)
            .map(|(&height, cells)| match height {
                0 => json!({"cells": cells}),
                _ => json!({"height_mm": height, "cells": cells}),
            })
            .collect::<Vec<_>>(),
    })
}

#[test]
fn rows_only_merged_cells_size_are_drawn_where_hangul_draws_them() {
    let dir = TempPath::new("ahwp-merged-only-rows", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    for (name, first, heights, columns, borders) in [
        (
            "three",
            paragraph("cell"),
            &[20, 2, 20][..],
            &[&[2, 1][..], &[1, 2]][..],
            &[20.0, 22.0, 42.0][..],
        ),
        (
            "five",
            paragraph("cell"),
            &[15, 2, 3, 1, 15],
            &[&[2, 3], &[1, 3, 1], &[3, 2]],
            &[15.0, 17.0, 20.0, 21.0, 36.0],
        ),
        // Not from Hangul: rows that state no height are 1700 HWPUNIT each, and a merged cell has
        // to store the sum of its rows for the middle one to keep its share.
        (
            "unstated",
            paragraph("cell"),
            &[0; 3],
            &[&[2, 1], &[1, 2]],
            &[6.0, 12.0, 18.0],
        ),
        // Not from Hangul, which draws 20, 22, 42: a cell that ends in a forced line break leaves
        // the middle row at the average of the others (#1013). Both formats have to tell so.
        (
            "break",
            broken(),
            &[20, 2, 20],
            &[&[2, 1], &[1, 2]],
            &[20.0, 40.0, 60.0],
        ),
    ] {
        let spec = json!({
            "version": "1.0",
            "sections": [{"blocks": [
                paragraph("before"),
                table(heights, columns, first),
                paragraph("after"),
            ]}],
        });
        std::fs::write(path("spec.json"), spec.to_string()).unwrap();
        for format in ["hwpx", "hwp"] {
            let name = format!("{name}.{format}");
            let (doc, layout) = (path(&name), path(&format!("{name}.json")));
            run(&["compose", &path("spec.json"), "-o", &doc]);
            let svg = path(&format!("{name}.svg"));
            run(&["render", &doc, "-o", &svg, "--layout-json", &layout]);

            let layout: Value = serde_json::from_slice(&std::fs::read(&layout).unwrap()).unwrap();
            // System fonts may move the table or the next paragraph to another page.
            let rows: Vec<(usize, &Value)> = layout["pages"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .flat_map(|(page, content)| {
                    let rows = content["rows"].as_array().unwrap();
                    rows.iter().map(move |row| (page, row))
                })
                .collect();
            let edge = |row: &Value, side: &str| row["box"][side].as_f64().unwrap() / PT_PER_MM;
            let of_kind = |kind: &str| -> Vec<(usize, &Value)> {
                let rows = rows.iter().filter(|(_, row)| row["kind"] == kind);
                rows.copied().collect()
            };
            let cells = of_kind("cell");
            let page = cells.first().expect("cell rows").0;
            assert!(cells.iter().all(|&(at, _)| at == page), "{name}: split");
            let cells: Vec<_> = cells.iter().map(|&(_, cell)| cell).collect();
            let top = cells
                .iter()
                .map(|cell| edge(cell, "y0"))
                .fold(f64::MAX, f64::min);
            let mut drawn: Vec<_> = cells.iter().map(|cell| edge(cell, "y1") - top).collect();
            drawn.sort_by(f64::total_cmp);
            drawn.dedup_by(|a, b| (*a - *b).abs() < 0.01);
            assert_eq!(drawn.len(), borders.len(), "{name}: {drawn:?}");
            for (at, border) in drawn.iter().zip(borders) {
                assert!(
                    (at - border).abs() <= TOLERANCE_MM,
                    "{name}: drawn {drawn:?}, Hangul {borders:?}"
                );
            }
            if name == "break.hwp" {
                // The saved line counts one text line for the averaged row, as before #1011 (#1013).
                continue;
            }
            let &(after_page, after) = of_kind("para").last().expect("paragraphs");
            assert!(
                after_page > page || edge(after, "y0") - top >= drawn[drawn.len() - 1],
                "{name}: the next paragraph starts inside the table"
            );
        }
    }
}

/// The stored heights of merged cells size the rows only in tables that take part in #1011. In
/// the others a merged cell keeps the height of its own text, also when a DocumentSpec 2.1 visual
/// changes the content after the table is built.
#[test]
fn compose_stores_the_rows_of_a_merged_cell_only_where_they_size_rows() {
    let dir = TempPath::new("ahwp-merged-cell-heights", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    let photo = include_bytes!("../../../examples/document-spec-v2/photo.png");
    std::fs::write(path("photo.png"), photo).unwrap();
    let image = json!({"type": "image", "path": "photo.png"});
    let nested = json!({
        "type": "table",
        "columns": [{"width_mm": 20}],
        "rows": [{"cells": [{"blocks": [paragraph("in")]}]}],
    });
    let chart = json!({
        "type": "chart",
        "width_mm": 20,
        "height_mm": 30,
        "data": {"kind": "bar", "categories": ["A"], "series": [{"name": "S", "values": [1]}]},
    });
    for (name, first, visual, height) in [
        ("text", paragraph("cell"), None, 3400),
        ("break", broken(), None, 1700),
        ("table", nested, None, 1700),
        ("chart", chart, None, 1700),
        ("image", paragraph(""), Some(&image), 3400),
        ("image-text", paragraph("cell"), Some(&image), 1700),
    ] {
        let document = json!({
            "version": "1.0",
            "sections": [{"blocks": [table(&[0; 3], &[&[2, 1], &[1, 2]], first)]}],
        });
        let visuals: Vec<_> = visual
            .iter()
            .map(|content| {
                json!({
                    "id": "v",
                    "location": {
                        "section": 0,
                        "cell": {"table": "t", "row": 0, "column": 0, "paragraph": 0},
                    },
                    "alt": "a photo",
                    "width_mm": 6,
                    "height_mm": 6,
                    "content": content,
                })
            })
            .collect();
        let spec = json!({"version": "2.1", "document": document, "visuals": visuals});
        std::fs::write(path("spec.json"), spec.to_string()).unwrap();
        for format in ["hwpx", "hwp"] {
            // No `.hwp` holds a chart.
            if (name, format) == ("chart", "hwp") {
                continue;
            }
            let doc = path(&format!("{name}.{format}"));
            run(&["compose", &path("spec.json"), "-o", &doc]);
            let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                .args(["cat", &doc, "--format", "json"])
                .output()
                .unwrap();
            let read: Value = serde_json::from_slice(&out.stdout).unwrap();
            let controls = read["sections"][0]["paragraphs"][1]["controls"].as_array();
            let table = controls
                .unwrap()
                .iter()
                .find_map(|control| control.get("Table"))
                .expect("the table");
            let heights: Vec<_> = table["cells"]
                .as_array()
                .unwrap()
                .iter()
                .map(|cell| (cell["row_span"].clone(), cell["height"].clone()))
                .collect();
            let expected = [(2, height), (1, 1700), (2, height), (1, 1700)]
                .map(|(span, height)| (json!(span), json!(height)));
            assert_eq!(heights, expected, "{name}.{format}");
        }
    }
}
