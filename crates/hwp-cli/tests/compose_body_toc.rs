//! `report_blocks.body_toc` (#885): a cover, contents on a page of their own and a body numbered
//! from 1 through several sections. Pages come from explicit page breaks, so no assertion depends
//! on the fonts of the host.
#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_cli::document_spec::SpecInputFormat;
use hwp_cli::document_spec_v2::{compile_spec_v2, parse_spec_v2};
use hwp_convert::{SegmentPath, paragraph_id};
use hwp_model::{Control, Document, HwpChar, Paragraph, Table};
use hwp_render::display::Item;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

const FORMATS: [&str; 2] = ["out.hwpx", "out.hwp"];
const FAMILY: &str = "HWP Layout Fixture";

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-body-toc", name);
    fs::create_dir_all(&*dir).unwrap();
    dir
}

fn para(style: &str, text: &str) -> Value {
    json!({"type": "paragraph", "style": style, "runs": [{"type": "text", "text": text}]})
}

fn page_break() -> Value {
    json!({"type": "break", "kind": "page"})
}

/// A cover, two body sections with the same heading texts, and an annex that numbers itself.
/// `1. Scope` and `2. Detail` become strips, `Overview` stays a plain paragraph.
fn report() -> Value {
    let number = |start: u32| json!({"position": "bottom_center", "start": start});
    let header = |text: &str| json!({"default": [para("본문", text)]});
    json!({
        "version": "2.1",
        "document": {
            "version": "1.0",
            "styles": {"개요 2": {}, "개요 3": {}, "본문": {}},
            "sections": [
                {"id": "cover", "blocks": [para("본문", "COVER")]},
                {"id": "one", "header": header("HEAD-ONE"), "page_number": number(1), "blocks": [
                    para("개요 2", "Overview"),
                    para("개요 3", "1. Scope"),
                    para("본문", "text"),
                    page_break(),
                    para("개요 3", "2. Detail"),
                ]},
                {"id": "two", "header": header("HEAD-TWO"), "page_number": number(1), "blocks": [
                    para("개요 2", "Overview"),
                    para("개요 3", "1. Scope"),
                ]},
                {"id": "annex", "page_number": number(5), "blocks": [para("개요 2", "Overview")]},
            ],
        },
        "report_blocks": {
            "section_strips": true,
            "body_toc": {"first_section": "one", "last_section": "two"},
        },
    })
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run ahwp")
}

