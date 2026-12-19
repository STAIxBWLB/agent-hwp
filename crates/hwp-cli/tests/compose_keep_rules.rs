//! DocumentSpec pagination (#884). Fixed row minima and explicit lines force the
//! boundaries. No assertion depends on the width of a particular glyph.
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("keep", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

#[track_caller]
fn ok(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = run(dir, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn read(dir: &Path, name: &str) -> Document {
    let file = dir.join(name);
    if name.ends_with(".hwp") {
        hwp5::read_document(&file).unwrap().document
    } else {
        hwpx::read_document(&file).unwrap().document
    }
}

#[track_caller]
fn compose(dir: &Path, spec: &Value, name: &str) -> Document {
    fs::write(dir.join("in.json"), spec.to_string()).unwrap();
    ok(dir, &["compose", "in.json", "-o", name]);
    read(dir, name)
}

fn para(s: &str) -> Value {
    json!({"type":"paragraph","runs":[{"type":"text","text":s}]})
}

fn table(height: u32) -> Value {
    json!({"type":"table","columns":[{"width_mm":45}],
      "rows":[{"height_mm":height,"cells":[{"blocks":[para("Row")]}]}]})
}

fn short_page(blocks: Value) -> Value {
    json!({"version":"1.0","page":{"width_mm":100,"height_mm":120},
        "styles":{"spacer":{"spacing_after_pt":85}},
        "sections":[{"blocks":blocks}]})
}

fn spacer() -> Value {
    let mut p = para("Before");
    p["style"] = json!("spacer");
    p
}

fn layout(dir: &Path, file: &str) -> Value {
    ok(
        dir,
        &[
            "render",
            file,
            "-o",
            "out.pdf",
            "--layout-json",
            "layout.json",
        ],
    );
    serde_json::from_slice(&fs::read(dir.join("layout.json")).unwrap()).unwrap()
}

fn rows<'a>(layout: &'a Value, kind: &str, indices: &str) -> Vec<(u64, &'a Value)> {
    layout["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| {
            let number = page["page"].as_u64().unwrap();
            page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |row| (number, row))
        })
        .filter(|(_, row)| {
            row["kind"] == kind && row["id"].as_str().unwrap().split_once('.').unwrap().1 == indices
        })
        .collect()
}

fn pages(layout: &Value, index: usize) -> Vec<u64> {
    rows(layout, "para", &format!("0.{index}"))
        .into_iter()
        .map(|(page, _)| page)
        .collect()
}

fn flags(doc: &Document, index: usize) -> (bool, bool) {
    let p = &doc.sections[0].paragraphs[index];
    let s = &doc.header.para_shapes[p.para_shape.0 as usize];
    (s.keep_with_next(), s.keep_lines())
}

#[test]
fn inherited_flags_and_explicit_false_round_trip_independently() {
    let dir = workspace("inherit");
    let mut spec = short_page(json!([
        {"type":"paragraph","style":"inherited","runs":[]},
        {"type":"paragraph","style":"inherited","keep_with_next":false,"runs":[]},
        {"type":"paragraph","style":"child","keep_lines":false,"runs":[]},
        {"type":"paragraph","keep_with_next":true,"runs":[]},para("End")]));
    spec["styles"] = json!({"base":{"keep_with_next":true,"keep_lines":true},
        "inherited":{"based_on":"base"},"child":{"based_on":"base","keep_with_next":false}});
    for file in ["flags.hwpx", "flags.hwp"] {
        let doc = compose(&dir, &spec, file);
        assert_eq!(
            (1..=5).map(|i| flags(&doc, i)).collect::<Vec<_>>(),
            [
                (true, true),
                (false, true),
                (false, false),
                (true, false),
                (false, false)
            ],
            "{file}"
        );
    }
}

#[test]
fn a_table_host_has_its_own_keep_bit_and_moves_with_the_signature() {
    let dir = workspace("host");
    let mut cut = para("Cut");
    cut["keep_with_next"] = json!(true);
    let mut reply = table(22);
    reply["keep_with_next"] = json!(true);
    let mut spec = short_page(json!([spacer(), cut, reply, para("Sign")]));
    for file in ["reply.hwpx", "reply.hwp"] {
        spec["styles"]["spacer"]["spacing_after_pt"] = json!(85);
        let doc = compose(&dir, &spec, file);
        for i in 1..=4 {
            assert_eq!(
                flags(&doc, i),
                (matches!(i, 2 | 3), false),
                "{file} paragraph {i}"
            );
        }
        let Control::Table(t) = &doc.sections[0].paragraphs[3].controls[0] else {
            panic!("missing table")
        };
        for p in t.cells.iter().flat_map(|c| &c.paragraphs) {
            assert!(!doc.header.para_shapes[p.para_shape.0 as usize].keep_with_next());
        }
        for (gap, page) in [(85, 2), (0, 1)] {
            spec["styles"]["spacer"]["spacing_after_pt"] = json!(gap);
            if gap == 0 {
                compose(&dir, &spec, file);
            }
            let l = layout(&dir, file);
            assert_eq!(pages(&l, 1), [1]);
            for i in 2..=4 {
                assert_eq!(pages(&l, i), [page], "{file} paragraph {i}");
            }
            assert_eq!(
                rows(&l, "table", "0.3.0")
                    .iter()
                    .map(|(p, _)| *p)
                    .collect::<Vec<_>>(),
                [page]
            );
        }
    }
}

