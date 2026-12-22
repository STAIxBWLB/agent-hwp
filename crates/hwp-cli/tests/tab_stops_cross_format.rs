//! Independent HWP5 and HWPX expectations from the Hangul Save As probes in #896.

#[path = "common/fixture_skip.rs"]
mod fixture_skip;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, HwpChar, Paragraph, RawEntry, TabDef, TabItem};
use std::{fs, path::Path, process::Command};
use temp_path::TempPath;

const KINDS: [&str; 4] = ["LEFT", "RIGHT", "CENTER", "DECIMAL"];
const LEADERS: [&str; 12] = [
    "NONE",
    "SOLID",
    "DOT",
    "DASH",
    "DASH_DOT",
    "DASH_DOT_DOT",
    "LONG_DASH",
    "CIRCLE",
    "DOUBLE_SLIM",
    "SLIM_THICK",
    "THICK_SLIM",
    "SLIM_THICK_SLIM",
];

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("ahwp-tabs", name);
    fs::create_dir(&dir).unwrap();
    dir
}

fn stop(kind: u8, fill: u8) -> TabDef {
    TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 30_000,
            kind,
            fill,
        }],
    }
}

fn record(pos: i32, kind: u8, fill: u8) -> RawEntry {
    let mut data = vec![0, 0, 0, 0, 1, 0, 0, 0];
    data.extend_from_slice(&pos.to_le_bytes());
    data.extend_from_slice(&[kind, fill, 0, 0]);
    RawEntry {
        data,
        children: Vec::new(),
    }
}

fn prepend_tab(p: &mut Paragraph) {
    let index = p
        .chars
        .iter()
        .position(|c| matches!(c, HwpChar::Text(_)))
        .unwrap();
    p.chars.insert(
        index,
        HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::TAB,
            payload: vec![0; 12],
        },
    );
}

fn probe() -> Document {
    let mut doc = hwp_convert::from_markdown("After");
    prepend_tab(&mut doc.sections[0].paragraphs[0]);
    doc.header.tab_stops = vec![stop(0, 0)];
    doc.header.tab_defs.clear();
    doc
}

// Each paragraph references a separate one-stop definition. The last id also
// occurs in a cell, so using the body's default id in nested lists is visible.
fn matrix() -> Document {
    let mut doc =
        hwp_convert::from_markdown(&("After\n\n".repeat(48) + "| Cell |\n| --- |\n| Value |\n"));
    doc.header.tab_defs.clear();
    doc.header.tab_stops.clear();
    let paras = &mut doc.sections[0].paragraphs;
    for (id, p) in paras[..48].iter_mut().enumerate() {
        let mut shape = doc.header.para_shapes[p.para_shape.0 as usize].clone();
        shape.tab_def_id = id as u16;
        p.para_shape.0 = doc.header.para_shapes.len() as u16;
        doc.header.para_shapes.push(shape);
        doc.header
            .tab_stops
            .push(stop((id / 12) as u8, (id % 12) as u8));
        prepend_tab(p);
    }
    let last = paras[47].para_shape;
    let cell = paras
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(&mut t.cells[0].paragraphs[0]),
            _ => None,
        })
        .unwrap();
    cell.para_shape = last;
    prepend_tab(cell);
    doc
}

fn check_references(doc: &Document) {
    let paras = &doc.sections[0].paragraphs;
    let cell = paras
        .iter()
        .flat_map(|p| &p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(&t.cells[0].paragraphs[0]),
            _ => None,
        })
        .unwrap();
    for (index, p) in paras[..48].iter().chain([cell]).enumerate() {
        let id = index.min(47);
        assert!(
            p.chars
                .iter()
                .any(|c| matches!(c, HwpChar::InlineCtrl { code: 9, .. })),
            "missing tab at {index}"
        );
        let shape = &doc.header.para_shapes[p.para_shape.0 as usize];
        assert_eq!(usize::from(shape.tab_def_id), id, "paragraph {index}");
        assert_eq!(
            doc.header.tab_stops[id],
            stop((id / 12) as u8, (id % 12) as u8),
            "id {id}"
        );
    }
}

fn hwp(doc: &Document, dest: &Path) -> Document {
    hwp5::write_document(doc, dest, &Default::default()).unwrap();
    hwp5::read_document(dest).unwrap().document
}

