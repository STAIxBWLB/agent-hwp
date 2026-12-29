//! Native DocumentSpec v1 grids, including the literal-slot HWPX workflow (#878).

#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_render::{FontStore, RenderIssueAccumulator, display::Item};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use temp_path::TempPath;

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("t8", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {} {}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    out.stdout
}

fn read(dir: &Path, file: &str) -> Value {
    serde_json::from_slice(&run(dir, &["cat", file, "--format", "json"])).unwrap()
}

fn compose(dir: &Path, spec: &Value, file: &str) -> Value {
    fs::write(dir.join("in.json"), spec.to_string()).unwrap();
    run(dir, &["compose", "in.json", "-o", file]);
    read(dir, file)
}

fn tables(doc: &Value) -> Vec<&Value> {
    doc["sections"][0]["paragraphs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["controls"].as_array().unwrap())
        .filter_map(|ctrl| ctrl.get("Table"))
        .collect()
}

fn fill<'a>(doc: &'a Value, cell: &Value) -> &'a Value {
    &doc["header"]["border_fills"][cell["border_fill"].as_u64().unwrap() as usize - 1]
}

fn cell_text(cell: &Value) -> String {
    cell["paragraphs"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|para| para["chars"].as_array().unwrap())
        .filter_map(|c| c["Text"].as_str())
        .collect()
}

fn check(dir: &Path, file: &str) {
    run(dir, &["validate", file]);
    run(dir, &["lint", "--strict", file]);
    run(
        dir,
        &[
            "render", file, "--pages", "1", "--dpi", "144", "-o", "page.png",
        ],
    );
    // Check actual raster paint independently of glyphs and system font choice.
    let page = image::open(dir.join("page.png")).unwrap().into_rgb8();
    let shade = if file.starts_with("grid.") {
        [0xaa, 0xbb, 0xcc]
    } else {
        [0xd2, 0xed, 0xe4]
    };
    for rgb in [shade, [0x12, 0x6b, 0x58]] {
        assert!(
            page.pixels().any(|pixel| pixel.0 == rgb),
            "{file}: missing {rgb:?}"
        );
    }
}

fn document(table: Value) -> Value {
    json!({"version":"1.0", "sections":[{"blocks":[table]}]})
}

#[test]
fn published_schema_accepts_the_examples_and_rejects_invalid_cell_fields() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/document-spec-v1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .build(&schema)
        .unwrap();
    for example in [
        include_str!("../../../examples/document-spec-v1/table-formatting.yaml"),
        include_str!("../../../examples/document-spec-v1/table-blank.yaml"),
        include_str!("../../../examples/document-spec-v1/table-spans.json"),
    ] {
        let spec: Value = serde_yaml::from_str(example).unwrap();
        assert!(
            validator.is_valid(&spec),
            "table example failed the v1 schema"
        );
    }
    for invalid in [
        json!({"fill":"blue"}),
        json!({"borders":{"top":{"style":"solid","width_mm":0.18}}}),
        json!({"padding_mm":[0,1]}),
        json!({"vertical_align":"center"}),
        json!({"unsupported":true}),
    ] {
        let spec = document(json!({"type":"table","columns":[{"width_mm":40}],
            "rows":[{"cells":[invalid]}]}));
        assert!(!validator.is_valid(&spec), "accepted {invalid}");
    }
}