// Exercise the layout failure independently of the new compose syntax using #568.
#[test]
fn existing_keep_bit_moves_the_heading_to_the_inline_table() {
    let dir = workspace("layout");
    let spec = short_page(json!([spacer(), para("Heading"), table(22), para("After")]));
    fs::write(dir.join("ops.json"),json!([{"op":"keep_together","address":{"at":{"section":0,"paragraph":2}},"keep_with_next":true}]).to_string()).unwrap();
    for ext in ["hwpx", "hwp"] {
        let base = format!("base.{ext}");
        let out = format!("kept.{ext}");
        compose(&dir, &spec, &base);
        let before = layout(&dir, &base);
        assert_eq!(pages(&before, 2), [1]);
        assert_eq!(pages(&before, 3), [2]);
        ok(&dir, &["edit", &base, "--ops", "ops.json", "-o", &out]);
        assert!(flags(&read(&dir, &out), 2).0);
        let after = layout(&dir, &out);
        assert_eq!(
            pages(&after, 2),
            [2],
            "{ext}: heading must follow its table"
        );
        assert_eq!(pages(&after, 3), [2]);
    }
}

#[test]
fn keep_lines_moves_one_multiline_paragraph_and_respects_hard_breaks() {
    let dir = workspace("lines");
    let mut p = para("A");
    p["keep_lines"] = json!(true);
    for label in ["B", "C", "D", "E"] {
        let runs = p["runs"].as_array_mut().unwrap();
        runs.push(json!({"type":"line_break"}));
        runs.push(json!({"type":"text","text":label}));
    }
    let spec = short_page(json!([spacer(), p]));
    for file in ["lines.hwpx", "lines.hwp"] {
        compose(&dir, &spec, file);
        assert_eq!(pages(&layout(&dir, file), 2), [2], "{file}");
        for kind in ["page", "column", "section"] {
            let mut heading = para("Start");
            heading["keep_with_next"] = json!(true);
            let spec = short_page(json!([heading,{"type":"break","kind":kind},para("End")]));
            let doc = compose(&dir, &spec, file);
            if kind == "section" {
                assert_eq!(doc.sections.len(), 2);
            } else {
                let bit = if kind == "page" { 4 } else { 8 };
                assert_ne!(doc.sections[0].paragraphs[2].header.break_type & bit, 0);
                let l = layout(&dir, file);
                assert_eq!(pages(&l, 1), [1]);
                assert_eq!(pages(&l, 3), [2]);
            }
        }
    }
}

#[test]
fn a_group_taller_than_an_empty_page_reports_its_segment_before_publication() {
    let dir = workspace("overflow");
    let mut p = para("Attachment");
    p["keep_with_next"] = json!(true);
    p["keep_lines"] = json!(true);
    let spec = short_page(json!(vec![p; 18]));
    for file in ["oversize.hwpx", "oversize.hwp"] {
        fs::write(dir.join("in.json"), spec.to_string()).unwrap();
        fs::write(dir.join(file), "prior").unwrap();
        for dry in [true, false] {
            let mut args = vec!["compose", "in.json", "-o", file];
            if dry {
                args.push("--dry-run");
            }
            let out = run(&dir, &args);
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1));
            assert!(
                err.contains("keep_group_too_tall") && err.contains("sections[0].paragraphs[1]"),
                "{err}"
            );
            assert_eq!(fs::read(dir.join(file)).unwrap(), b"prior");
        }
    }
}

#[test]
fn placement_is_local_then_document_then_inline_and_omission_is_stable() {
    let dir = workspace("precedence");
    for default in [None, Some("inline"), Some("floating")] {
        let mut t = table(10);
        t["placement"] = json!("floating");
        let mut u = table(10);
        u["placement"] = json!("inline");
        let wrap = |spec: Value| match default {
            Some(d) => json!({"version":"2.0","tables":{"placement":d},"document":spec}),
            None => spec,
        };
        let spec = wrap(short_page(json!([t, u, table(10)])));
        for ext in ["hwpx", "hwp"] {
            let name = format!("out.{ext}");
            let doc = compose(&dir, &spec, &name);
            let placements: Vec<_> = doc.sections[0]
                .paragraphs
                .iter()
                .flat_map(|p| &p.controls)
                .filter_map(|c| match c {
                    Control::Table(t) => Some(t.placement.as_ref().unwrap().treat_as_char),
                    _ => None,
                })
                .collect();
            assert_eq!(placements, [false, true, default != Some("floating")]);
            let base = wrap(short_page(json!([table(10)])));
            compose(&dir, &base, &name);
            let mut explicit = table(10);
            explicit["placement"] = json!(default.unwrap_or("inline"));
            let other = format!("explicit.{ext}");
            compose(&dir, &wrap(short_page(json!([explicit]))), &other);
            assert_eq!(
                fs::read(dir.join(&name)).unwrap(),
                fs::read(dir.join(&other)).unwrap()
            );
        }
    }
}

#[test]
fn floating_host_cannot_bind_a_signature_to_a_continuation() {
    let dir = workspace("refuse");
    let mut t = table(12);
    t["keep_with_next"] = json!(true);
    let spec = json!({"version":"2.0","tables":{"placement":"floating"},"document":short_page(json!([t,para("Sign")]))});
    fs::write(dir.join("in.json"), spec.to_string()).unwrap();
    let out = run(&dir, &["compose", "in.json", "-o", "out.hwp"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unsupported_native") && stderr.contains("blocks[0].keep_with_next"),
        "{stderr}"
    );
    assert!(!dir.join("out.hwp").exists());
}