fn composed(dir: &Path, spec: &Value, target: &str) -> Document {
    fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    let output = run(dir, &["compose", "spec.json", "-o", target]);
    assert!(
        output.status.success(),
        "{target}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let validated = run(dir, &["validate", target]);
    assert!(
        validated.status.success(),
        "{target}: {}",
        String::from_utf8_lossy(&validated.stderr)
    );
    let path = dir.join(target);
    if target.ends_with(".hwp") {
        hwp5::read_document(&path).unwrap().document
    } else {
        hwpx::read_document(&path).unwrap().document
    }
}

fn text(paragraph: &Paragraph) -> String {
    paragraph
        .chars
        .iter()
        .filter_map(|c| match c {
            HwpChar::Text(c) => Some(*c),
            _ => None,
        })
        .collect()
}

fn table(paragraph: &Paragraph) -> Option<&Table> {
    paragraph.controls.iter().find_map(|control| match control {
        Control::Table(table) => Some(table),
        _ => None,
    })
}

/// The text of a heading: its own, or its cells' when it is a strip.
fn heading(paragraph: &Paragraph) -> String {
    let Some(table) = table(paragraph) else {
        return text(paragraph);
    };
    let cells = table.cells.iter().flat_map(|cell| &cell.paragraphs);
    cells
        .map(text)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The saved contents: title and page of each row, from the last paragraph of `section`.
fn contents(document: &Document, section: usize) -> Vec<(String, String)> {
    let paragraphs = &document.sections[section].paragraphs;
    let table = table(paragraphs.last().unwrap()).expect("contents table");
    let cell = |row: u16, col: u16| -> String {
        let cell = table.cells.iter().find(|c| (c.row, c.col) == (row, col));
        cell.unwrap().paragraphs.iter().map(text).collect()
    };
    (0..table.rows)
        .map(|row| (cell(row, 0), cell(row, 1)))
        .collect()
}

/// One laid-out page: the text it draws, and the headings on it as (section, paragraph).
struct Page {
    runs: Vec<String>,
    headings: Vec<(usize, usize)>,
}

/// The pages of a composed document as `ahwp render` lays them out, with a face of our own.
/// Headings are found by section and paragraph: their texts repeat.
fn pages(dir: &Path, document: &Document) -> Vec<Page> {
    let face = dir.join("fixture.ttf");
    fs::write(&face, font::weight_font(FAMILY, 400)).unwrap();
    let mut fonts = hwp_render::FontStore::new_isolated();
    fonts.load_file(&face).unwrap();
    let mut document = document.clone();
    for name in document.header.fonts.iter_mut().flatten() {
        name.name = FAMILY.into();
    }
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    let (list, map) =
        hwp_render::layout::layout_document_with_segments(&document, &mut fonts, &mut issues);
    let mut pages: Vec<Page> = list
        .pages
        .iter()
        .map(|page| Page {
            runs: page
                .items
                .iter()
                .filter_map(|item| match item {
                    Item::Glyphs { run, .. } => Some(run.text.trim().to_string()),
                    _ => None,
                })
                .collect(),
            headings: vec![],
        })
        .collect();
    for (section, content) in document.sections.iter().enumerate() {
        for (index, paragraph) in content.paragraphs.iter().enumerate() {
            let title = heading(paragraph);
            if !["Overview", "1. Scope", "1 Scope", "2. Detail", "2 Detail"]
                .contains(&title.as_str())
            {
                continue;
            }
            let path = SegmentPath {
                section,
                indices: vec![index],
            };
            let id = paragraph_id(&path, paragraph);
            let row = map
                .rows
                .iter()
                .find(|row| row.id == id)
                .expect("heading row");
            pages[row.page].headings.push((section, index));
        }
    }
    pages
}

/// The contents follow the cover, list the body only, and hold the page number that the body
/// pages show, also after the first chapter grows by a page.
#[test]
fn the_contents_follow_the_cover_and_name_the_displayed_body_pages() {
    let dir = workspace("pages");
    let mut longer = report();
    let first = longer["document"]["sections"][1]["blocks"]
        .as_array_mut()
        .unwrap();
    first.extend([page_break(), para("본문", "grown")]);
    for target in FORMATS {
        for (spec, second) in [(&report(), "3"), (&longer, "4")] {
            let document = composed(&dir, spec, target);
            let rows = contents(&document, 0);
            let rows: Vec<_> = rows.iter().map(|(t, p)| (t.trim(), p.as_str())).collect();
            assert_eq!(
                rows,
                [
                    ("Overview", "1"),
                    ("1. Scope", "1"),
                    ("2. Detail", "2"),
                    ("Overview", second),
                    ("1. Scope", second),
                ],
                "{target}"
            );
            let pages = pages(&dir, &document);
            assert_eq!(pages[0].runs, ["COVER"], "{target}");
            assert_eq!(pages[1].runs[0], "목차", "{target}");
            // The page number is the last thing drawn on a body page.
            let shown: Vec<&str> = pages[2..]
                .iter()
                .map(|page| page.runs.last().unwrap().as_str())
                .collect();
            let mut expected: Vec<String> = (1..=second.parse().unwrap())
                .map(|n: u32| n.to_string())
                .collect();
            // The annex after the body keeps its own number.
            expected.push("5".into());
            assert_eq!(shown, expected, "{target}");
            for (page, header) in pages[2..].iter().zip(["HEAD-ONE", "HEAD-ONE"]) {
                assert!(page.runs.iter().any(|run| run == header), "{target}");
            }
            let last = &pages[pages.len() - 2].runs;
            assert!(
                last.iter().any(|run| run == "HEAD-TWO"),
                "{target}: {last:?}"
            );
            // Each entry holds the number on the page its own heading is drawn on.
            let drawn: Vec<&str> = pages[2..pages.len() - 1]
                .iter()
                .flat_map(|page| {
                    page.headings
                        .iter()
                        .map(|_| page.runs.last().unwrap().as_str())
                })
                .collect();
            let entries: Vec<&str> = rows.iter().map(|(_, page)| *page).collect();
            assert_eq!(entries, drawn, "{target}");
        }
    }
}

/// The cover holds no numbering control, the body restarts once, on its first page, and every
/// body section keeps its own page number position and running header.
#[test]
fn the_body_restarts_once_and_every_section_keeps_its_header() {
    let dir = workspace("controls");
    for target in FORMATS {
        let document = composed(&dir, &report(), target);
        let count = |section: usize, id: &[u8; 4]| {
            document.sections[section]
                .paragraphs
                .iter()
                .flat_map(|paragraph| &paragraph.controls)
                .filter(|control| control.ctrl_id() == *id)
                .count()
        };
        let counts: Vec<_> = (0..4)
            .map(|section| [b"nwno", b"pgnp", b"head"].map(|id| count(section, id)))
            .collect();
        assert_eq!(
            counts,
            [[0, 0, 0], [1, 1, 1], [0, 1, 1], [1, 1, 0]],
            "{target}"
        );
        let first = &document.sections[1].paragraphs;
        let restart = first.iter().flat_map(|paragraph| &paragraph.controls);
        let number: Vec<_> = restart
            .filter_map(|control| match control {
                Control::Generic(g) if g.ctrl_id == *b"nwno" => Some(g.data[4..6].to_vec()),
                _ => None,
            })
            .collect();
        assert_eq!(number, [[1, 0]], "{target}");
    }
}

/// A cover that already ends with a page break gets no second one, a section break inside a body
/// entry does not restart the numbers, and the contents table is as wide as the cover's text.
#[test]
fn the_contents_use_a_fresh_page_and_the_width_of_the_cover() {
    let dir = workspace("fresh");
    let mut spec = report();
    let sections = &mut spec["document"]["sections"];
    sections[0]["blocks"] = json!([para("본문", "COVER"), page_break()]);
    sections[0]["page"] = json!({"margin_left_mm": 50, "margin_right_mm": 40});
    let blocks = sections[1]["blocks"].as_array_mut().unwrap();
    blocks.extend([
        json!({"type": "break", "kind": "section"}),
        para("개요 2", "Overview"),
    ]);
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        assert_eq!(document.sections.len(), 5, "{target}");
        let rows: Vec<String> = contents(&document, 0).into_iter().map(|(_, p)| p).collect();
        assert_eq!(rows, ["1", "1", "2", "3", "4", "4"], "{target}");
        let pages = pages(&dir, &document);
        assert_eq!(pages[1].runs[0], "목차", "{target}");
        let shown: Vec<&str> = pages[2..]
            .iter()
            .map(|page| page.runs.last().unwrap().as_str())
            .collect();
        assert_eq!(shown, ["1", "2", "3", "4", "5"], "{target}");
        let cover = &document.sections[0];
        let body = cover.section_def().unwrap().page.unwrap().body_width();
        let toc = table(cover.paragraphs.last().unwrap()).unwrap();
        let width: i32 = toc.cells[..2].iter().map(|cell| cell.width.0).sum();
        assert!((width - body).abs() <= 2, "{target}: {width} in {body}");
    }
}

fn schema() -> jsonschema::Validator {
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
    jsonschema::options()
        .with_registry(&registry)
        .build(&load("document-spec-v2.schema.json"))
        .unwrap()
}

/// What the option cannot do is an error that names the key, in a dry run too, and publishes
/// nothing. `false` in the last column: the schema refuses the document as well.
#[test]
fn a_range_the_contents_cannot_serve_is_refused_with_its_path() {
    let dir = workspace("refused");
    let schema = schema();
    assert!(schema.is_valid(&report()));
    let option = "$.report_blocks.body_toc";
    let sections = "$.document.sections";
    let cases: Vec<(&str, Value, &str, String, bool)> = vec![
        (
            "/version",
            json!("2.0"),
            "body_toc_requires_v2_1",
            option.into(),
            false,
        ),
        (
            "/report_blocks/toc",
            json!(true),
            "invalid_value",
            "$.report_blocks.toc".into(),
            false,
        ),
        (
            "/report_blocks/body_toc/first_section",
            json!("none"),
            "unknown_reference",
            format!("{option}.first_section"),
            true,
        ),
        (
            "/report_blocks/body_toc/last_section",
            json!("none"),
            "unknown_reference",
            format!("{option}.last_section"),
            true,
        ),
        (
            "/report_blocks/body_toc/first_section",
            json!("cover"),
            "invalid_value",
            format!("{option}.first_section"),
            true,
        ),
        (
            "/report_blocks/body_toc/last_section",
            json!("cover"),
            "invalid_value",
            format!("{option}.last_section"),
            true,
        ),
        (
            "/document/sections/0/page_number",
            json!({"position": "bottom_center"}),
            "invalid_value",
            format!("{sections}[0].page_number"),
            true,
        ),
        (
            "/document/sections/2/page_number/start",
            json!(7),
            "invalid_value",
            format!("{sections}[2].page_number.start"),
            true,
        ),
        (
            "/document/sections/1/blocks",
            json!([para("본문", "no heading")]),
            "",
            option.into(),
            true,
        ),
    ];
    for (pointer, value, code, path, accepted) in cases {
        let mut spec = report();
        // Only the case without any heading must empty the second body section as well.
        if code.is_empty() {
            spec["document"]["sections"][2]["blocks"] = json!([para("본문", "none here")]);
        }
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let parent = spec.pointer_mut(parent).unwrap();
        match key.parse::<usize>() {
            Ok(index) => parent[index] = value,
            Err(_) => parent[key] = value,
        }
        assert_eq!(schema.is_valid(&spec), accepted, "{pointer}");
        let parsed = parse_spec_v2(&spec.to_string(), SpecInputFormat::Json).unwrap();
        for target in FORMATS {
            let out = dir.join(target);
            for dry_run in [true, false] {
                let error = compile_spec_v2(&parsed, &dir, &out, dry_run, &[])
                    .err()
                    .expect(pointer);
                assert!(
                    error
                        .issues()
                        .iter()
                        .any(|issue| issue.path == path && (code.is_empty() || issue.code == code)),
                    "{pointer}: {:?}",
                    error.issues()
                );
            }
            fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
            let output = run(&dir, &["compose", "spec.json", "-o", target]);
            assert!(!output.status.success(), "{pointer}: {target}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(&path),
                "{pointer}"
            );
            assert!(!out.exists(), "{pointer}: {target} was published");
        }
    }
}

/// A valid entry must not hide a second heading that has no text for its label.
#[test]
fn a_required_toc_rejects_an_object_only_heading() {
    let dir = workspace("object-heading");
    let mut spec = report();
    let object = json!({"type": "equation", "script": "x + y"});
    let mut errors = Vec::new();
    for style in ["개요 2", "개요 3"] {
        spec["document"]["sections"][1]["blocks"] = json!([
            para("개요 2", "Overview"),
            {"type": "paragraph", "style": style, "runs": [object]}
        ]);
        fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        for target in FORMATS {
            for dry in [true, false] {
                let mut args = vec!["compose", "spec.json", "-o", target];
                if dry {
                    args.push("--dry-run");
                }
                fs::write(dir.join(target), b"keep").unwrap();
                let output = run(&dir, &args);
                let error = String::from_utf8_lossy(&output.stderr);
                if output.status.success()
                    || !error.contains("$.document.sections[1].blocks[1]")
                    || !error.contains("text label")
                    || fs::read(dir.join(target)).unwrap() != b"keep"
                {
                    errors.push(format!("{style} {args:?}: {} {error}", output.status));
                }
            }
        }
    }
    assert!(errors.is_empty(), "missing heading refusal: {errors:?}");
}

/// Contents longer than one page would be cut off in Hangul, so nothing is published.
#[test]
fn contents_longer_than_a_page_are_refused() {
    let dir = workspace("overlong");
    let mut spec = report();
    let blocks = (0..60).map(|i| para("개요 2", &format!("Chapter {i}")));
    spec["document"]["sections"][1]["blocks"] = blocks.collect();
    fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    for target in FORMATS {
        let output = run(&dir, &["compose", "spec.json", "-o", target]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{target}");
        assert!(
            error.contains("report_blocks.body_toc: 목차 항목이 한 쪽을 넘습니다"),
            "{target}: {error}"
        );
        assert!(!dir.join(target).exists(), "{target} was published");
    }
}

/// A body that opens with a page break has a blank first page. It is body page 1, so the heading
/// after the break is on page 2, in the contents and on the page itself.
#[test]
fn a_blank_first_body_page_is_page_one() {
    let dir = workspace("leading-break");
    let mut spec = report();
    let blocks = spec["document"]["sections"][1]["blocks"]
        .as_array_mut()
        .unwrap();
    blocks.insert(0, page_break());
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let rows: Vec<String> = contents(&document, 0).into_iter().map(|(_, p)| p).collect();
        assert_eq!(rows, ["2", "2", "3", "4", "4"], "{target}");
        let pages = pages(&dir, &document);
        let shown: Vec<&str> = pages[2..]
            .iter()
            .map(|page| page.runs.last().unwrap().as_str())
            .collect();
        assert_eq!(shown, ["1", "2", "3", "4", "5"], "{target}");
    }
}

/// A tab or a line break in a heading is a space in the contents, and the file still reads back
/// as the document that was written.
#[test]
fn a_heading_with_a_tab_or_a_line_break_is_listed_on_one_line() {
    let dir = workspace("breaks");
    let mut spec = report();
    spec["document"]["sections"][2]["blocks"][0]["runs"] = json!([
        {"type": "text", "text": "One\ttwo"},
        {"type": "line_break"},
        {"type": "text", "text": "three"},
    ]);
    for target in FORMATS {
        let rows = contents(&composed(&dir, &spec, target), 0);
        assert_eq!(rows[3], ("One two three".into(), "3".into()), "{target}");
    }
    // A numbered 개요 3 heading is a strip, whose title keeps the tab and the line break.
    spec["document"]["sections"][2]["blocks"][0] = para("개요 3", "7. One\ttwo");
    let runs = json!([
        {"type": "text", "text": "7. One\ttwo"},
        {"type": "line_break"},
        {"type": "text", "text": "three"},
    ]);
    let block = &mut spec["document"]["sections"][2]["blocks"][0];
    block.as_object_mut().unwrap().remove("text");
    block["runs"] = runs;
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let row = contents(&document, 0).swap_remove(3);
        assert_eq!(row.0.trim(), "7. One two three", "{target}");
        let mut strips = document.sections[2].paragraphs.iter().filter_map(table);
        let strip = strips.next().expect("strip");
        let title = strip.cells[2].paragraphs[0].own_text();
        assert_eq!(title.trim_end(), "One\ttwo\nthree", "{target}");
    }
}