#[test]
fn styled_header_round_trips_and_legacy_grid_is_byte_stable() {
    let dir = workspace("grid");
    let mut spec = document(json!({
        "type":"table","columns":[{"width_mm":40},{"width_mm":60}],
        "rows":[{"cells":[{"row_span":2},{"blocks":[
            {"type":"paragraph","runs":[{"type":"text","text":"body"}]}]}]},{"cells":[{}]}]
    }));
    // Compare on the same host: native line caches can depend on local fonts.
    let mut explicit = spec.clone();
    explicit["sections"][0]["blocks"][0]["cell_defaults"] = json!({
        "fill":"none","vertical_align":"middle",
        "borders":{"bottom":{"style":"solid","width_mm":0.12,"color":"#000000"}}
    });
    for ext in ["hwp", "hwpx"] {
        let old = format!("old.{ext}");
        let defaults = format!("defaults.{ext}");
        compose(&dir, &spec, &old);
        compose(&dir, &explicit, &defaults);
        assert!(
            fs::read(dir.join(old)).unwrap() == fs::read(dir.join(defaults)).unwrap(),
            "explicit default formatting changed legacy {ext} bytes"
        );
        // One line of text, not the sum of the rows: a single-row cell sizes each of them.
        let doc = compose(&dir, &spec, &format!("label.{ext}"));
        assert_eq!(tables(&doc)[0]["cells"][0]["height"], 1700, "{ext}");
    }
    let table = &mut spec["sections"][0]["blocks"][0];
    table["rows"] = json!([
      {"height_mm":12,"header":true, "cell_defaults":{"fill":"#AABBCC","vertical_align":"middle",
      "borders":{"left":{"style":"none"},"right":{"style":"none"},"bottom":{"style":"solid","width_mm":0.5,"color":"#126B58"}}},
      "cells":[{},{}]},
      {"cells":[{"fill":"none","vertical_align":"bottom"},{}]}]);
    table["align"] = json!("center");
    table["outer_margin_mm"] = json!([1, 2, 3, 4]);
    table["cell_defaults"] = json!({"fill":"#EECCBB","vertical_align":"top","padding_mm":3});
    for file in ["grid.hwpx", "grid.hwp"] {
        let doc = compose(&dir, &spec, file);
        let t = tables(&doc)[0];
        let c = &t["cells"];
        assert_eq!(t["placement"]["out_margins"], json!([283, 567, 850, 1134]));
        assert_eq!(t["placement"]["horz_align"], 1);
        assert_eq!(t["attr"].as_u64().unwrap() & 4, 4);
        assert_eq!(c[0]["list_attr"].as_u64().unwrap() & 0x40060, 0x40020);
        assert_eq!(c[0]["height"], 3402);
        assert_eq!(c[0]["margins"], json!([850, 850, 850, 850]));
        assert_eq!(c[0]["border_fill"], c[1]["border_fill"]);
        let header = fill(&doc, &c[0]);
        assert_eq!(header["bg_color"], 0xCCBBAA);
        assert_eq!(header["sides"][0]["line_type"], 0);
        assert_eq!(header["sides"][1]["line_type"], 0);
        assert_eq!(
            header["sides"][3],
            json!({"line_type":1,"width":7,"color":0x586B12})
        );
        assert_eq!(fill(&doc, &c[2])["sides"][2], header["sides"][3]);
        assert!(fill(&doc, &c[2])["bg_color"].is_null());
        assert_eq!(fill(&doc, &c[3])["bg_color"], 0xBBCCEE);
        assert_eq!(c[2]["list_attr"].as_u64().unwrap() & 0x60, 64);
        assert_eq!(c[3]["list_attr"].as_u64().unwrap() & 0x60, 0);
        check(&dir, file);
    }
}