fn check_records(doc: &Document) {
    assert_eq!(
        doc.header.tab_defs.len(),
        48,
        "each modeled id needs its own TAB_DEF"
    );
    for (id, raw) in doc.header.tab_defs.iter().enumerate() {
        assert_eq!(
            *raw,
            record(60_000, (id / 12) as u8, (id % 12) as u8),
            "raw id {id}"
        );
    }
}

fn xml(file: &Path, name: &str) -> String {
    hwpx::HwpxPackage::open(file)
        .unwrap()
        .read_entry_string(name)
        .unwrap()
}

fn check_header(file: &Path) {
    let header = xml(file, "Contents/header.xml");
    let defs: Vec<_> = header.split("<hh:tabPr ").skip(1).collect();
    assert_eq!(defs.len(), 48);
    for (id, def) in defs.iter().enumerate() {
        let kind = KINDS[id / 12];
        let leader = LEADERS[id % 12];
        let pair = format!(
            r#"<hh:tabItem pos="30000" type="{kind}" leader="{leader}" unit="HWPUNIT"/></hp:case><hp:default><hh:tabItem pos="60000" type="{kind}" leader="{leader}"/></hp:default>"#
        );
        assert!(
            def.starts_with(&format!(r#"id="{id}""#)) && def.contains(&pair),
            "tabPr {id} expected {pair}, got {def}"
        );
    }
}

#[test]
fn hwpx_to_hwp5_to_hwpx_writes_all_referenced_records() {
    let dir = workspace("xml-first");
    let file = dir.join("source.hwpx");
    hwpx::write_document(&matrix(), &file).unwrap();
    let from_xml = hwpx::read_document(&file).unwrap().document;
    let from_binary = hwp(&from_xml, &dir.join("middle.hwp"));
    check_records(&from_binary);
    check_references(&from_binary);
    let result = dir.join("out.hwpx");
    hwpx::write_document(&from_binary, &result).unwrap();
    check_header(&result);
    check_references(&hwpx::read_document(&result).unwrap().document);
}

#[test]
fn hwp5_to_hwpx_to_hwp5_uses_hwpunit_in_the_model() {
    let dir = workspace("binary-first");
    let mut source = matrix();
    source.header.tab_defs = (0..48).map(|id| record(60_000, id / 12, id % 12)).collect();
    let from_binary = hwp(&source, &dir.join("source.hwp"));
    assert_eq!(
        from_binary.header.tab_stops[0].items[0].pos, 30_000,
        "TAB_DEF is twice HWPUNIT"
    );
    check_references(&from_binary);
    let middle = dir.join("middle.hwpx");
    hwpx::write_document(&from_binary, &middle).unwrap();
    check_header(&middle);
    let from_xml = hwpx::read_document(&middle).unwrap().document;
    check_references(&from_xml);
    let result = hwp(&from_xml, &dir.join("out.hwp"));
    check_records(&result);
    check_references(&result);
}

#[test]
fn leader_names_decode_independently_of_the_writer() {
    for (fill, name) in LEADERS.iter().enumerate() {
        let src = format!(
            r#"<hh:head><hh:tabProperties itemCnt="1"><hh:tabPr id="0"><hh:tabItem pos="30000" type="LEFT" leader="{name}"/></hh:tabPr></hh:tabProperties></hh:head>"#
        );
        let (header, _) = hwpx::read::header::parse_header(&src).unwrap();
        assert_eq!(header.tab_stops[0], stop(0, fill as u8), "{name}");
    }
}

#[test]
fn both_switch_branches_use_the_measured_leader_names() {
    let file = TempPath::new("ahwp-tabs", "header.hwpx");
    hwpx::write_document(&matrix(), &file).unwrap();
    check_header(&file);
}

#[test]
fn inline_leaders_are_the_fill_byte_in_body_and_cell() {
    let file = TempPath::new("ahwp-tabs", "inline.hwpx");
    hwpx::write_document(&matrix(), &file).unwrap();
    let section = xml(&file, "Contents/section0.xml");
    let tabs: Vec<_> = section
        .split("<hp:tab ")
        .skip(1)
        .map(|s| s.split_once("/>").unwrap().0)
        .collect();
    assert_eq!(tabs.len(), 49);
    for (index, tab) in tabs.iter().enumerate() {
        let id = index.min(47);
        assert!(
            tab.contains(&format!(r#"leader="{}" type="{}""#, id % 12, 1 + id / 12)),
            "inline {index}: {tab}"
        );
    }
}

#[test]
fn raw_records_win_per_id_and_new_ids_are_encoded() {
    let mut doc = probe();
    let mut original = record(60_001, 0, 0);
    original.data[15] = 7;
    doc.header.tab_defs.push(original.clone());
    doc.header.tab_stops[0] = stop(2, 3);
    doc.header.tab_stops.push(stop(1, 11));
    doc.header.para_shapes[0].tab_def_id = 1;
    let result = hwp(&doc, &TempPath::new("ahwp-tabs", "mixed.hwp"));
    assert_eq!(result.header.tab_defs, [original, record(60_000, 1, 11)]);
    assert_eq!(result.header.tab_stops, [stop(0, 0), stop(1, 11)]);
}

#[test]
fn raw_render_fallback_uses_the_same_units_as_the_model() {
    let mut doc = probe();
    let p = &doc.sections[0].paragraphs[0];
    let expected = hwp_render::tab::tab_stops(&doc, p);
    assert_eq!(expected[0].pos_pt, 300.0);
    doc.header.tab_stops.clear();
    doc.header.tab_defs.push(record(60_001, 0, 0));
    assert_eq!(hwp_render::tab::tab_stops(&doc, p), expected);
}

fn post_tab_x(file: &Path) -> f64 {
    let json = file.with_extension("json");
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("render")
        .arg(file)
        .arg("-o")
        .arg(file.with_extension("svg"))
        .arg("--layout-json")
        .arg(&json)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let layout: serde_json::Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
    // Only text after a leading tab contributes to the paragraph's ink box.
    layout["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| page["rows"].as_array().unwrap())
        .find(|row| row["kind"] == "para")
        .unwrap()["box"]["x0"]
        .as_f64()
        .unwrap()
}

#[test]
fn layout_json_agrees_on_the_post_tab_text_origin() {
    let dir = workspace("geometry");
    let mut doc = probe();
    let xml = dir.join("xml.hwpx");
    hwpx::write_document(&doc, &xml).unwrap();
    doc.header.tab_defs.push(record(60_000, 0, 0));
    let binary = dir.join("binary.hwp");
    hwp5::write_document(&doc, &binary, &Default::default()).unwrap();
    let x = post_tab_x(&xml);
    let y = post_tab_x(&binary);
    assert!((x - y).abs() <= 0.1, "HWPX {x} pt versus HWP5 {y} pt");
}

#[test]
fn mixed_merge_keeps_each_paragraph_on_its_own_stop() {
    let first = probe();
    let mut second = probe();
    second.header.tab_stops[0] = stop(1, 2);
    second.header.tab_defs.push(record(60_000, 1, 2));
    second.header.tab_defs[0].data[8] += 1; // Odd native position, same HWPUNIT.
    for (a, b) in [(&first, &second), (&second, &first)] {
        let merged = hwp_convert::document_merge::merge_documents(&[a.clone(), b.clone()])
            .unwrap()
            .document;
        let last = &merged.sections[1].paragraphs[0];
        assert_eq!(
            merged.header.para_shapes[last.para_shape.0 as usize].tab_def_id, 1,
            "the second definition follows the first even without a raw prefix"
        );
        let result = hwp(&merged, &TempPath::new("ahwp-tabs", "merge.hwp"));
        let binary_id = usize::from(a.header.tab_defs.is_empty());
        assert_eq!(result.header.tab_defs[binary_id], second.header.tab_defs[0]);
        assert_eq!(
            result.header.tab_stops,
            [a.header.tab_stops[0].clone(), b.header.tab_stops[0].clone()]
        );
    }
}

#[test]
fn measured_stops_match_in_both_hangul_saves() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    for probe in ["kinds", "leaders"] {
        let stem = format!("gt882-tab-{probe}-hangul-saveas");
        let bin = root.join(format!("hwp5/{stem}.hwp"));
        let xml = root.join(format!("hwpx/{stem}.hwpx"));
        if fixture_skip::fixture_missing(&bin) || fixture_skip::fixture_missing(&xml) {
            continue;
        }
        let stops = |doc: Document| {
            doc.header
                .tab_stops
                .into_iter()
                .flat_map(|t| t.items)
                .collect::<Vec<_>>()
        };
        let binary = stops(hwp5::read_document(&bin).unwrap().document);
        let package = stops(hwpx::read_document(&xml).unwrap().document);
        assert_eq!(binary.len(), 10);
        assert_eq!(binary, package, "{probe}");
        assert!(binary.iter().all(|item| item.pos == 30_000));
    }
}

#[test]
fn missing_tab_ids_receive_empty_definitions() {
    let mut doc = probe();
    doc.header.para_shapes[0].tab_def_id = 5;
    let result = hwp(&doc, &TempPath::new("ahwp-tabs", "sparse.hwp"));
    assert_eq!(result.header.tab_defs.len(), 6);
    assert_eq!(result.header.tab_stops[0], stop(0, 0));
    assert_eq!(result.header.tab_stops[5], TabDef::default());
}

#[test]
fn unrepresentable_stops_are_refused_before_writing() {
    for limit in ["position", "count"] {
        let mut doc = probe();
        let items = &mut doc.header.tab_stops[0].items;
        if limit == "position" {
            items[0].pos = i32::MAX;
        } else {
            items.resize(usize::from(u16::MAX) + 1, items[0]);
        }
        let file = TempPath::new("ahwp-tabs", &format!("{limit}.hwp"));
        let result = hwp5::write_document(&doc, &file, &Default::default());
        assert!(result.is_err(), "unrepresentable tab {limit} must fail");
        assert!(!file.exists());
    }
}

#[test]
fn omitted_tab_table_verifies_like_the_native_defaults() {
    let dir = workspace("omitted-table");
    let input = dir.join("in.hwpx");
    let output = dir.join("out.hwp");
    hwpx::write_document(&hwp_convert::from_markdown("Probe"), &input).unwrap();
    let name = "Contents/header.xml";
    let mut header = xml(&input, name);
    let start = header.find("<hh:tabProperties ").unwrap();
    let end = header.find("</hh:tabProperties>").unwrap() + "</hh:tabProperties>".len();
    header.replace_range(start..end, "");
    hwpx::patch::replace_entry(&input, name, header.as_bytes()).unwrap();
    let source = hwpx::read_document(&input).unwrap().document;
    assert!(source.header.tab_stops.is_empty() && source.header.tab_defs.is_empty());

    let edit = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("edit")
        .arg(&input)
        .args(["--set-meta", "title=Probe", "-o"])
        .arg(&output)
        .arg("--verify")
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "omitted tabProperties must verify: {}",
        String::from_utf8_lossy(&edit.stderr)
    );
    let h = hwp5::read_document(&output).unwrap().document.header;
    assert!(hwp5::write::is_materialized_default_tab_defs(
        &h.tab_defs,
        &h.tab_stops
    ));
}

#[test]
fn empty_native_tab_record_survives_write_and_mixed_merge() {
    use hwp5::record::{RecordNode, tag};
    // Build the input independently of the writer under test. The parser retains
    // the zero-length payload even though its modeled view is an empty definition.
    let mappings = RecordNode {
        tag: tag::ID_MAPPINGS,
        data: [vec![0; 40], 1u32.to_le_bytes().to_vec()].concat(),
        children: vec![RecordNode {
            tag: tag::TAB_DEF,
            data: vec![],
            children: vec![],
        }],
    };
    let (parsed, _) = hwp5::doc_info::parse_doc_info(&[mappings]);
    let mut native = probe();
    native.header.tab_defs = parsed.tab_defs;
    native.header.tab_stops = parsed.tab_stops;
    assert_eq!(native.header.tab_defs, [RawEntry::default()]);
    let dir = workspace("empty-native");
    let saved = hwp(&native, &dir.join("native.hwp"));
    assert_eq!(
        saved.header.tab_defs, native.header.tab_defs,
        "a parsed zero-length TAB_DEF must remain byte-identical"
    );

    let mut modeled = probe();
    modeled.header.tab_stops.push(TabDef::default());
    let merged = hwp_convert::document_merge::merge_documents(&[modeled, native])
        .unwrap()
        .document;
    let saved = hwp(&merged, &dir.join("merged.hwp"));
    assert_eq!(saved.header.tab_defs[0], record(60_000, 0, 0));
    assert_eq!(saved.header.tab_defs[1].data, [0; 8]);
    assert_eq!(saved.header.tab_defs[2], RawEntry::default());
}

#[test]
fn excessive_tab_count_explains_how_to_fit_the_record() {
    let mut doc = probe();
    let items = &mut doc.header.tab_stops[0].items;
    items.resize(usize::from(u16::MAX) + 1, items[0]);
    let file = TempPath::new("ahwp-tabs", "excessive-count.hwp");
    let error = hwp5::write_document(&doc, &file, &Default::default())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("65535") && error.contains("줄여"),
        "name the limit and tell the user to reduce the tab count: {error}"
    );
    assert!(!file.exists());
}

#[test]
fn verified_metadata_edit_preserves_a_representable_stop() {
    let dir = workspace("edit");
    let source = dir.join("source.hwpx");
    let output = dir.join("edited.hwp");
    let mut doc = hwp_convert::from_markdown("Baseline input.");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![stop(1, 2)];
    hwpx::write_document(&doc, &source).unwrap();
    let edit = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("edit")
        .arg(&source)
        .args(["--set-meta", "title=t", "--verify", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "a representable tab must verify: {}",
        String::from_utf8_lossy(&edit.stderr)
    );
    let result = hwp5::read_document(&output).unwrap().document;
    assert_eq!(result.header.tab_defs, [record(60_000, 1, 2)]);
    assert_eq!(result.header.tab_stops, [stop(1, 2)]);
}

#[test]
fn paper_build_writes_the_right_equation_stop_in_native_units() {
    use hwp_cli::paper_map::{PaperMap, PaperRole};
    let dir = workspace("paper");
    let mut doc = hwp_convert::from_markdown("Layout");
    let mut sample = doc.sections[0].paragraphs[0].clone();
    sample.controls.clear();
    sample
        .chars
        .retain(|c| !matches!(c, HwpChar::ExtCtrl { .. }));
    doc.header.styles = vec![hwp_model::Style {
        name: "Layout".into(),
        ..Default::default()
    }];
    for &role in PaperRole::ALL {
        let mut p = sample.clone();
        p.style = hwp_model::StyleId(doc.header.styles.len() as u16);
        doc.header.styles.push(hwp_model::Style {
            name: serde_json::to_value(role).unwrap().as_str().unwrap().into(),
            para_shape: p.para_shape,
            char_shape: p.char_shape_runs[0].1,
            ..Default::default()
        });
        doc.sections[0].paragraphs.push(p);
    }
    hwp5::write_document(&doc, &dir.join("template.hwp"), &Default::default()).unwrap();
    fs::write(
        dir.join("paper.md"),
        "---\ntitle: Tabs\nauthors:\n  - name: Example\n---\n# Methods\n\n$$x = 1$$ {#eq:one}\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["paper", "inspect", "template.hwp", "-o", "map.json"]);
    let map: PaperMap = serde_json::from_slice(&fs::read(dir.join("map.json")).unwrap()).unwrap();
    let page = map.sections[0].page.unwrap();
    let width = page.width.0 - page.margin_left.0 - page.margin_right.0 - page.gutter.0;
    run(&[
        "paper",
        "build",
        "--template",
        "template.hwp",
        "--map",
        "map.json",
        "--from",
        "paper.md",
        "--math",
        "latex",
        "-o",
        "out.hwp",
    ]);
    let out = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    let equation = out.sections[0]
        .paragraphs
        .iter()
        .find(|p| {
            p.controls
                .iter()
                .any(|c| matches!(c, Control::Generic(g) if g.equation.is_some()))
        })
        .unwrap();
    let id = out.header.para_shapes[equation.para_shape.0 as usize].tab_def_id as usize;
    assert_eq!(
        out.header.tab_defs[id],
        record(2 * width, 1, 0),
        "equation TAB_DEF uses half-HWPUNIT"
    );
    assert_eq!(out.header.tab_stops[id].items[0].pos, width);
}
