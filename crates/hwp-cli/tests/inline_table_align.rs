//! #890: an inline (treat-as-char) table's grid is aligned over the paragraph band left after the
//! anchor's left and right margins and the table's own outer margins - left, justify and
//! distribute start the band, centre takes half of what the grid leaves and right all of it - in
//! the body and in a table cell (rule B25, `docs/design/07-hangul-compat-rules.md`).
//!
//! The expected values are the rule's own arithmetic, applied to the body column and the parent
//! cell the probes used; each case's Hancom Office reading from two probes composed by this CLI -
//! read by screen from Hancom 12.30.0 (build 6589) on a 210 mm page at 5.43 px/mm (+-0.2 mm), the
//! first probe confirmed by a "Save As" `.hwp` reopened in Hancom - is asserted against it at that
//! reading's precision, so the rule and the observations have to agree. Those files are local only
//! and never committed, so this test re-composes the same documents and asserts on the layout
//! artifact (`render --layout-json`), never on glyphs.
//!
//! The artifact's `table` row is the stroked rectangle around the grid, so its `x0` sits half a
//! stroke (0.17 pt) left of the grid pen the rule and the readings are about.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

#[path = "common/temp_path.rs"]
mod temp_path;

use temp_path::TempPath;

/// Points per millimetre. Hancom's readings are mm from the page's left edge.
const PT_PER_MM: f64 = 72.0 / 25.4;
/// Half of the stroke the artifact's rectangle adds outside the grid on each side.
const STROKE_HALF: f64 = 0.17;
/// The contract's tolerance for a measured case, in pt.
const TOLERANCE_PT: f64 = 0.1;
/// How far the probe's screen reading of an edge can sit from the coordinate the rule gives: it was
/// read at 5.43 px/mm and written down to 0.1 mm, which is +-0.2 mm.
const MEASUREMENT_MM: f64 = 0.2;
/// The body column of the 210 mm page: 20 mm margins leave 170 mm.
const BODY_LEFT_MM: f64 = 20.0;
const BODY_WIDTH_MM: f64 = 170.0;
/// The body cases' grid.
const BODY_GRID_MM: f64 = 80.0;
/// The nested cases' inner table: a 170 mm parent cell with a 5 mm padding on each side.
const NESTED_LEFT_MM: f64 = 25.0;
const NESTED_WIDTH_MM: f64 = 160.0;
const NESTED_GRID_MM: f64 = 60.0;
/// An 80 mm grid as the artifact draws it: the grid plus both strokes.
const GRID_80_MM: f64 = BODY_GRID_MM * PT_PER_MM + 2.0 * STROKE_HALF;
/// A 60 mm grid, the nested cases' inner table.
const GRID_60_MM: f64 = NESTED_GRID_MM * PT_PER_MM + 2.0 * STROKE_HALF;

/// The fraction of what the grid leaves over that its pen starts at: left, justify and distribute
/// take none of it, centre half, right all.
fn band_fraction(align: &str) -> f64 {
    match align {
        "center" => 0.5,
        "right" => 1.0,
        _ => 0.0,
    }
}

/// The rule: the pen sits `align`'s fraction into what a `width` band leaves after the `grid`.
/// `start_mm` is the band's left edge - the column's, past the anchor's left margin and the
/// table's left outer margin.
fn pen_mm(start_mm: f64, width_mm: f64, grid_mm: f64, align: &str) -> f64 {
    start_mm + (width_mm - grid_mm) * band_fraction(align)
}

/// One body case: an 80 mm grid in a 170 mm body column (`x` 20..190 mm), its anchor paragraph's
/// alignment and left margin, and the table's left and right outer margin.
struct BodyCase {
    label: &'static str,
    align: &'static str,
    /// Both outer margins, in mm; the probes used 0 or 10 on each side.
    outer_mm: u32,
    /// The anchor paragraph's left margin, in mm. The paragraph's right margin stays 0 here: the
    /// probe did not measure it.
    indent_mm: u32,
    /// The probe's reading of the grid pen, in mm from the page's left edge.
    pen_mm: f64,
}

