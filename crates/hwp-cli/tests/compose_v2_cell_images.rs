//! Inline DocumentSpec 2.1 images at table cell paragraphs through the real `compose` command
//! (#887). Render checks read diagnostics and boxes only, never glyphs.
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, HwpChar, Paragraph, Picture, Table};
use hwp_render::RenderIssueCode;
use hwp_render::display::{Item, PathCmd};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use temp_path::TempPath;

const FORMATS: [&str; 2] = ["out.hwpx", "out.hwp"];

/// The picture of the published example.
const PHOTO: &[u8] = include_bytes!("../../../examples/document-spec-v2/photo.png");

fn hu(mm: f64) -> i32 {
    (mm * 7200.0 / 25.4).round() as i32
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-cell-images", name);
    fs::create_dir(&*dir).unwrap();
    fs::write(dir.join("photo.png"), PHOTO).unwrap();
    dir
}

fn text(value: &str) -> Value {
    json!({"type": "paragraph", "runs": [{"type": "text", "text": value}]})
}

/// An 18 x 12 mm image visual at a cell paragraph of the table `photos`.
fn image(id: &str, alt: &str, row: usize, column: usize, paragraph: usize) -> Value {
    json!({
        "id": id, "alt": alt, "width_mm": 18, "height_mm": 12,
        "location": {"section": 0, "cell": {
            "table": "photos", "row": row, "column": column, "paragraph": paragraph
        }},
        "content": {"type": "image", "path": "photo.png"}
    })
}

/// A row of three photo cells, each an empty paragraph and a caption, above a row whose first cell
/// spans two columns.
fn spec(visuals: Vec<Value>) -> Value {
    let photo = |caption: &str| json!({"blocks": [text(""), text(caption)]});
    json!({
        "version": "2.1",
        "document": {"version": "1.0", "sections": [{"blocks": [
            text("Before"),
            {"type": "table", "id": "photos",
             "columns": [{"width_mm": 30}, {"width_mm": 30}, {"width_mm": 30}],
             "rows": [
                {"cells": [photo("One"), photo("Two"), photo("Three")]},
                {"cells": [{"col_span": 2, "blocks": [text("Wide")]}, {"blocks": [text("Last")]}]}
             ]}
        ]}]},
        "visuals": visuals
    })
}

fn compose(dir: &Path, spec: &Value, target: &str, dry: bool) -> Output {
    fs::write(dir.join("input.json"), spec.to_string()).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_ahwp"));
    command
        .current_dir(dir)
        .args(["compose", "input.json", "--report", "-o", target]);
    if dry {
        command.arg("--dry-run");
    }
    command.output().unwrap()
}

