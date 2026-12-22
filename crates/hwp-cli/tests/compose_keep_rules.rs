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
        {"type":"paragraph","style":"inherited","runs":[{"type":"text","text":"A"}]},
        {"type":"paragraph","style":"inherited","keep_with_next":false,"runs":[{"type":"text","text":"A"}]},
        {"type":"paragraph","style":"child","keep_lines":false,"runs":[{"type":"text","text":"A"}]},
        {"type":"paragraph","keep_with_next":true,"runs":[{"type":"text","text":"A"}]},para("End")]));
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
    let edit = json!([{
        "op":"keep_together",
        "address":{"at":{"section":0,"paragraph":2}},
        "keep_with_next":true
    }]);
    fs::write(dir.join("ops.json"), edit.to_string()).unwrap();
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

fn validate(dir: &Path, file: &str) {
    ok(dir, &["validate", file]);
    ok(dir, &["lint", "--strict", file]);
}

fn add_line(block: &mut Value, text: &str) {
    let runs = block["runs"].as_array_mut().unwrap();
    runs.push(json!({"type":"line_break"}));
    runs.push(json!({"type":"text","text":text}));
}

#[test]
fn official_reply_keeps_the_closing_lines_and_lets_the_body_continue() {
    let dir = workspace("official");
    let sample: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/official-reply.json"
    ))
    .unwrap();
    for file in ["letter.hwpx", "letter.hwp"] {
        for count in [0, 28, 70] {
            let mut spec = sample.clone();
            let blocks = &mut spec["sections"][0]["blocks"];
            if count > 0 {
                add_line(&mut blocks[0], "자료 담당 부서");
            }
            for i in 0..count {
                add_line(&mut blocks[3], &format!("사진 {i:03}"));
            }
            let document = compose(&dir, &spec, file);
            validate(&dir, file);
            let l = layout(&dir, file);
            let closing = pages(&l, 7);
            assert_eq!(closing.len(), 1);
            for i in 8..=10 {
                assert_eq!(pages(&l, i), closing, "{file} {i}");
            }
            if count == 0 {
                assert_eq!(closing, [1]);
            }
            if count == 28 {
                assert!(closing[0] > 1, "closing group should move: {file}");
            }
            if count == 70 {
                assert!(pages(&l, 4).len() > 1);
            }
            let paras = &document.sections[0].paragraphs;
            assert_eq!(paras.len(), 11);
            let body = paras[4].plain_text();
            for i in 0..count {
                assert_eq!(body.matches(&format!("사진 {i:03}")).count(), 1);
            }
            for (i, key) in [
                (7, "전시 사진 목록"),
                (8, "자료 이용 안내"),
                (9, "끝."),
                (10, "솔빛문화센터장"),
            ] {
                assert_eq!(paras[i].plain_text().matches(key).count(), 1);
            }
        }
        let mut overflow = sample.clone();
        for i in 0..50 {
            add_line(
                &mut overflow["sections"][0]["blocks"][6],
                &format!("붙임 {i}"),
            );
        }
        fs::write(dir.join("in.json"), overflow.to_string()).unwrap();
        let out = run(&dir, &["compose", "in.json", "-o", file]);
        assert!(String::from_utf8_lossy(&out.stderr).contains("keep_group_too_tall"));
    }
}

fn cell_y(layout: &Value, cell: usize) -> (f64, f64) {
    let entries = rows(layout, "cell", &format!("0.2.0.{cell}"));
    assert_eq!(entries.len(), 1);
    let b = &entries[0].1["box"];
    (b["y0"].as_f64().unwrap(), b["y1"].as_f64().unwrap())
}

// Use only pre-#884 syntax so this reaches the cell geometry assertion even
// before paragraph keeps and local placement are supported.
#[test]
fn saved_hard_breaks_do_not_push_task_text_into_the_following_row() {
    let dir = workspace("breaks");
    let mut spec: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/minutes.json"
    ))
    .unwrap();
    spec["styles"]["heading"]
        .as_object_mut()
        .unwrap()
        .remove("keep_with_next");
    let table = &mut spec["sections"][0]["blocks"][1];
    table.as_object_mut().unwrap().remove("placement");
    let task = &mut table["rows"][1]["cells"][1]["blocks"][0];
    *task = para("A");
    for label in ["B", "C", "D", "E", "F"] {
        add_line(task, label);
    }
    let legacy = json!({"version":"2.0","tables":{"placement":"floating"},"document":spec});
    compose(&dir, &legacy, "breaks.hwp");
    let l = layout(&dir, "breaks.hwp");
    let (_, end) = cell_y(&l, 4);
    let (next, _) = cell_y(&l, 6);
    assert!(
        next >= end - 1.0,
        "task ends at {end}, next row starts at {next}"
    );
}

// Hancom Office 12.30 renders the strip and final grid at 182.2 and 208.3 pt.
// The explicit break in each metric cell makes the grid taller than its object.
#[test]
fn grown_inline_table_keeps_the_host_spacing_in_hwpx() {
    let dir = workspace("table-spans");
    let spec = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/table-spans.json"
    ))
    .unwrap();
    compose(&dir, &spec, "spans.hwpx");
    let page = layout(&dir, "spans.hwpx");
    let top = |id| {
        let tables = rows(&page, "table", id);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].0, 1);
        tables[0].1["box"]["y0"].as_f64().unwrap()
    };
    let (strip, grid) = (top("0.3.0"), top("0.4.0"));
    assert!(
        (strip - 182.2).abs() <= 1.0 && (grid - 208.3).abs() <= 1.0,
        "expected strip at 182.2 pt and grid at 208.3 pt within 1 pt, got {strip:.2} and {grid:.2}"
    );
}