/// The compose report counts the paragraphs and tables of the file, the contents included.
#[test]
fn the_report_counts_the_contents() {
    fn paragraphs(list: &[Paragraph]) -> usize {
        let cells = list.iter().flat_map(|p| &p.controls).map(|c| match c {
            Control::Table(t) => t.cells.iter().map(|c| paragraphs(&c.paragraphs)).sum(),
            Control::Generic(g) => {
                let lists = g.paragraph_lists.iter();
                lists.map(|list| paragraphs(&list.paragraphs)).sum()
            }
            _ => 0,
        });
        list.len() + cells.sum::<usize>()
    }
    let dir = workspace("counts");
    let mut spec = report();
    let blocks = spec["document"]["sections"][2]["blocks"].as_array_mut();
    blocks.unwrap().push(para("개요 3", "7. Strip"));
    for section in spec["document"]["sections"].as_array_mut().unwrap() {
        section.as_object_mut().unwrap().remove("header");
    }
    // `toc` lists the first section, so it gets the spec without the cover.
    let mut front = spec.clone();
    let sections = front["document"]["sections"].as_array_mut().unwrap();
    sections.remove(0);
    front["report_blocks"] = json!({"section_strips": true, "toc": true});
    // The two lines of a native text box on the cover are paragraphs too.
    let mut boxed = spec.clone();
    boxed["visuals"] = json!([{
        "id": "box", "location": {"section": 0, "paragraph": 0},
        "policy": {"hwpx": "required_native"}, "alt": "Two lines",
        "width_mm": 60, "height_mm": 24,
        "content": {"type": "text_box", "text": "First\nSecond"},
    }]);
    for (spec, target) in [&spec, &front]
        .into_iter()
        .flat_map(|s| FORMATS.map(|t| (s, t)))
        .chain([(&boxed, "out.hwpx")])
    {
        let document = composed(&dir, spec, target);
        let path = dir.join(target);
        fs::remove_file(path).unwrap();
        let args = ["compose", "spec.json", "-o", target, "--report"];
        let output = run(&dir, &args);
        assert!(output.status.success(), "{target}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        fs::remove_file(dir.join(target)).unwrap();
        let output = run(&dir, &[&args[..], &["--dry-run"]].concat());
        let dry: Value = serde_json::from_slice(&output.stdout).unwrap();
        for count in ["paragraphs", "tables"] {
            assert_eq!(dry[count], report[count], "{target}: {count}");
        }
        let written: usize = document
            .sections
            .iter()
            .map(|section| paragraphs(&section.paragraphs))
            .sum();
        // No table is inside another, and four headings are strips.
        let blocks = document.sections.iter().flat_map(|s| &s.paragraphs);
        let tables = blocks.filter_map(table).count();
        assert_eq!(tables, 5, "{target}");
        assert_eq!(
            (&report["paragraphs"], &report["tables"]),
            (&json!(written), &json!(tables)),
            "{target}: {report}"
        );
    }
}

/// `count` headings after a cover and a preface whose body is `height_mm` tall.
fn after_a_preface(count: usize, height_mm: f64) -> Value {
    let mut spec = report();
    let sections = spec["document"]["sections"].as_array_mut().unwrap();
    let blocks = (0..count).map(|i| para("개요 2", &format!("Chapter {i}")));
    sections[1]["blocks"] = blocks.collect();
    let margins = 297.0 - height_mm - 60.0;
    let page = json!({
        "margin_left_mm": 50, "margin_right_mm": 40, "margin_top_mm": 30,
        "margin_header_mm": 15, "margin_footer_mm": 15, "margin_bottom_mm": margins,
    });
    let preface = json!({"id": "preface", "page": page, "blocks": [para("본문", "PREFACE")]});
    sections.insert(1, preface);
    spec
}

/// With several sections before the body, the contents close the last of them and use its page:
/// its width, and its height for the one-page limit. The title counts too: when only the table
/// fits, it would move to the next page and leave the title behind.
#[test]
fn the_contents_use_the_page_of_the_section_before_the_body() {
    let dir = workspace("preface");
    // Ten rows of at least 1700 HWPUNIT are 60 mm; a line of the title is at least 3.5 mm.
    for target in FORMATS {
        let document = composed(&dir, &after_a_preface(8, 90.0), target);
        let cover = &document.sections[0].paragraphs;
        assert!(cover.iter().all(|p| table(p).is_none()), "{target}");
        let rows = contents(&document, 1);
        assert_eq!(rows.len(), 10, "{target}");
        assert_eq!(rows[0], ("Chapter 0".into(), "1".into()), "{target}");
        let preface = &document.sections[1];
        let body = preface.section_def().unwrap().page.unwrap().body_width();
        let toc = table(preface.paragraphs.last().unwrap()).unwrap();
        let width: i32 = toc.cells[..2].iter().map(|cell| cell.width.0).sum();
        assert!((width - body).abs() <= 2, "{target}: {width} in {body}");
        let pages = pages(&dir, &document);
        assert_eq!(pages[2].runs[0], "목차", "{target}");
        let apart = "목차 제목과 목차 표(항목 10개)가 같은 쪽에 들어가지 않습니다";
        let long = "목차 항목이 한 쪽을 넘습니다";
        for (name, height, reason) in [("title", 63.0, apart), ("table", 50.0, long)] {
            let spec = after_a_preface(8, height);
            let refused = format!("refused-{target}");
            fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
            let output = run(&dir, &["compose", "spec.json", "-o", &refused]);
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{name} was composed");
            assert!(error.contains(reason), "{name}: {error}");
        }
    }
}

/// `toc` keeps publishing contents whose title stays on the page before the table: only the
/// contents of `body_toc` must hold both on one page.
#[test]
fn contents_at_the_front_may_leave_their_title_on_the_page_before() {
    let dir = workspace("front");
    let mut spec = after_a_preface(10, 63.0);
    let sections = spec["document"]["sections"].as_array().unwrap();
    let mut only = sections[2].clone();
    only["page"] = sections[1]["page"].clone();
    only.as_object_mut().unwrap().remove("header");
    spec["document"]["sections"] = json!([only]);
    spec["report_blocks"] = json!({"toc": true});
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let toc = document.sections[0].paragraphs[..3].iter().find_map(table);
        assert_eq!(toc.expect("contents").rows, 10, "{target}");
        let pages = pages(&dir, &document);
        assert_eq!(pages[0].runs, ["목차"], "{target}");
    }
}