#[track_caller]
fn composed(dir: &Path, spec: &Value, target: &str) -> (Document, Value) {
    let output = compose(dir, spec, target, false);
    assert!(
        output.status.success(),
        "{target}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = dir.join(target);
    let document = if target.ends_with(".hwp") {
        hwp5::read_document(&path).unwrap().document
    } else {
        hwpx::read_document(&path).unwrap().document
    };
    (document, serde_json::from_slice(&output.stdout).unwrap())
}

/// The document as `ahwp cat --format json` prints it. Picture bytes are not part of that output.
fn cat(dir: &Path, target: &str) -> Document {
    let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(["cat", target, "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "cat {target}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn table(document: &Document) -> &Table {
    document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) if table.rows == 2 => Some(table),
            _ => None,
        })
        .expect("the photo table")
}

fn cell(document: &Document, row: u16, column: u16) -> &[Paragraph] {
    &table(document)
        .cells
        .iter()
        .find(|cell| (cell.row, cell.col) == (row, column))
        .expect("a cell")
        .paragraphs
}

fn pictures(paragraph: &Paragraph) -> Vec<&Picture> {
    paragraph
        .controls
        .iter()
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect()
}

fn words(paragraph: &Paragraph) -> String {
    paragraph
        .chars
        .iter()
        .filter_map(|c| match c {
            HwpChar::Text(c) => Some(*c),
            _ => None,
        })
        .collect()
}

#[test]
fn a_photo_row_keeps_each_picture_beside_its_caption_in_both_formats() {
    let dir = workspace("photo-row");
    let spec = spec(vec![
        image("one", "First photo", 0, 0, 0),
        image("two", "Second photo", 0, 1, 0),
        image("three", "Third photo", 0, 2, 0),
    ]);
    for target in FORMATS {
        let (parsed, report) = composed(&dir, &spec, target);
        let document = cat(&dir, target);
        for (column, (caption, alt)) in [
            ("One", "First photo"),
            ("Two", "Second photo"),
            ("Three", "Third photo"),
        ]
        .into_iter()
        .enumerate()
        {
            let paragraphs = cell(&document, 0, column as u16);
            assert_eq!(paragraphs.len(), 2, "{target} column {column}");
            let found = pictures(&paragraphs[0]);
            assert_eq!(found.len(), 1, "{target} column {column}");
            assert_eq!(found[0].description.as_deref(), Some(alt), "{target}");
            assert!(found[0].treat_as_char, "{target}: the picture is inline");
            assert_eq!(
                (found[0].width.0, found[0].height.0),
                (hu(18.0), hu(12.0)),
                "{target}"
            );
            assert_eq!(
                parsed.resolve_bin(&found[0].bin_ref),
                Some(PHOTO),
                "{target}: the original bytes are kept"
            );
            assert!(pictures(&paragraphs[1]).is_empty(), "{target}");
            assert_eq!(words(&paragraphs[1]), caption, "{target}");
        }
        assert_eq!(report["images"], 3, "{target}");
        for visual in report["visuals"].as_array().unwrap() {
            assert_eq!(visual["source_sha256"], visual["media_sha256"], "{target}");
        }
        assert!(
            document.sections[0]
                .paragraphs
                .iter()
                .all(|paragraph| pictures(paragraph).is_empty()),
            "{target}: no picture lands in the body"
        );
    }
}

#[test]
fn a_merged_cell_offers_the_width_of_all_its_columns() {
    let dir = workspace("merged");
    let mut wide = image("wide", "Wide photo", 1, 0, 0);
    // Wider than one 30 mm column, narrower than two less the default padding.
    wide["width_mm"] = json!(50);
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec(vec![wide.clone()]), target);
        let paragraphs = cell(&document, 1, 0);
        let found = pictures(&paragraphs[0]);
        assert_eq!(found.len(), 1, "{target}");
        assert_eq!(found[0].width.0, hu(50.0), "{target}");
        assert_eq!(words(&paragraphs[0]), "Wide", "{target}");
    }
}

/// An image exactly as wide as the room its cell offers fits. The width of the column and of the
/// image come from the same millimetres, so they must reach the same HWP units: single precision
/// rounds 128.24 mm one unit above the column.
#[test]
fn an_image_as_wide_as_its_cell_fits() {
    let dir = workspace("exact-fit");
    for (span, widths) in [(1, [128.24, 20.0]), (2, [64.12, 64.12])] {
        let mut blocks = vec![json!({
            "col_span": span, "padding_mm": 0, "blocks": [text("")]
        })];
        if span == 1 {
            blocks.push(json!({"blocks": [text("Side")]}));
        }
        let mut spec = spec(vec![image("wide", "Wide photo", 0, 0, 0)]);
        spec["visuals"][0]["width_mm"] = json!(128.24);
        spec["document"]["sections"][0]["blocks"][1] = json!({
            "type": "table", "id": "photos",
            "columns": widths.map(|width| json!({"width_mm": width})),
            "rows": [{"cells": blocks}, {"cells": [{"blocks": [text("A")]}, {"blocks": [text("B")]}]}]
        });
        for target in FORMATS {
            let (document, _) = composed(&dir, &spec, target);
            let host = &table(&document).cells[0];
            let picture = pictures(&host.paragraphs[0])[0].width.0;
            assert_eq!(picture, hu(128.24), "{target}, {span} columns");
            assert!(picture <= host.width.0, "{target}, {span} columns");
        }
    }
}

/// The front contents and the heading strips move the body, after the target cell is resolved.
#[test]
fn generated_report_blocks_do_not_move_the_picture() {
    let dir = workspace("report-blocks");
    let mut spec = spec(vec![image("two", "Second photo", 0, 1, 0)]);
    let heading = |style: &str, value: &str| {
        let mut block = text(value);
        block["style"] = json!(style);
        block
    };
    spec["report_blocks"] = json!({"toc": true, "section_strips": true});
    spec["document"]["styles"] = json!({"개요 2": {"bold": true}, "개요 3": {"bold": true}});
    let blocks = spec["document"]["sections"][0]["blocks"]
        .as_array_mut()
        .unwrap();
    blocks.insert(0, heading("개요 2", "Chapter"));
    blocks.insert(1, heading("개요 3", "1. Photos"));
    for target in FORMATS {
        composed(&dir, &spec, target);
        let document = cat(&dir, target);
        let host = document
            .sections
            .iter()
            .flat_map(|section| &section.paragraphs)
            .flat_map(|paragraph| &paragraph.controls)
            .find_map(|control| match control {
                Control::Table(table) if table.rows == 2 && table.cols == 3 => Some(table),
                _ => None,
            })
            .expect("the photo table");
        let target_cell = host
            .cells
            .iter()
            .find(|cell| (cell.row, cell.col) == (0, 1))
            .unwrap();
        let found = pictures(&target_cell.paragraphs[0]);
        assert_eq!(found.len(), 1, "{target}");
        assert_eq!(found[0].description.as_deref(), Some("Second photo"));
        assert_eq!(words(&target_cell.paragraphs[1]), "Two", "{target}");
    }
}