#[test]
fn invalid_formats_and_rows_without_anchors_name_the_path() {
    let dir = workspace("bad");
    let mut spec =
        document(json!({"type":"table","columns":[{"width_mm":30}],"rows":[{"cells":[{}]}]}));
    for (cell, suffix) in [
        (json!({"fill":"red"}), "fill"),
        (json!({"vertical_align":"center"}), "vertical_align"),
        (json!({"padding_mm":16}), "padding_mm"),
        (
            json!({"borders":{"left":{"style":"faint","width_mm":0.1,"color":"#000000"}}}),
            "borders.left.style",
        ),
        (
            json!({"borders":{"right":{"style":"solid","width_mm":0.18,"color":"#000000"}}}),
            "borders.right.width_mm",
        ),
        (
            json!({"borders":{"top":{"style":"solid","width_mm":0.1,"color":"123"}}}),
            "borders.top.color",
        ),
    ] {
        spec["sections"][0]["blocks"][0]["rows"][0]["cells"][0] = cell;
        refused(
            &dir,
            &spec,
            &format!("$.sections[0].blocks[0].rows[0].cells[0].{suffix}"),
        );
    }
    spec["sections"][0]["blocks"][0]["rows"] = json!([{"cells":[{}]}]);
    for (field, value, suffix) in [
        ("align", json!("justify"), "align"),
        (
            "outer_margin_mm",
            json!([1, -1, 2, 3]),
            "outer_margin_mm[1]",
        ),
        (
            "cell_defaults",
            json!({"fill":"wrong"}),
            "cell_defaults.fill",
        ),
    ] {
        let mut bad = spec.clone();
        bad["sections"][0]["blocks"][0][field] = value;
        refused(&dir, &bad, &format!("$.sections[0].blocks[0].{suffix}"));
    }
    spec["sections"][0]["blocks"][0]["rows"] = json!([{"cells":[{}]},{"header":true,"cells":[{}]}]);
    refused(&dir, &spec, "$.sections[0].blocks[0].rows[1].header");
    spec["sections"][0]["blocks"][0]["rows"] = json!([{"height_mm":-1,"cells":[{}]}]);
    refused(&dir, &spec, "$.sections[0].blocks[0].rows[0].height_mm");
    spec["sections"][0]["blocks"][0]["rows"] = json!([{"cells":[{"row_span":2}]},{"cells":[]}]);
    refused(&dir, &spec, "$.sections[0].blocks[0].rows[1]");
}

fn refused(dir: &Path, spec: &Value, path: &str) {
    fs::write(dir.join("bad.json"), spec.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(["compose", "bad.json", "-o", "bad.hwpx", "--report"])
        .output()
        .unwrap();
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(1), "{report}");
    assert!(report.contains(path), "expected {path} in {report}");
    assert!(!dir.join("bad.hwpx").exists());
}

#[test]
fn approval_and_purchase_grids_preserve_caller_values() {
    let dir = workspace("forms");
    fs::write(
        dir.join("form.yaml"),
        include_str!("../../../examples/document-spec-v1/table-formatting.yaml"),
    )
    .unwrap();
    for file in ["form.hwpx", "form.hwp"] {
        run(&dir, &["compose", "form.yaml", "-o", file]);
        let doc = read(&dir, file);
        let ts = tables(&doc);
        assert_eq!(ts.len(), 3);
        assert_eq!(ts[0]["placement"]["horz_align"], 2, "{file}");
        let contents = |t: &Value| {
            t["cells"]
                .as_array()
                .unwrap()
                .iter()
                .map(cell_text)
                .collect::<Vec<_>>()
        };
        assert_eq!(contents(ts[0]), ["담당", "검토", "승인", "", "", ""]);
        assert_eq!(contents(ts[1]), ["신청일", "2026-12-18", "재고 수량", "0"]);
        assert_eq!(
            contents(ts[2]),
            [
                "품목",
                "수량",
                "단가",
                "금액",
                "실습 교재",
                "12",
                "18,000",
                "216,000",
                "필기구",
                "12",
                "3,000",
                "36,000",
                "합계",
                "252,000"
            ]
        );
        let cells = &ts[2]["cells"];
        assert_eq!(cells[12]["col_span"], 3);
        assert_eq!(cells[13]["col"], 3);
        assert_eq!(cells[4]["margins"], json!([567, 567, 283, 283]));
        assert_ne!(
            fill(&doc, &ts[0]["cells"][0])["bg_color"],
            fill(&doc, &cells[0])["bg_color"]
        );
        for i in [7, 11, 13] {
            let id = cells[i]["paragraphs"][0]["para_shape"].as_u64().unwrap() as usize;
            assert_eq!(
                (doc["header"]["para_shapes"][id]["attr1"].as_u64().unwrap() >> 2) & 7,
                2
            );
        }
        check(&dir, file);
    }
}

