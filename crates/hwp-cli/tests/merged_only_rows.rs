//! #1011: a table row that no single-row cell sizes is as tall as the merged cells leave it, in
//! both composed formats, and the next paragraph starts below the table.
//!
//! The expected borders were read from Hangul 12.30.0 on the composed `.hwpx` files at 10.2 px/mm.
//! Hangul lays these files out itself: they carry no saved lines.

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

/// A table with these row heights; each column is its cells' row spans from the top.
fn table(heights: &[u32], columns: &[&[usize]]) -> Value {
    let mut rows: Vec<Vec<Value>> = vec![Vec::new(); heights.len()];
    for spans in columns {
        let mut row = 0;
        for &span in *spans {
            rows[row].push(json!({"row_span": span, "blocks": [paragraph("cell")]}));
            row += span;
        }
    }
    json!({
        "type": "table",
        "columns": vec![json!({"width_mm": 40}); columns.len()],
        "rows": heights
            .iter()
            .zip(rows)
            .map(|(height, cells)| json!({"height_mm": height, "cells": cells}))
            .collect::<Vec<_>>(),
    })
}

#[test]
fn rows_only_merged_cells_size_are_drawn_where_hangul_draws_them() {
    let dir = TempPath::new("ahwp-merged-only-rows", "dir");
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    for (heights, columns, borders) in [
        (
            &[20, 2, 20][..],
            &[&[2, 1][..], &[1, 2]][..],
            &[20.0, 22.0, 42.0][..],
        ),
        (
            &[15, 2, 3, 1, 15],
            &[&[2, 3], &[1, 3, 1], &[3, 2]],
            &[15.0, 17.0, 20.0, 21.0, 36.0],
        ),
    ] {
        let spec = json!({
            "version": "1.0",
            "sections": [{"blocks": [
                paragraph("before"),
                table(heights, columns),
                paragraph("after"),
            ]}],
        });
        std::fs::write(path("spec.json"), spec.to_string()).unwrap();
        for format in ["hwpx", "hwp"] {
            let name = format!("{}-rows.{format}", heights.len());
            let (doc, layout) = (path(&name), path(&format!("{name}.json")));
            run(&["compose", &path("spec.json"), "-o", &doc]);
            let svg = path(&format!("{name}.svg"));
            run(&["render", &doc, "-o", &svg, "--layout-json", &layout]);

            let layout: Value = serde_json::from_slice(&std::fs::read(&layout).unwrap()).unwrap();
            assert_eq!(layout["pages"].as_array().unwrap().len(), 1, "{name}");
            let rows = layout["pages"][0]["rows"].as_array().unwrap();
            let edge = |row: &Value, side: &str| row["box"][side].as_f64().unwrap() / PT_PER_MM;
            let cells: Vec<_> = rows.iter().filter(|row| row["kind"] == "cell").collect();
            assert!(!cells.is_empty(), "{name}: no cell rows");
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
            let after = rows.iter().rfind(|row| row["kind"] == "para").unwrap();
            assert!(
                edge(after, "y0") - top >= drawn[drawn.len() - 1],
                "{name}: the next paragraph starts inside the table"
            );
        }
    }
}