/// Every refusal exits 1 in a dry run and a real one, names the JSON path and keeps the output.
#[track_caller]
fn refused(dir: &Path, spec: &Value, code: &str, path: &str) {
    for target in FORMATS {
        let output = dir.join(target);
        fs::write(&output, b"prior output").unwrap();
        for dry in [true, false] {
            let result = compose(dir, spec, target, dry);
            let error = String::from_utf8_lossy(&result.stderr);
            assert!(
                result.status.code() == Some(1) && error.contains(code) && error.contains(path),
                "expected {code} at {path} ({target}, dry={dry}), got {:?} {error}",
                result.status.code()
            );
            assert_eq!(fs::read(&output).unwrap(), b"prior output");
        }
    }
}

const CELL: &str = "$.visuals[0].location.cell";

#[test]
fn an_unknown_table_id_is_refused() {
    let dir = workspace("unknown-table");
    let mut visual = image("v", "Photo", 0, 0, 0);
    visual["location"]["cell"]["table"] = json!("other");
    refused(
        &dir,
        &spec(vec![visual]),
        "invalid_location",
        &format!("{CELL}.table"),
    );
}

#[test]
fn a_table_id_used_twice_in_the_section_is_refused() {
    let dir = workspace("ambiguous-table");
    let mut spec = spec(vec![image("v", "Photo", 0, 0, 0)]);
    let blocks = spec["document"]["sections"][0]["blocks"]
        .as_array_mut()
        .unwrap();
    blocks.push(blocks[1].clone());
    refused(&dir, &spec, "ambiguous_location", &format!("{CELL}.table"));
}

#[test]
fn a_row_column_or_paragraph_outside_the_table_is_refused() {
    let dir = workspace("out-of-range");
    for (visual, field) in [
        (image("v", "Photo", 2, 0, 0), "row"),
        (image("v", "Photo", 0, 3, 0), "column"),
        (image("v", "Photo", 0, 0, 2), "paragraph"),
    ] {
        refused(
            &dir,
            &spec(vec![visual]),
            "invalid_location",
            &format!("{CELL}.{field}"),
        );
    }
}

#[test]
fn a_coordinate_covered_by_a_merge_names_the_starting_cell() {
    let dir = workspace("covered");
    let spec = spec(vec![image("v", "Photo", 1, 1, 0)]);
    refused(&dir, &spec, "covered_cell", CELL);
    refused(&dir, &spec, "row 1, column 0", CELL);
}

#[test]
fn an_image_wider_than_the_padded_cell_is_refused() {
    let dir = workspace("too-wide");
    // 6 mm left and 4 mm right padding leave 20 mm of the 30 mm column.
    let fit = |width: f64| {
        let mut visual = image("v", "Photo", 0, 0, 0);
        visual["width_mm"] = json!(width);
        let mut spec = spec(vec![visual]);
        spec["document"]["sections"][0]["blocks"][1]["rows"][0]["cells"][0]["padding_mm"] =
            json!([6, 4, 0, 0]);
        spec
    };
    for target in FORMATS {
        composed(&dir, &fit(20.0), target);
    }
    refused(&dir, &fit(20.1), "layout_overflow", "$.visuals[0].width_mm");
    // The file stores that room as 5669 HWPUNIT, a little less than 20 mm.
    refused(&dir, &fit(20.1), "layout_overflow", "exceeds the 19.999 mm");
    // Padding wider than the cell leaves an image block no width, not a negative one.
    let mut narrow = spec(vec![]);
    let table = &mut narrow["document"]["sections"][0]["blocks"][1];
    table["columns"] = json!([{"width_mm": 3}, {"width_mm": 30}, {"width_mm": 30}]);
    table["rows"][0]["cells"][0] = json!({"padding_mm": [2, 2, 0, 0], "blocks": [
        {"type": "image", "path": "photo.png", "width_mm": 2, "height_mm": 2}
    ]});
    refused(
        &dir,
        &narrow,
        "leaves no writable width",
        "image width exceeds available column width 0.000 mm",
    );
}