#[test]
fn fill_keeps_the_native_grid_and_literal_cell_coordinates() {
    let dir = workspace("fill");
    fs::write(
        dir.join("blank.yaml"),
        include_str!("../../../examples/document-spec-v1/table-blank.yaml"),
    )
    .unwrap();
    let data = include_str!("../../../examples/document-spec-v1/table-values.json");
    fs::write(dir.join("data.json"), data).unwrap();
    let values: Value = serde_json::from_str(data).unwrap();
    run(&dir, &["compose", "blank.yaml", "-o", "a.hwpx"]);
    let before = read(&dir, "a.hwpx");
    let slots: Value = serde_json::from_slice(&run(&dir, &["slots", "a.hwpx", "--json"])).unwrap();
    let names = slots["placeholders"].as_array().unwrap();
    assert_eq!(names.len(), 3);
    for key in values.as_object().unwrap().keys() {
        assert!(names.iter().any(|s| s["name"] == *key));
    }
    run(
        &dir,
        &["fill", "a.hwpx", "--data", "data.json", "-o", "b.hwpx"],
    );
    let after = read(&dir, "b.hwpx");
    let a = &tables(&before)[0]["cells"];
    let b = &tables(&after)[0]["cells"];
    assert_eq!(a.as_array().unwrap().len(), 9);
    assert_eq!(b.as_array().unwrap().len(), 9);
    for i in 0..9 {
        for field in ["row", "col", "row_span", "col_span", "list_attr", "margins"] {
            assert_eq!(a[i][field], b[i][field]);
        }
        assert_eq!(fill(&before, &a[i]), fill(&after, &b[i]));
        if i != 4 {
            assert_eq!(cell_text(&a[i]), cell_text(&b[i]));
        }
    }
    assert_eq!(cell_text(&b[4]), values["표2-11"].as_str().unwrap());
    let text = String::from_utf8(run(&dir, &["cat", "b.hwpx"])).unwrap();
    assert!(
        text.contains("교육 물품 신청서")
            && text.contains("수업 시작 전까지 준비")
            && !text.contains("{{")
    );
    check(&dir, "b.hwpx");
}

#[test]
fn floating_headers_repeat_with_spans_and_body_paint_appears_once() {
    let dir = workspace("repeat");
    for merged in [false, true] {
        let mut rows = if merged {
            vec![
                json!({"header":true,"height_mm":10,"cells":[{"row_span":2,"fill":"#123456"},{"col_span":2,"fill":"#234567"}]}),
                json!({"header":true,"height_mm":10,"cells":[{"fill":"#345678"},{"fill":"#456789"}]}),
            ]
        } else {
            vec![json!({"header":true,"height_mm":10,"cells":[{"fill":"#123456"},{},{}]})]
        };
        for i in 1..=16 {
            rows.push(json!({"height_mm":25,"cells":[{"fill":format!("#AA00{i:02X}")},{},{}]}));
        }
        let body = document(
            json!({"type":"table","columns":[{"width_mm":30},{"width_mm":40},{"width_mm":40}],"rows":rows}),
        );
        let spec = json!({"version":"2.0","document":body,"tables":{"placement":"floating"}});
        for file in ["rows.hwpx", "rows.hwp"] {
            let doc = compose(&dir, &spec, file);
            let t = tables(&doc)[0];
            // CELL splitting can carry the empty tail of a tall body row under the next header.
            assert_eq!(t["attr"].as_u64().unwrap() & 7, 0b101, "{file}");
            assert_eq!(t["cells"][0]["row_span"], if merged { 2 } else { 1 });
            let output = dir.join(file);
            let native = if file.ends_with("hwpx") {
                hwpx::read_document(&output).unwrap().document
            } else {
                hwp5::read_document(&output).unwrap().document
            };
            let layout = hwp_render::layout::layout_document(
                &native,
                &mut FontStore::new(),
                &mut RenderIssueAccumulator::new(),
            );
            // Empty cells with fixed minima isolate the pagination and paint checks from fonts.
            let mut colors = Vec::new();
            for page in &layout.pages {
                let page_fills = page
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Rect { fill, .. } => Some(*fill),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if page_fills.iter().any(|c| c & 0xffff == 0xaa) {
                    for header in if merged {
                        &[0x563412, 0x674523, 0x785634, 0x896745][..]
                    } else {
                        &[0x563412][..]
                    } {
                        assert_eq!(
                            page_fills.iter().filter(|c| *c == header).count(),
                            1,
                            "{file} header {header:x}"
                        );
                    }
                }
                colors.extend(page_fills);
            }
            assert!(colors.iter().filter(|c| **c == 0x563412).count() >= 2);
            for i in 1..=16 {
                assert_eq!(
                    colors.iter().filter(|c| **c == (i << 16 | 0xaa)).count(),
                    1,
                    "{file} row {i}"
                );
            }
        }
    }
}

