//! #680: an unsized composed HWPX equation reserves its measured box during rendering.

use std::path::Path;
use std::process::Command;

use hwp_model::{Control, Document};
use hwp_render::display::{DisplayList, Item};
use hwp_render::{FontStore, RenderIssueAccumulator};
use serde_json::{Value, json};

#[path = "common/temp_path.rs"]
mod temp_path;

fn text(text: &str, bold: bool) -> Value {
    json!({"type": "text", "text": text, "bold": bold})
}

fn equation(symbol: char) -> Value {
    json!({
        "type": "equation",
        "script": format!("matrix{{{symbol} & {symbol} # {symbol} & {symbol} # {symbol} & {symbol}}}"),
    })
}

fn paragraph(runs: Vec<Value>) -> Value {
    json!({"type":"paragraph","runs":runs})
}

fn compose(name: &str, blocks: Vec<Value>) -> Document {
    let spec = temp_path::TempPath::new("hwp-equation-layout", &format!("{name}.json"));
    let out = temp_path::TempPath::new("hwp-equation-layout", &format!("{name}.hwpx"));
    let data = json!({"version":"1.0","sections":[{"blocks":blocks}]});
    std::fs::write(&*spec, serde_json::to_vec(&data).unwrap()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("compose")
        .arg(&*spec)
        .arg("-o")
        .arg(&*out)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "compose input must be valid: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    hwpx::read_document(Path::new(&*out)).unwrap().document
}

fn render(doc: &Document) -> DisplayList {
    hwp_render::layout::layout_document(
        doc,
        &mut FontStore::new(),
        &mut RenderIssueAccumulator::new(),
    )
}

#[derive(Clone, Copy, Debug)]
struct Bounds {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

fn drawn_text(list: &DisplayList, target: &str) -> Bounds {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Glyphs { x, y, run } if run.text == target => Some(Bounds {
                left: *x,
                right: x + run.width_pt,
                top: y - run.size_pt * 0.8,
                bottom: y + run.size_pt * 0.25,
            }),
            _ => None,
        })
        .reduce(|a, b| Bounds {
            left: a.left.min(b.left),
            right: a.right.max(b.right),
            top: a.top.min(b.top),
            bottom: a.bottom.max(b.bottom),
        })
        .unwrap_or_else(|| panic!("expected a drawn text run for {target}"))
}

#[test]
fn unsized_equations_take_space_at_each_inline_position() {
    for (name, before, after) in [
        ("start", false, true),
        ("middle", true, true),
        ("end", true, false),
    ] {
        let mut runs = Vec::new();
        if before {
            runs.push(text("Before", true));
        }
        runs.push(equation('Q'));
        if after {
            runs.push(text("After", false));
        }
        let doc = compose(
            name,
            vec![paragraph(runs), paragraph(vec![text("Next", false)])],
        );
        let layout = render(&doc);
        let math = drawn_text(&layout, "Q");
        if before {
            let lead = drawn_text(&layout, "Before");
            assert!(
                lead.right <= math.left + 0.05,
                "{name}: equation overlaps the preceding text ({lead:?}, {math:?})"
            );
        }
        if after {
            let tail = drawn_text(&layout, "After");
            assert!(
                math.right <= tail.left + 0.05,
                "{name}: equation overlaps the following text ({math:?}, {tail:?})"
            );
        }
        let next = drawn_text(&layout, "Next");
        assert!(
            math.bottom <= next.top + 0.05,
            "{name}: equation overlaps the next line ({math:?}, {next:?})"
        );
    }
}

#[test]
fn two_unsized_equations_take_distinct_boxes() {
    let doc = compose(
        "paired",
        vec![paragraph(vec![
            equation('Q'),
            text("Between", true),
            equation('R'),
        ])],
    );
    let layout = render(&doc);
    let first = drawn_text(&layout, "Q");
    let middle = drawn_text(&layout, "Between");
    let last = drawn_text(&layout, "R");
    assert!(
        first.right <= middle.left + 0.05 && middle.right <= last.left + 0.05,
        "each equation needs a separate advance: {first:?}, {middle:?}, {last:?}"
    );
}

#[test]
fn an_unsized_equation_wraps_as_one_box() {
    let lead = "Leading text before the equation";
    let mut doc = compose(
        "wrap",
        vec![paragraph(vec![text(lead, true), equation('Q')])],
    );
    let normal = render(&doc);
    let lead_width = {
        let bounds = drawn_text(&normal, lead);
        bounds.right - bounds.left
    };
    let body_width = (lead_width * 100.0).ceil() as i32 + 50;
    let page = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|para| &mut para.controls)
        .find_map(|control| match control {
            Control::SectionDef(def) => def.page.as_mut(),
            _ => None,
        })
        .expect("page definition");
    page.width.0 = page.margin_left.0 + page.margin_right.0 + body_width;
    let layout = render(&doc);
    let lead = drawn_text(&layout, lead);
    let math = drawn_text(&layout, "Q");
    assert!(
        lead.bottom <= math.top + 0.05,
        "equation should wrap below the preceding run: {lead:?}, {math:?}"
    );
}

#[test]
fn an_unsized_equation_grows_its_cacheless_table_row() {
    let first = paragraph(vec![
        text("Before", true),
        equation('Q'),
        text("After", false),
    ]);
    let second = paragraph(vec![text("NextRow", false)]);
    let doc = compose(
        "cell",
        vec![json!({
            "type":"table",
            "columns":[{"width_mm":100}],
            "rows":[{"cells":[{"blocks":[first]}]},{"cells":[{"blocks":[second]}]}],
        })],
    );
    let layout = render(&doc);
    let before = drawn_text(&layout, "Before");
    let after = drawn_text(&layout, "After");
    let equation = drawn_text(&layout, "Q");
    let next = drawn_text(&layout, "NextRow");
    assert!(
        before.right <= equation.left + 0.05 && equation.right <= after.left + 0.05,
        "equation must take space inside the row: {before:?}, {equation:?}, {after:?}"
    );
    assert!(
        equation.bottom <= next.top + 0.05,
        "the equation row overlaps the next row: {equation:?}, {next:?}"
    );
}

#[test]
fn specified_or_one_sided_sizes_keep_the_existing_block_path() {
    for (width, height) in [(Some(35), Some(8)), (Some(35), None), (None, Some(8))] {
        let mut eq = equation('Q');
        if let Some(width) = width {
            eq["width_mm"] = width.into();
        }
        if let Some(height) = height {
            eq["height_mm"] = height.into();
        }
        let doc = compose(
            &format!("declared-{width:?}-{height:?}"),
            vec![paragraph(vec![
                text("Before", true),
                eq,
                text("After", false),
            ])],
        );
        let layout = render(&doc);
        let before = drawn_text(&layout, "Before");
        let after = drawn_text(&layout, "After");
        let math = drawn_text(&layout, "Q");
        // Preserve the legacy object painter's 2 pt offset and the unchanged text advance.
        // No assertion relies on the chosen font's glyph count or width.
        assert!((math.left - before.left - 2.0).abs() <= 0.05);
        assert!((after.left - before.right).abs() <= 0.05);
    }
}