/// A spanned cell is as wide as its rounded columns (2 x 5669), one unit less than a 40 mm picture
/// (11339). The image block of the body and the picture placed by `visuals` allow the same unit.
#[test]
fn a_picture_is_fitted_to_a_spanned_cell_alike_in_both_forms() {
    let dir = workspace("spanned-width");
    let cell_width = 2 * hu(20.0);
    assert_eq!(hu(40.0), cell_width + 1);
    for (over, fits) in [(0, true), (1, true), (2, false)] {
        let width = f64::from(cell_width + over) * 25.4 / 7200.0;
        let mut visual = image("v", "Photo", 1, 0, 0);
        visual["width_mm"] = json!(width);
        let mut placed = spec(vec![visual]);
        let table = &mut placed["document"]["sections"][0]["blocks"][1];
        table["columns"] = json!([{"width_mm": 20}, {"width_mm": 20}, {"width_mm": 30}]);
        table["cell_defaults"] = json!({"padding_mm": [0, 0, 0, 0]});
        table["rows"][1]["cells"][0]["blocks"] = json!([text("")]);
        let mut block = placed["document"].clone();
        block["sections"][0]["blocks"][1]["rows"][1]["cells"][0]["blocks"] = json!([
            {"type": "image", "path": "photo.png", "width_mm": width, "height_mm": 12}
        ]);
        for (form, input) in [("visual", &placed), ("block", &block)] {
            for target in FORMATS {
                for dry in [true, false] {
                    let result = compose(&dir, input, target, dry);
                    let error = String::from_utf8_lossy(&result.stderr);
                    assert_eq!(
                        result.status.success(),
                        fits,
                        "{form}, {target}, {over} over, dry={dry}: {error}"
                    );
                    assert!(fits || error.contains("layout_overflow"), "{form}: {error}");
                }
            }
        }
    }
}

/// The exception: an image block in a table without any formatting, in a body of one column, keeps
/// the limit such specs always had, the body width. A 2.1 visual there is held to the cell.
#[test]
fn an_image_block_of_a_plain_table_is_held_to_the_body_width() {
    let dir = workspace("plain-table");
    let inside = 2 * hu(20.0) - 2 * i32::from(hwp_model::control::DEFAULT_CELL_MARGINS[0]);
    let mm = |units: i32| f64::from(units) * 25.4 / 7200.0;
    for (width, placed_fits, block_fits) in [
        (mm(inside + 1), true, true),
        (mm(inside + 2), false, true),
        // Wider than any body on the default page.
        (205.0, false, false),
    ] {
        let mut visual = image("v", "Photo", 1, 0, 0);
        visual["width_mm"] = json!(width);
        let mut placed = spec(vec![visual]);
        let table = &mut placed["document"]["sections"][0]["blocks"][1];
        table["columns"] = json!([{"width_mm": 20}, {"width_mm": 20}, {"width_mm": 30}]);
        table["rows"][1]["cells"][0]["blocks"] = json!([text("")]);
        let mut block = placed["document"].clone();
        block["sections"][0]["blocks"][1]["rows"][1]["cells"][0]["blocks"] = json!([
            {"type": "image", "path": "photo.png", "width_mm": width, "height_mm": 12}
        ]);
        for (form, input, fits) in [
            ("visual", &placed, placed_fits),
            ("block", &block, block_fits),
        ] {
            for target in FORMATS {
                for dry in [true, false] {
                    let result = compose(&dir, input, target, dry);
                    let error = String::from_utf8_lossy(&result.stderr);
                    let case = format!("{form}, {target}, {width} mm, dry={dry}: {error}");
                    assert_eq!(result.status.success(), fits, "{case}");
                    assert!(fits || error.contains("layout_overflow"), "{case}");
                }
            }
        }
    }
}

/// A cell that states no padding of its own has the table's, whatever the reader makes of the
/// table's value: the width check follows `Table::cell_margins`, not the stored cell bytes.
#[test]
fn the_padding_a_cell_inherits_counts_against_the_image() {
    let dir = workspace("inherited-padding");
    let sized = |width: f64, own: Option<Value>| {
        let mut visual = image("v", "Photo", 0, 0, 0);
        visual["width_mm"] = json!(width);
        let mut spec = spec(vec![visual]);
        let table = &mut spec["document"]["sections"][0]["blocks"][1];
        table["cell_defaults"] = json!({"padding_mm": [0, 0, 0, 0]});
        if let Some(padding) = own {
            table["cell_defaults"] = json!({"padding_mm": [2, 2, 1, 1]});
            table["rows"][0]["cells"][0]["padding_mm"] = padding;
        }
        spec
    };
    for target in FORMATS {
        let (document, _) = composed(&dir, &sized(10.0, None), target);
        let table = table(&document);
        let [left, right, ..] = table.cell_margins(&table.cells[0]);
        let usable =
            f64::from(table.cells[0].width.0 - i32::from(left) - i32::from(right)) * 25.4 / 7200.0;
        composed(&dir, &sized(usable - 0.05, None), target);
        refused(
            &dir,
            &sized(usable + 0.1, None),
            "layout_overflow",
            "$.visuals[0].width_mm",
        );
        // The cell's own zero padding leaves the whole column.
        composed(&dir, &sized(30.0, Some(json!([0, 0, 0, 0]))), target);
    }
}