#[test]
fn minutes_grow_the_task_row_and_keep_the_next_date_below_it() {
    let dir = workspace("minutes");
    let sample: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/minutes.json"
    ))
    .unwrap();
    let tasks = [
        "기록물 대조",
        "개인 정보 확인",
        "복제 동의 확인",
        "검토 결과 제출",
        "전시 목록 확정",
    ];
    for file in ["minutes.hwpx", "minutes.hwp", "filled.hwpx"] {
        let mut spec = sample.clone();
        // The final row and the one before it cannot share an A4 body with
        // the task row. Only the designated header may appear again.
        let grid = &mut spec["sections"][0]["blocks"][1]["rows"];
        grid[0]["cells"][0]["fill"] = json!("#123456");
        grid[1]["cells"][0]["fill"] = json!("#ABCDEF");
        for i in [2, 3] {
            grid[i]["height_mm"] = json!(110);
        }
        let block = &mut grid[1]["cells"][1]["blocks"][0];
        let mut short = sample.clone();
        short["sections"][0]["blocks"][1]["rows"][1]["cells"][1]["blocks"][0] = para("A");
        compose(&dir, &short, file);
        let (a, b) = cell_y(&layout(&dir, file), 4);
        if file == "filled.hwpx" {
            // Fill replaces a scalar, so exercise natural wrapping in the saved
            // blank instead of relying on newlines to become native controls.
            block["runs"][0]["text"] = json!("{{task}}");
            let long_task =
                tasks.join(" 내역을 원본 자료와 대조하고 항목별 보완 사항을 기록합니다. ");
            compose(&dir, &spec, "blank.hwpx");
            ok(
                &dir,
                &[
                    "fill",
                    "blank.hwpx",
                    "--set",
                    &format!("task={long_task}"),
                    "-o",
                    file,
                ],
            );
        } else {
            for task in tasks {
                add_line(block, task);
            }
            compose(&dir, &spec, file);
        }
        validate(&dir, file);
        let l = layout(&dir, file);
        let (start, end) = cell_y(&l, 4);
        let fragments = rows(&l, "table", "0.2.0");
        assert!(fragments.len() > 1, "{file}: expected a continuation");
        let doc = read(&dir, file);
        let display = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        for (index, (page, _)) in fragments.iter().enumerate() {
            let paint = &display.pages[*page as usize - 1].items;
            let count = |colour| {
                paint.iter().filter(|item| matches!(item, hwp_render::display::Item::Rect { fill, .. } if *fill == colour)).count()
            };
            assert_eq!(count(0x563412), 1, "{file} header on page {page}");
            assert_eq!(
                count(0xEFCDAB),
                usize::from(index == 0),
                "{file} first date on page {page}"
            );
        }
        assert!(
            end - start > b - a + 10.0,
            "{file}: {start}..{end} vs {a}..{b}"
        );
        assert!(
            cell_y(&l, 6).0 >= end - 1.0,
            "{file}: the next deadline overlaps"
        );
        let text = String::from_utf8(ok(&dir, &["cat", file])).unwrap();
        for label in
            tasks
                .into_iter()
                .chain(["03.08", "03.15", "03.22", "기획팀", "전시팀", "홍보팀"])
        {
            assert_eq!(text.matches(label).count(), 1, "{file}: {label} in {text}");
        }
    }
}

#[test]
fn a_heading_keeps_only_the_first_budget_fragment_and_only_headers_repeat() {
    let dir = workspace("budget");
    let mut budget = table(10);
    budget["placement"] = json!("floating");
    let mut grid = vec![
        json!({"height_mm":10,"header":true,"cells":[{"fill":"#123456","blocks":[para("기한")]}]}),
    ];
    for i in 1..=15 {
        grid.push(json!({"height_mm":18,"cells":[{"fill":format!("#AA00{i:02X}"),"blocks":[para(&format!("03.{i:02}"))]}]}));
    }
    budget["rows"] = json!(grid);
    let mut heading = para("Minutes");
    heading["keep_with_next"] = json!(true);
    let mut approval = table(12);
    approval["placement"] = json!("inline");
    let body = short_page(json!([approval, heading, budget]));
    let spec = json!({"version":"2.0","document":body,"tables":{"placement":"floating"}});
    for file in ["budget.hwpx", "budget.hwp"] {
        let doc = compose(&dir, &spec, file);
        validate(&dir, file);
        let l = layout(&dir, file);
        let first = rows(&l, "table", "0.3.0");
        assert!(first.len() > 1);
        assert_eq!(pages(&l, 2), [first[0].0]);
        assert_eq!(rows(&l, "table", "0.1.0").len(), 1);
        let display = hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        );
        let mut all = Vec::new();
        for page in &display.pages {
            let colors: Vec<_> = page
                .items
                .iter()
                .filter_map(|item| match item {
                    hwp_render::display::Item::Rect { fill, .. } => Some(*fill),
                    _ => None,
                })
                .collect();
            if colors.iter().any(|c| c & 0xffff == 0xaa) {
                assert_eq!(colors.iter().filter(|c| **c == 0x563412).count(), 1);
            }
            all.extend(colors);
        }
        assert!(all.iter().filter(|c| **c == 0x563412).count() >= 2);
        for i in 1..=15 {
            assert_eq!(
                all.iter().filter(|c| **c == (i << 16 | 0xaa)).count(),
                1,
                "{file} row {i}"
            );
        }
    }
}