#[test]
fn merged_label_tiles_and_twelve_month_strip_keep_independent_fills() {
    let dir = workspace("spans");
    let mut spec: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/table-spans.json"
    ))
    .unwrap();
    for ext in ["hwpx", "hwp"] {
        let file = format!("mix.{ext}");
        let doc = compose(&dir, &spec, &file);
        let ts = tables(&doc);
        let a = &ts[0]["cells"];
        assert_eq!(a[0]["row_span"], 2);
        for (index, side) in [(0, 1), (1, 0), (2, 0)] {
            assert_eq!(fill(&doc, &a[index])["sides"][side]["line_type"], 3);
        }
        let tiles = ts[1]["cells"].as_array().unwrap();
        assert_eq!(tiles.len(), 4);
        for (tile, expected) in tiles.iter().zip([
            "12.50 kg순중량",
            "3.25 kg포장재",
            "15.75 kg총중량",
            "20.00 kg허용량",
        ]) {
            assert_eq!(cell_text(tile), expected);
            assert!(
                tile["paragraphs"][0]["chars"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|ch| ch["CharCtrl"] == 10)
            );
            assert!(
                tile["paragraphs"][0]["char_shape_runs"]
                    .as_array()
                    .unwrap()
                    .len()
                    >= 2
            );
        }
        let paired = &ts[3]["cells"];
        assert_eq!(paired[0]["row_span"], 2);
        assert_eq!(paired[1]["col_span"], 2);
        assert_eq!(paired[1]["margins"], json!([850, 850, 850, 850]));
        let edge = &fill(&doc, &paired[1])["sides"][3];
        assert_eq!(edge, &json!({"line_type":1,"width":7,"color":0x586B12}));
        for i in [2, 3] {
            assert_eq!(edge, &fill(&doc, &paired[i])["sides"][2]);
        }
        check(&dir, &file);
        let strip = &ts[2]["cells"];
        assert_eq!(strip.as_array().unwrap().len(), 12);
        for i in 0..12 {
            assert_eq!(
                fill(&doc, &strip[i])["bg_color"].as_u64(),
                (2..6).contains(&i).then_some(0xBB9955)
            );
        }
        spec["sections"][0]["blocks"][2]["rows"][0]["cells"][4]["fill"] = json!("#FFCC00");
        let edited = compose(&dir, &spec, &format!("edit.{ext}"));
        let updated = &tables(&edited)[2]["cells"];
        for i in 0..12 {
            assert_eq!(fill(&doc, &strip[i]) == fill(&edited, &updated[i]), i != 4);
        }
        spec["sections"][0]["blocks"][2]["rows"][0]["cells"][4]["fill"] = json!("#5599BB");
    }
}