#[test]
fn a_cell_location_takes_images_only_and_needs_version_2_1() {
    let dir = workspace("content");
    let mut visual = image("v", "Shape", 0, 0, 0);
    visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF"});
    refused(
        &dir,
        &spec(vec![visual]),
        "cell_location_requires_image",
        "$.visuals[0].content.type",
    );
    let mut old = spec(vec![image("v", "Photo", 0, 0, 0)]);
    old["version"] = json!("2.0");
    refused(&dir, &old, "cell_location_requires_v2_1", CELL);
}

/// The version and the content are wrong wherever the cell is, so one run reports them together
/// with a target that names nothing.
#[test]
fn an_unknown_cell_does_not_hide_a_wrong_version_or_content() {
    let dir = workspace("masked");
    let mut visual = image("v", "Shape", 0, 0, 0);
    visual["location"]["cell"]["table"] = json!("other");
    visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF"});
    let mut spec = spec(vec![visual]);
    spec["version"] = json!("2.0");
    refused(&dir, &spec, "invalid_location", &format!("{CELL}.table"));
    refused(&dir, &spec, "cell_location_requires_v2_1", CELL);
    refused(
        &dir,
        &spec,
        "cell_location_requires_image",
        "$.visuals[0].content.type",
    );
}

#[test]
fn a_location_names_either_a_body_paragraph_or_a_cell() {
    let dir = workspace("either");
    let mut both = image("v", "Photo", 0, 0, 0);
    both["location"]["paragraph"] = json!(0);
    refused(
        &dir,
        &spec(vec![both]),
        "exactly one of paragraph, cell, header and footer",
        "$.visuals[0].location",
    );
}

/// A cell index directly under `location` is an unknown field, whatever its value (#983). A wrong
/// value at the index itself still gets the index message.
#[test]
fn a_misplaced_cell_index_is_named_as_an_unknown_field() {
    let dir = workspace("misplaced");
    let mut misplaced = image("w", "Photo", 0, 1, 0);
    misplaced["location"]["row"] = json!(0);
    let misplaced = spec(vec![image("v", "Photo", 0, 0, 0), misplaced]);
    for cause in [
        "unknown field `row`",
        "expected one of `section`, `paragraph`, `cell`",
    ] {
        refused(&dir, &misplaced, cause, "$.visuals[1].location.row");
    }
    // A list may have one of these names, and its own error stays.
    let mut list = spec(vec![image("v", "Photo", 0, 0, 0)]);
    list["document"]["lists"] = json!({"paragraph": {"kind": "bullet"}});
    refused(
        &dir,
        &list,
        "missing field `levels`",
        "$.document.lists.paragraph",
    );
    // The hint belongs to the cell of a picture. A header, a footer and a list named `cell` have no
    // such index (#1039).
    let base = || spec(vec![image("v", "Photo", 0, 0, 0)]);
    for place in ["header", "footer"] {
        let mut frame = base();
        frame["document"]["sections"][0][place] = json!({"paragraph": 0});
        let path = format!("$.document.sections[0].{place}.paragraph");
        refused(&dir, &frame, "unknown field `paragraph`", &path);
    }
    let mut named = base();
    named["document"]["lists"] =
        json!({"cell": {"kind": "bullet", "levels": [{"marker": "-"}], "row": 0}});
    refused(
        &dir,
        &named,
        "unknown field `row`",
        "$.document.lists.cell.row",
    );
    let mut quoted = image("v", "Photo", 0, 0, 0);
    quoted["location"]["cell"]["row"] = json!("0");
    refused(
        &dir,
        &spec(vec![quoted]),
        "Expected an integer. Use a whole number, without quotes",
        "$.visuals[0].location.cell.row",
    );
}