/// A column break that ends the section before the body gives the contents one fresh page, both
/// when a kept paragraph makes the layout follow it and when nothing does.
#[test]
fn a_final_column_break_leaves_no_blank_page_before_the_contents() {
    let dir = workspace("column-break");
    for (keep, target) in [true, false]
        .into_iter()
        .flat_map(|k| FORMATS.map(|t| (k, t)))
    {
        let mut spec = report();
        let mut cover = para("본문", "COVER");
        if keep {
            cover["keep_lines"] = json!(true);
        }
        spec["document"]["sections"][0]["blocks"] =
            json!([cover, {"type": "break", "kind": "column"}]);
        let document = composed(&dir, &spec, target);
        let pages = pages(&dir, &document);
        let first: Vec<_> = pages[..3].iter().map(|page| page.runs.first()).collect();
        let first: Vec<_> = first
            .into_iter()
            .map(|run| run.map(String::as_str))
            .collect();
        assert_eq!(
            first,
            [Some("COVER"), Some("목차"), Some("Overview")],
            "{target}, keep_lines {keep}"
        );
    }
}

/// Put the divider half a point on either side of the same unbreakable label.
#[test]
fn a_label_just_across_the_divider_is_refused() {
    use hwp_cli::toc::{TocFonts, TocLayout, backfill};
    use hwp_render::shape::{InlineItem, shape_range};

    let dir = workspace("divider");
    let face = dir.join("fixture.ttf");
    fs::write(&face, font::weight_font(FAMILY, 400)).unwrap();
    let mut store = hwp_render::FontStore::new_isolated();
    store.load_file(&face).unwrap();
    let layout = TocLayout {
        fonts: TocFonts::Isolated(&[face]),
        switch: "report_blocks.body_toc",
    };
    let mut spec = after_a_preface(1, 200.0);
    let title = ["A"; 12].join("\u{a0}");
    spec["document"]["sections"][2]["blocks"] = json!([para("개요 2", &title)]);
    spec["report_blocks"]["body_toc"]["last_section"] = json!("one");
    let compile = |spec: &Value| {
        let parsed = parse_spec_v2(&spec.to_string(), SpecInputFormat::Json).unwrap();
        let mut compiled =
            compile_spec_v2(&parsed, &dir, &dir.join("out.hwpx"), false, &[]).unwrap();
        for name in compiled.document.header.fonts.iter_mut().flatten() {
            name.name = FAMILY.into();
        }
        compiled
    };
    let wide = compile(&spec);
    let preface = &wide.document.sections[1];
    let toc = table(preface.paragraphs.last().unwrap()).unwrap();
    let cell = &toc.cells[0];
    let label = &cell.paragraphs[0];
    let items = shape_range(
        &mut store,
        &wide.document,
        label,
        (0, label.wchar_len()),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let width: f32 = items
        .iter()
        .map(|item| match item {
            InlineItem::Run(run) => run.width_pt,
            _ => panic!("expected a text label"),
        })
        .sum();
    assert!(width > 50.0, "fixture label width {width}");
    let edge = width + f32::from(toc.cell_margins(cell)[0]) / 100.0;
    let check = |gap: f32| {
        let mut narrow = spec.clone();
        let adjust = cell.width.0 as f32 / 100.0 - edge - gap;
        narrow["document"]["sections"][1]["page"]["margin_right_mm"] =
            json!(40.0 + adjust * 25.4 / 72.0);
        let mut doc = compile(&narrow);
        let grid = table(doc.document.sections[1].paragraphs.last().unwrap()).unwrap();
        let divider = grid.cells[0].width.0 as f32 / 100.0;
        assert!(
            (divider - edge - gap).abs() < 0.05,
            "divider {divider}, label {edge}"
        );
        backfill(&mut doc.document, &doc.body_toc.unwrap(), &layout, |d| {
            Ok(d.clone())
        })
    };
    check(0.5).expect("label inside the divider");
    let error = check(-0.5).expect_err("the label crosses the divider by half a point");
    assert!(error.to_string().contains("목차 칸"), "{error}");
}

/// A line may break between two letters but not beside a nonbreaking space, so a label of single
/// letters joined by such spaces stays on one line, and a long one would run into the page numbers.
/// It is refused; with ordinary spaces the same title takes more lines.
#[test]
fn a_label_that_cannot_break_is_refused_when_it_leaves_its_cell() {
    let dir = workspace("label");
    // The generated TOC uses the document's default face. Supply that family to the
    // child even on a fontless host. The precise boundary above uses an isolated store.
    fs::write(
        dir.join("fixture.ttf"),
        font::weight_font("함초롬바탕", 400),
    )
    .unwrap();
    let title = |letters: usize, space: &str| vec!["A"; letters].join(space);
    for target in FORMATS {
        for (letters, space) in [(90, " "), (9, "\u{a0}")] {
            let mut spec = after_a_preface(1, 200.0);
            spec["document"]["sections"][2]["blocks"] =
                json!([para("개요 2", &title(letters, space))]);
            composed(&dir, &spec, target);
        }
        let mut spec = after_a_preface(1, 200.0);
        spec["document"]["sections"][2]["blocks"] = json!([para("개요 2", &title(90, "\u{a0}"))]);
        fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        let refused = format!("refused-{target}");
        let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
            .current_dir(&*dir)
            .env("HWP_FONT_DIR", &*dir)
            .args(["compose", "spec.json", "-o", &refused])
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{target}: the label was composed");
        assert!(
            error.contains("묶음 빈칸에서 줄을 나누지 못해"),
            "{target}: {error}"
        );
        assert!(!dir.join(&refused).exists(), "{target}");
    }
}

/// A strip is as wide as the text of a page narrower than the one it is made for, whatever the
/// width of the contents, and a page without room for its title is refused at the heading. With
/// `toc` the strip keeps its fixed width on any page.
#[test]
fn a_strip_stays_inside_a_narrow_page() {
    let dir = workspace("strip");
    let strip = |document: &Document, section: usize| -> i32 {
        let blocks = &document.sections[section].paragraphs;
        let table = blocks.iter().find_map(table).expect("a strip");
        assert_eq!(table.cells.len(), 3);
        table.cells.iter().map(|cell| cell.width.0).sum()
    };
    let mut spec = report();
    let page = |right: f64| json!({"margin_left_mm": 40, "margin_right_mm": right});
    spec["document"]["sections"][1]["page"] = page(62.0);
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let body = document.sections[1].section_def().unwrap().page.unwrap();
        let body = body.body_width();
        let width = strip(&document, 1);
        assert!(
            (0..4).contains(&(body - width)),
            "{target}: {width} in {body}"
        );
        assert_eq!(strip(&document, 2), 42520, "{target}");
    }
    // 14.5 mm is less than the two fixed cells and the margins; 15.5 mm leaves less than a letter.
    for right in [155.5, 154.5] {
        spec["document"]["sections"][1]["page"] = page(right);
        fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
        let output = run(&dir, &["compose", "spec.json", "-o", "narrow.hwpx"]);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{right}");
        assert!(
            error.contains("$.document.sections[1].blocks[1]")
                && error.contains("a section strip needs a line of at least"),
            "{right}: {error}"
        );
    }
    spec["document"]["sections"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    spec["report_blocks"] = json!({"section_strips": true, "toc": true});
    for (right, target) in [62.0, 155.5]
        .into_iter()
        .flat_map(|right| FORMATS.map(|target| (right, target)))
    {
        spec["document"]["sections"][0]["page"] = page(right);
        let document = composed(&dir, &spec, target);
        let strips = document.sections.iter().flat_map(|s| &s.paragraphs);
        let widths: Vec<i32> = strips
            .filter_map(table)
            .filter(|t| t.cells.len() == 3)
            .map(|t| t.cells.iter().map(|cell| cell.width.0).sum())
            .collect();
        assert_eq!(widths, [42520; 3], "{target}, {right}");
    }
}