#[test]
fn insertion_and_template_expansion_share_formatting() {
    let dir = workspace("reuse");
    let table = json!({"type":"table","columns":[{"width_mm":30}],
        "rows":[{"cells":[{"fill":"#098765","borders":{"top":{"style":"double"},"bottom":{"style":"dashed"}}}]}]});
    let base = document(json!({"type":"paragraph","runs":[{"type":"text","text":"Anchor"}]}));
    let ops = json!([{"op":"insert_blocks","address":{"at":{"section":0,"paragraph":1}},"position":"after","blocks":[table]}]);
    let template = json!({"version":"1.0","variables":{},"source":{"mode":"compose","document":document(table)}});
    fs::write(dir.join("ops.json"), ops.to_string()).unwrap();
    fs::write(dir.join("t.json"), template.to_string()).unwrap();
    fs::write(dir.join("data.json"), r#"{"version":"1.0","values":{}}"#).unwrap();
    for ext in ["hwpx", "hwp"] {
        let input = format!("a.{ext}");
        let inserted = format!("b.{ext}");
        let expanded = format!("c.{ext}");
        compose(&dir, &base, &input);
        run(
            &dir,
            &["edit", &input, "--ops", "ops.json", "-o", &inserted],
        );
        run(
            &dir,
            &["template", "t.json", "--data", "data.json", "-o", &expanded],
        );
        for file in [inserted, expanded] {
            let doc = read(&dir, &file);
            let style = fill(&doc, &tables(&doc)[0]["cells"][0]);
            assert_eq!(style["bg_color"], 0x658709);
            assert_eq!(style["sides"][2]["line_type"], 8);
            assert_eq!(style["sides"][3]["line_type"], 2);
        }
    }
}

fn padding_spec() -> Value {
    document(json!({
        "type":"table", "columns":[{"width_mm":35},{"width_mm":35},{"width_mm":35}],
        "cell_defaults":{"padding_mm":1},
        "rows":[
            {"header":true,"cells":[{},{"padding_mm":3},{"padding_mm":1}]},
            {"cell_defaults":{"padding_mm":2},"cells":[{},{"padding_mm":0},{"padding_mm":1}]}
        ]
    }))
}

fn assert_padding(doc: &Value) {
    let table = tables(doc)[0];
    assert_eq!(table["inner_margins"], json!(vec![283; 4]));
    for (index, (units, owned)) in [
        (283, false),
        (850, true),
        (283, false),
        (567, true),
        (0, true),
        (283, false),
    ]
    .into_iter()
    .enumerate()
    {
        let cell = &table["cells"][index];
        let attr = cell["list_attr"].as_u64().unwrap();
        assert_eq!(attr & 0x10000 != 0, owned, "cell {index} own-margin bit");
        assert_eq!(attr & 0x40060, if index < 3 { 0x40020 } else { 0x20 });
        assert_eq!(
            cell["margins"],
            json!(vec![units; 4]),
            "cell {index} margins"
        );
    }
}

#[test]
fn hwpx_marks_only_overrides_and_carries_them_into_hwp() {
    use std::io::Read;
    let dir = workspace("margin-x");
    let doc = compose(&dir, &padding_spec(), "margin.hwpx");
    let file = dir.join("margin.hwpx");
    let mut zip = zip::ZipArchive::new(fs::File::open(&file).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let flags: Vec<_> = xml
        .split("<hp:tc ")
        .skip(1)
        .map(|tc| {
            let (attrs, _) = tc.split_once('>').unwrap();
            let (_, value) = attrs.split_once("hasMargin=\"").unwrap();
            value.split_once('"').unwrap().0
        })
        .collect();
    assert_eq!(flags, ["0", "1", "0", "1", "1", "0"]);
    assert_padding(&doc);
    let native = hwpx::read_document(&file).unwrap().document;
    hwp5::write::write_document(&native, &dir.join("converted.hwp"), &Default::default()).unwrap();
    assert_padding(&read(&dir, "converted.hwp"));
}

#[test]
fn hwp_marks_only_overrides_and_carries_them_into_hwpx() {
    let dir = workspace("margin-b");
    assert_padding(&compose(&dir, &padding_spec(), "margin.hwp"));
    let native = hwp5::read_document(&dir.join("margin.hwp"))
        .unwrap()
        .document;
    hwpx::write::write_document(&native, &dir.join("converted.hwpx")).unwrap();
    assert_padding(&read(&dir, "converted.hwpx"));
}

#[test]
fn unflagged_raw_margins_are_ignored_in_cat_and_preview() {
    let dir = workspace("inherited");
    let mut source = hwp_convert::from_markdown("| A | B |\n|---|---|\n| C | D |\n");
    let table = first_table_mut(&mut source);
    table.inner_margins = [510, 510, 141, 141];
    table.cells[0].list_attr &= !0x10000;
    table.cells[0].margins = [2835, 510, 1417, 141];
    hwpx::write::write_document(&source, &dir.join("raw.hwpx")).unwrap();
    hwp5::write::write_document(&source, &dir.join("raw.hwp"), &Default::default()).unwrap();
    for file in ["raw.hwpx", "raw.hwp"] {
        let doc = read(&dir, file);
        let t = tables(&doc)[0];
        assert_eq!(t["cells"][0]["margins"], t["inner_margins"], "{file}");
    }
    // Use empty cells so only the flag can change the minimum painted row height.
    let table = first_table_mut(&mut source);
    assert_eq!(table.cells[0].margins, [2835, 510, 1417, 141]);
    assert_eq!(table.cell_margins(&table.cells[0]), table.inner_margins);
    for cell in &mut table.cells {
        cell.paragraphs.clear();
        cell.height = hwp_model::HwpUnit(1700);
    }
    table.cells[0].margins[2] = 5000;
    let row_height = |doc: &hwp_model::Document| {
        let layout = hwp_render::layout::layout_document(
            doc,
            &mut FontStore::new(),
            &mut RenderIssueAccumulator::new(),
        );
        layout.pages[0]
            .items
            .iter()
            .find_map(|item| match item {
                Item::Rect { h, .. } => Some(*h),
                _ => None,
            })
            .expect("shaded header row")
    };
    let inherited = row_height(&source);
    first_table_mut(&mut source).cells[0].list_attr |= 0x10000;
    assert!(row_height(&source) > inherited);
}

fn first_table_mut(doc: &mut hwp_model::Document) -> &mut hwp_model::Table {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            hwp_model::Control::Table(t) => Some(t),
            _ => None,
        })
        .unwrap()
}

#[test]
fn refusals_explain_inherited_padding_and_covered_row_repairs() {
    let dir = workspace("advice");
    let mut spec = document(json!({"type":"table","columns":[{"width_mm":3}],
        "rows":[{"cells":[{"fill":"#FFCC00"}]}]}));
    refused(&dir, &spec, "inherited default");
    refused(&dir, &spec, "widen");
    spec["sections"][0]["blocks"][0]["cell_defaults"] = json!({"padding_mm":2});
    refused(
        &dir,
        &spec,
        "$.sections[0].blocks[0].cell_defaults.padding_mm",
    );
    spec["sections"][0]["blocks"][0]["rows"][0]["cell_defaults"] = json!({"padding_mm":3});
    refused(
        &dir,
        &spec,
        "$.sections[0].blocks[0].rows[0].cell_defaults.padding_mm",
    );
    let covered = document(json!({"type":"table","columns":[{"width_mm":30}],
        "rows":[{"cells":[{"row_span":2}]},{"cells":[]}]}));
    refused(&dir, &covered, "shorten");
    refused(&dir, &covered, "drop");
}