/// One `hwp_compose` dry run over JSON-RPC: whether it is refused, and the text of the answer.
fn compose_over_mcp(dir: &Path, spec: &str) -> (bool, String) {
    let request = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"hwp_compose","arguments":{{"output":"mcp.hwpx","dry_run":true,"spec":{spec}}}}}}}"#
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    writeln!(
        child.stdin.take().unwrap(),
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2024-11-05","capabilities":{{}},"clientInfo":{{"name":"test","version":"0"}}}}}}
{{"jsonrpc":"2.0","method":"notifications/initialized"}}
{request}"#
    )
    .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    let answer = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|line| line["id"] == 2)
        .expect("an answer to the call");
    let refused = answer["result"]["isError"]
        .as_bool()
        .unwrap_or_else(|| panic!("no tool result: {answer}"));
    let text = answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text: {answer}"));
    (refused, text.to_owned())
}

/// Decision of #983, stated in `docs/manual/mcp-server.md`: a spec sent as an object is read with
/// the numbers of the JSON-RPC message, which are binary64. A fraction below that precision is gone
/// before the spec check, so only a spec sent as a string (or a file) is refused for it. A fraction
/// that binary64 holds is refused both ways.
#[test]
fn an_mcp_object_spec_has_the_number_precision_of_its_message() {
    const COLUMN: &str = "$.visuals[0].location.cell.column";
    let dir = workspace("mcp-fraction");
    let sent = spec(vec![image("v", "Photo", 0, 7777, 0)]).to_string();
    for (index, object_refused) in [("1.0000000000000001", false), ("1.5", true)] {
        assert_eq!(sent.matches("7777").count(), 1);
        let body = sent.replace("7777", index);
        let (refused, answer) = compose_over_mcp(&dir, &body);
        assert_eq!(refused, object_refused, "object {index}: {answer}");
        if refused {
            assert!(answer.contains(COLUMN), "{answer}");
        } else {
            let report: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(report["dry_run"], true, "{answer}");
            assert_eq!(report["visuals"][0]["id"], "v", "{answer}");
        }
        let (refused, answer) = compose_over_mcp(&dir, &json!(body).to_string());
        assert!(refused, "string {index}: {answer}");
        assert!(answer.contains(COLUMN), "{answer}");
    }
}

/// The picture goes to the named paragraph of the cell, not to its first one (#983).
#[test]
fn a_picture_at_a_later_cell_paragraph_stays_there() {
    let dir = workspace("later-paragraph");
    let mut spec = spec(vec![image("v", "Photo", 0, 1, 1)]);
    spec["document"]["sections"][0]["blocks"][1]["rows"][0]["cells"][1] =
        json!({"blocks": [text("Above"), text(""), text("Below")]});
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec, target);
        let paragraphs = cell(&document, 0, 1);
        assert_eq!(paragraphs.len(), 3, "{target}");
        assert_eq!(pictures(&paragraphs[1]).len(), 1, "{target}");
        for (index, kept) in [(0, "Above"), (2, "Below")] {
            assert!(paragraphs[index].controls.is_empty(), "{target}: {index}");
            assert_eq!(words(&paragraphs[index]), kept, "{target}");
        }
    }
}

/// Two visuals of one source hold one stream, as the asset budget counts it (#983).
#[test]
fn visuals_with_equal_bytes_share_one_stream() {
    let dir = workspace("shared-stream");
    fs::write(dir.join("copy.png"), PHOTO).unwrap();
    let mut copy = image("c", "Third", 0, 2, 0);
    copy["content"]["path"] = json!("copy.png");
    let spec = spec(vec![
        image("a", "First", 0, 0, 0),
        image("b", "Second", 0, 1, 0),
        copy,
    ]);
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec, target);
        let held = document
            .bin_streams
            .iter()
            .filter(|stream| stream.data == PHOTO)
            .count();
        assert_eq!(held, 1, "{target}");
        for (column, alt) in [(0, "First"), (1, "Second"), (2, "Third")] {
            let found = pictures(&cell(&document, 0, column)[0]);
            assert_eq!(found.len(), 1, "{target}: {alt}");
            assert_eq!(found[0].description.as_deref(), Some(alt), "{target}");
            assert_eq!(
                document.resolve_bin(&found[0].bin_ref),
                Some(PHOTO),
                "{target}: {alt}"
            );
        }
    }
}

#[test]
fn an_asset_outside_the_spec_directory_is_refused() {
    let dir = workspace("unsafe-asset");
    let mut visual = image("v", "Photo", 0, 0, 0);
    for path in ["../photo.png", "./photo.png", "photo.png/."] {
        visual["content"]["path"] = json!(path);
        refused(
            &dir,
            &spec(vec![visual.clone()]),
            "invalid_asset_path",
            "$.visuals[0].content.path",
        );
    }
    // A safe path that names no file fails while the picture is read, at the same place.
    let mut visual = image("v", "Photo", 0, 0, 0);
    visual["content"]["path"] = json!("missing.png");
    refused(
        &dir,
        &spec(vec![visual]),
        "asset_snapshot_missing",
        "$.visuals[0].content.path",
    );
}