/// The probe-2 body cases, in document order. The band runs from 20 mm (the body column's left
/// edge) to 190 mm, less the anchor's left margin and both outer margins, so an 80 mm grid sits:
/// left/justify/distribute at the band's start, centre at `start + (band - 80)/2`, right at
/// `start + band - 80`. `pen_mm` is the probe's reading of that pen.
const BODY_CASES: [BodyCase; 13] = [
    BodyCase {
        label: "B1 left, no outer margin",
        align: "left",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 19.9,
    },
    BodyCase {
        label: "B2 centre, no outer margin",
        align: "center",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 65.0,
    },
    BodyCase {
        label: "B3 right, no outer margin",
        align: "right",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 110.0,
    },
    BodyCase {
        label: "B4 left, 10 mm outer margins",
        align: "left",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 30.0,
    },
    BodyCase {
        label: "B5 centre, 10 mm outer margins",
        align: "center",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 65.0,
    },
    BodyCase {
        label: "B6 right, 10 mm outer margins",
        align: "right",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 100.0,
    },
    BodyCase {
        label: "J1 justify, no outer margin",
        align: "justify",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 19.9,
    },
    BodyCase {
        label: "J2 justify, 10 mm outer margins",
        align: "justify",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 30.0,
    },
    BodyCase {
        label: "D1 distribute, no outer margin",
        align: "distribute",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 19.9,
    },
    BodyCase {
        label: "D2 distribute, 10 mm outer margins",
        align: "distribute",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 30.0,
    },
    BodyCase {
        label: "I1 left under a 10 mm paragraph left margin",
        align: "left",
        outer_mm: 0,
        indent_mm: 10,
        pen_mm: 30.0,
    },
    BodyCase {
        label: "I2 centre under a 10 mm paragraph left margin",
        align: "center",
        outer_mm: 0,
        indent_mm: 10,
        pen_mm: 70.0,
    },
    BodyCase {
        label: "I3 right under a 10 mm paragraph left margin",
        align: "right",
        outer_mm: 0,
        indent_mm: 10,
        pen_mm: 110.0,
    },
];

/// Nested cases (probe 1): an inner 60 mm table in a 170 mm parent cell with a 5 mm padding, so a
/// 160 mm band from 25 mm to 185 mm.
const NESTED_CASES: [(&str, &str, f64); 3] = [
    ("N1 left in a cell", "left", 24.9),
    ("N2 centre in a cell", "center", 75.0),
    ("N3 right in a cell", "right", 125.1),
];