/// Lay the reopened document out as `ahwp render` does, without new lines first, and return the first page, refusing cell overflow.
#[track_caller]
fn first_page(document: Document, target: &str) -> Vec<Item> {
    let mut fonts = hwp_render::FontStore::new_isolated();
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    let mut list = hwp_render::layout::layout_document(&document, &mut fonts, &mut issues);
    let report = issues.finish();
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.code == RenderIssueCode::TableCellContentOverflow),
        "{target}: {:?}",
        report.issues
    );
    list.pages.remove(0).items
}

/// The left and right edge of the only picture on the first page, and those of every cell outline
/// drawn around the middle of its left edge.
#[track_caller]
fn picture_and_outlines(document: Document, target: &str) -> ((f32, f32), Vec<(f32, f32)>) {
    let items = first_page(document, target);
    let found: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            Item::Image { x, y, w, h, .. } => Some((*x, x + w, y + h / 2.0)),
            _ => None,
        })
        .collect();
    let [(left, right, middle)] = found[..] else {
        panic!("{target}: one picture expected, found {}", found.len());
    };
    let outlines: Vec<_> = items
        .iter()
        .filter_map(|item| match item {
            Item::Path { commands, .. } => {
                let (xs, ys): (Vec<f32>, Vec<f32>) = commands
                    .iter()
                    .filter_map(|command| match command {
                        PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => Some((*x, *y)),
                        _ => None,
                    })
                    .unzip();
                let least = |v: &[f32]| v.iter().copied().fold(f32::INFINITY, f32::min);
                let most = |v: &[f32]| v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (least(&xs) <= left
                    && left <= most(&xs)
                    && least(&ys) <= middle
                    && middle <= most(&ys))
                .then(|| (least(&xs), most(&xs)))
            }
            _ => None,
        })
        .collect();
    assert!(
        !outlines.is_empty(),
        "{target}: no outline around the picture"
    );
    ((left, right), outlines)
}

/// A picture as wide as its merged cell allows ends before the right border drawn for the cell.
#[test]
fn a_picture_in_a_merged_cell_renders_inside_its_border() {
    let dir = workspace("merged-render");
    let mut wide = image("wide", "Wide photo", 1, 0, 0);
    wide["width_mm"] = json!(56);
    let mut spec = spec(vec![wide]);
    // The picture has the paragraph to itself (text beside it is #977).
    spec["document"]["sections"][0]["blocks"][1]["rows"][1]["cells"][0]["blocks"] =
        json!([text("")]);
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec, target);
        let ((_, right), outlines) = picture_and_outlines(document, target);
        for (_, border) in outlines {
            assert!(
                right <= border,
                "{target}: the picture ends at {right}, past the border at {border}"
            );
        }
    }
}

/// No cell of this table stands alone in a column: the widths of the merged cells place the border
/// of the second row at 90 mm, and a picture as wide as its first cell allows ends before it (#978).
#[test]
fn a_border_only_merged_cells_place_is_drawn_at_its_stored_width() {
    let dir = workspace("merged-only");
    let mut wide = image("wide", "Wide photo", 1, 0, 0);
    wide["width_mm"] = json!(86);
    let mut spec = spec(vec![wide]);
    let merged = |span: usize, value: &str| json!({"col_span": span, "blocks": [text(value)]});
    let table = &mut spec["document"]["sections"][0]["blocks"][1];
    table["columns"] = [20, 20, 50, 10, 20, 20]
        .map(|width| json!({"width_mm": width}))
        .to_vec()
        .into();
    table["rows"] = json!([
        {"cells": [merged(2, "A"), merged(2, "B"), merged(2, "C")]},
        {"cells": [merged(3, ""), merged(3, "D")]}
    ]);
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec, target);
        let ((_, right), outlines) = picture_and_outlines(document, target);
        for (left, border) in outlines {
            let width = border - left;
            assert!(
                (width - hu(90.0) as f32 / 100.0).abs() < 0.1,
                "{target}: the cell is drawn {width} pt wide"
            );
            assert!(
                right <= border,
                "{target}: the picture ends at {right}, past the border at {border}"
            );
        }
    }
}

/// The row grows with its picture, and the picture stays inside its cell.
#[test]
fn a_picture_that_fits_renders_inside_its_cell() {
    let dir = workspace("render");
    let spec = spec(vec![
        image("one", "First photo", 0, 0, 0),
        image("two", "Second photo", 0, 1, 0),
    ]);
    for target in FORMATS {
        let (document, _) = composed(&dir, &spec, target);
        let mut boxes: Vec<_> = first_page(document, target)
            .iter()
            .filter_map(|item| match item {
                Item::Image { x, w, h, .. } => Some((*x, *w, *h)),
                _ => None,
            })
            .collect();
        boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(boxes.len(), 2, "{target}");
        for (_, w, h) in &boxes {
            assert!((w - hu(18.0) as f32 / 100.0).abs() < 0.1, "{target}: {w}");
            assert!((h - hu(12.0) as f32 / 100.0).abs() < 0.1, "{target}: {h}");
        }
        let step = boxes[1].0 - boxes[0].0;
        assert!(
            (step - hu(30.0) as f32 / 100.0).abs() < 0.1,
            "{target}: the pictures are one column apart: {step}"
        );
    }
}

/// The published example composes to both formats with every picture in the cell it names.
#[test]
fn the_example_places_every_picture_in_its_cell() {
    let dir = workspace("example");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/document-spec-v2");
    let spec: Value =
        serde_json::from_slice(&fs::read(examples.join("cell-images.json")).unwrap()).unwrap();
    for target in FORMATS {
        composed(&dir, &spec, target);
        let document = cat(&dir, target);
        for visual in spec["visuals"].as_array().unwrap() {
            let at = &visual["location"]["cell"];
            let index = |field: &str| at[field].as_u64().unwrap() as u16;
            let paragraphs = cell(&document, index("row"), index("column"));
            let found = pictures(&paragraphs[0]);
            assert_eq!(found.len(), 1, "{target} {}", visual["id"]);
            assert_eq!(found[0].description.as_deref(), visual["alt"].as_str());
        }
    }
}

/// The published schema and the compiler agree on which locations a visual may state.
#[test]
fn the_schema_accepts_the_locations_the_compiler_takes() {
    let load = |name: &str| -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas")
            .join(name);
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    };
    let v1 = "document-spec-v1.schema.json";
    let registry = jsonschema::Registry::new()
        .add(
            format!("https://hwp-cli.staix.net/schemas/{v1}"),
            jsonschema::Resource::from_contents(load(v1)),
        )
        .unwrap()
        .prepare()
        .unwrap();
    let schema = jsonschema::options()
        .with_registry(&registry)
        .build(&load("document-spec-v2.schema.json"))
        .unwrap();

    let in_cell = spec(vec![image("v", "Photo", 0, 0, 0)]);
    let mut in_body = in_cell.clone();
    in_body["visuals"][0]["location"] = json!({"section": 0, "paragraph": 1});
    let mut both = in_cell.clone();
    both["visuals"][0]["location"]["paragraph"] = json!(1);
    let mut null = in_cell.clone();
    null["visuals"][0]["location"]["paragraph"] = Value::Null;
    let mut neither = in_cell.clone();
    neither["visuals"][0]["location"] = json!({"section": 0});
    let mut shape = in_cell.clone();
    shape["visuals"][0]["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF"});
    let mut old = in_cell.clone();
    old["version"] = json!("2.0");

    let dir = workspace("schema");
    for (name, spec, accepted) in [
        ("cell", in_cell, true),
        ("body", in_body, true),
        ("both", both, false),
        ("null paragraph", null, false),
        ("neither", neither, false),
        ("shape in a cell", shape, false),
        ("cell in 2.0", old, false),
    ] {
        assert_eq!(schema.is_valid(&spec), accepted, "schema: {name}");
        let output = compose(&dir, &spec, "out.hwpx", true);
        assert_eq!(output.status.success(), accepted, "compose: {name}");
    }
}

/// A tag anywhere in a YAML spec, which JSON has no form for, does not hide its version from the
/// command.
#[test]
fn a_tagged_yaml_spec_keeps_its_version() {
    let dir = workspace("tagged-yaml");
    let mut body = spec(vec![image("v", "Photo", 0, 0, 0)]);
    body["visuals"][0]["location"] = json!({"section": 0, "paragraph": 0});
    let plain = serde_yaml::to_string(&body).unwrap();
    let tagged = plain.replacen("  location:\n", "  location: !at\n", 1);
    assert_ne!(tagged, plain);
    for input in [tagged, format!("!spec\n{plain}")] {
        fs::write(dir.join("input.yaml"), &input).unwrap();
        for target in FORMATS {
            let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                .current_dir(&*dir)
                .args(["compose", "input.yaml", "--report", "-o", target])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{target}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}