fn hwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn run(args: &[&str]) -> std::process::Output {
    let out = hwp().args(args).output().unwrap();
    assert!(
        out.status.success(),
        "ahwp {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

/// Renders `doc` and returns the layout artifact's rows as `(kind, x0, x1)` in emission order,
/// across every page.
fn layout_rows(dir: &Path, doc: &Path) -> Vec<(String, f64, f64)> {
    let layout = dir.join("layout.json");
    run(&[
        "render",
        doc.to_str().unwrap(),
        "-o",
        dir.join("doc.svg").to_str().unwrap(),
        "--layout-json",
        layout.to_str().unwrap(),
    ]);
    let parsed: Value = serde_json::from_slice(&std::fs::read(&layout).unwrap()).unwrap();
    let mut rows = Vec::new();
    for page in parsed["pages"].as_array().expect("layout pages") {
        for row in page["rows"].as_array().expect("layout rows") {
            let (Some(x0), Some(x1)) = (row["box"]["x0"].as_f64(), row["box"]["x1"].as_f64())
            else {
                continue;
            };
            rows.push((row["kind"].as_str().unwrap_or("").to_string(), x0, x1));
        }
    }
    rows
}

/// The `table` rows whose drawn grid is `width_pt` wide, in emission order.
fn tables_of_width(rows: &[(String, f64, f64)], width_pt: f64) -> Vec<(f64, f64)> {
    rows.iter()
        .filter(|(kind, x0, x1)| kind == "table" && (x1 - x0 - width_pt).abs() < 0.02)
        .map(|(_, x0, x1)| (*x0, *x1))
        .collect()
}

/// Writes `spec` into `dir` and composes it, returning the composed document's path.
fn compose(dir: &Path, spec: &Value) -> PathBuf {
    let spec_path = dir.join("spec.json");
    std::fs::write(&spec_path, spec.to_string()).unwrap();
    let doc = dir.join("composed.hwpx");
    run(&[
        "compose",
        spec_path.to_str().unwrap(),
        "-o",
        doc.to_str().unwrap(),
    ]);
    doc
}

/// Writes `ops` into `dir` and applies them to `input`, returning the edited document's path.
fn edit(dir: &Path, input: &Path, ops: &Value) -> PathBuf {
    let ops_path = dir.join("ops.json");
    std::fs::write(&ops_path, ops.to_string()).unwrap();
    let doc = dir.join("edited.hwpx");
    run(&[
        "edit",
        input.to_str().unwrap(),
        "-o",
        doc.to_str().unwrap(),
        "--ops",
        ops_path.to_str().unwrap(),
    ]);
    doc
}

/// One label paragraph and one table-only paragraph, the probes' shape.
fn body_case(case: &BodyCase) -> Vec<Value> {
    let align = if edited(case) { "left" } else { case.align };
    let outer = if case.outer_mm == 0 {
        json!(0)
    } else {
        json!([case.outer_mm, case.outer_mm, 0, 0])
    };
    vec![
        json!({"type": "paragraph", "runs": [{"type": "text", "text": case.label}]}),
        json!({
            "type": "table",
            "align": align,
            "outer_margin_mm": outer,
            "columns": [{"width_mm": 80.0}],
            "rows": [{"cells": [{"blocks": [
                {"type": "paragraph", "runs": [{"type": "text", "text": case.label}]},
            ]}]}],
        }),
    ]
}

/// DocumentSpec v1 sets an alignment only for left, center and right and has no property for the
/// anchor paragraph's left margin, so justify, distribute and the indented cases are composed left
/// and then edited - the way probe 2 was composed.
fn edited(case: &BodyCase) -> bool {
    !matches!(case.align, "left" | "center" | "right") || case.indent_mm > 0
}

/// One `set_para` op per edited case, addressing its anchor paragraph.
fn body_ops() -> Value {
    let mut ops = Vec::new();
    for (index, case) in BODY_CASES.iter().enumerate() {
        if !edited(case) {
            continue;
        }
        let mut op = json!({
            "op": "set_para",
            "address": {"at": {"section": 0, "paragraph": 2 * (index + 1)}},
            "align": case.align,
        });
        if case.indent_mm > 0 {
            op["left_mm"] = json!(format!("{}mm", case.indent_mm));
        }
        ops.push(op);
    }
    Value::Array(ops)
}

/// The same shape one level down: a 60 mm table in a 170 mm parent cell with a 5 mm padding.
fn nested_case(label: &str, align: &str) -> Vec<Value> {
    vec![
        json!({"type": "paragraph", "runs": [{"type": "text", "text": label}]}),
        json!({
        "type": "table",
        "outer_margin_mm": 0,
        "columns": [{"width_mm": 170.0}],
        "rows": [{"cells": [{
            "padding_mm": 5.0,
            "blocks": [
                {"type": "paragraph", "runs": [{"type": "text", "text": "parent"}]},
                {"type": "table",
                 "align": align,
                 "outer_margin_mm": 0,
                 "columns": [{"width_mm": 60.0}],
                 "rows": [{"cells": [{"blocks": [
                     {"type": "paragraph", "runs": [{"type": "text", "text": label}]},
                 ]}]}]},
            ],
        }]}]}),
    ]
}

fn page() -> Value {
    json!({
        "width_mm": 210.0,
        "height_mm": 297.0,
        "margin_left_mm": 20.0,
        "margin_right_mm": 20.0,
        "margin_top_mm": 20.0,
        "margin_bottom_mm": 20.0,
    })
}

fn document(blocks: Vec<Value>) -> Value {
    json!({"version": "1.0", "page": page(), "sections": [{"blocks": blocks}]})
}

/// Hancom aligns an inline table's grid over the band its anchor leaves, in the body and in a cell
/// alike: left, justify and distribute at the band's start, centre at half of what is left over,
/// right at all of it.
#[test]
fn inline_table_grid_alignment() {
    let body_dir = TempPath::new("hwp-inline-table-align", "body");
    std::fs::create_dir_all(&*body_dir).unwrap();
    let blocks: Vec<Value> = BODY_CASES.iter().flat_map(body_case).collect();
    let composed = compose(&body_dir, &document(blocks));
    let doc = edit(&body_dir, &composed, &body_ops());

    let rows = layout_rows(&body_dir, &doc);
    let body = tables_of_width(&rows, GRID_80_MM);
    assert_eq!(body.len(), BODY_CASES.len(), "one 80 mm grid per body case");
    for ((x0, _), case) in body.iter().zip(BODY_CASES) {
        let indent = f64::from(case.indent_mm);
        let outer = f64::from(case.outer_mm);
        let expected_mm = pen_mm(
            BODY_LEFT_MM + indent + outer,
            BODY_WIDTH_MM - indent - 2.0 * outer,
            BODY_GRID_MM,
            case.align,
        );
        assert!(
            (case.pen_mm - expected_mm).abs() <= MEASUREMENT_MM,
            "{}: the rule puts the pen at {expected_mm:.2} mm, the probe read {:.1} mm",
            case.label,
            case.pen_mm,
        );
        let pen = x0 + STROKE_HALF;
        let expected = expected_mm * PT_PER_MM;
        assert!(
            (pen - expected).abs() < TOLERANCE_PT,
            "{}: grid pen at {pen:.3} pt ({:.2} mm), the rule gives {expected:.3} pt ({expected_mm:.2} mm)",
            case.label,
            pen / PT_PER_MM,
        );
    }

    let cell_dir = TempPath::new("hwp-inline-table-align", "cell");
    std::fs::create_dir_all(&*cell_dir).unwrap();
    let blocks: Vec<Value> = NESTED_CASES
        .iter()
        .flat_map(|(label, align, _)| nested_case(label, align))
        .collect();
    let doc = compose(&cell_dir, &document(blocks));

    let rows = layout_rows(&cell_dir, &doc);
    let nested = tables_of_width(&rows, GRID_60_MM);
    assert_eq!(
        nested.len(),
        NESTED_CASES.len(),
        "one 60 mm grid per cell case"
    );
    for ((x0, _), (label, align, reading_mm)) in nested.iter().zip(NESTED_CASES) {
        let expected_mm = pen_mm(NESTED_LEFT_MM, NESTED_WIDTH_MM, NESTED_GRID_MM, align);
        assert!(
            (reading_mm - expected_mm).abs() <= MEASUREMENT_MM,
            "{label}: the rule puts the pen at {expected_mm:.2} mm, the probe read {reading_mm:.1} mm",
        );
        let pen = x0 + STROKE_HALF;
        let expected = expected_mm * PT_PER_MM;
        assert!(
            (pen - expected).abs() < TOLERANCE_PT,
            "{label}: grid pen at {pen:.3} pt ({:.2} mm), the rule gives {expected:.3} pt ({expected_mm:.2} mm)",
            pen / PT_PER_MM,
        );
    }
}

/// The shapes the probe did not measure keep today's placement, the closed edge of the rule above:
/// a floating table (its own placement rules), a paragraph right margin, a left margin combined
/// with outer margins (both leave the band unknown) and "divide" alignment. A grid wider than the
/// band is the fifth unmeasured shape, but this writer cannot compose one (`compose` refuses a
/// 200 mm column in the 170 mm body), so only the four below are pinned.
#[test]
fn unmeasured_cases_keep_the_pen() {
    let dir = TempPath::new("hwp-inline-table-align", "unmeasured");
    std::fs::create_dir_all(&*dir).unwrap();
    let mut blocks = body_case(&BodyCase {
        label: "F1 centre, then floating",
        align: "center",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 20.0,
    });
    blocks.extend(body_case(&BodyCase {
        label: "R1 centre under a 10 mm paragraph right margin",
        align: "center",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 20.0,
    }));
    blocks.extend(body_case(&BodyCase {
        label: "X1 centre under a 10 mm left margin and 10 mm outer margins",
        align: "left",
        outer_mm: 10,
        indent_mm: 0,
        pen_mm: 30.0,
    }));
    blocks.extend(body_case(&BodyCase {
        label: "V1 divide",
        align: "left",
        outer_mm: 0,
        indent_mm: 0,
        pen_mm: 20.0,
    }));
    let composed = compose(&dir, &document(blocks));

    // One label and one anchor per case, after the implicit leading body paragraph: the anchors
    // are paragraphs 2, 4, 6 and 8, and a cell paragraph takes no index.
    let ops = json!([
        {"op": "set_table_placement", "placement": "floating", "table": 0},
        {"op": "set_para", "address": {"at": {"section": 0, "paragraph": 4}}, "right_mm": "10mm"},
        {"op": "set_para", "address": {"at": {"section": 0, "paragraph": 6}}, "align": "center",
         "left_mm": "10mm"},
        {"op": "set_para", "address": {"at": {"section": 0, "paragraph": 8}}, "align": "divide"},
    ]);
    let doc = edit(&dir, &composed, &ops);

    let rows = layout_rows(&dir, &doc);
    let tables = tables_of_width(&rows, GRID_80_MM);
    assert_eq!(tables.len(), 4, "one 80 mm grid per case");
    let cases = [
        ("F1 floating", 20.0),
        ("R1 right margin", 20.0),
        ("X1 left margin with outer margins", 30.0),
        ("V1 divide", 20.0),
    ];
    for ((x0, _), (label, pen_mm)) in tables.iter().zip(cases) {
        let pen = x0 + STROKE_HALF;
        let expected = pen_mm * PT_PER_MM;
        assert!(
            (pen - expected).abs() < TOLERANCE_PT,
            "{label}: grid pen at {pen:.3} pt ({:.2} mm), unmeasured cases keep today's {expected:.3} pt",
            pen / PT_PER_MM,
        );
    }
}
