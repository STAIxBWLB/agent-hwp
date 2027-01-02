//! #881: authored column bands and full-width restoration in both native formats.
#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;
use hwp_model::{Control, Document, HwpChar, TabDef, TabItem};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("columns", name);
    // Not `create_dir_all`: `TempPath` removes the directory, so it must be this test's own.
    fs::create_dir(&*dir).unwrap();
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
fn success(out: Output) {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn compose(dir: &Path, spec: &Value, file: &str) -> Document {
    fs::write(dir.join("spec.json"), spec.to_string()).unwrap();
    for dry in [true, false] {
        let mut args = vec!["compose", "spec.json", "-o", file, "--report"];
        if dry {
            args.push("--dry-run");
        }
        success(run(dir, &args));
    }
    let path = dir.join(file);
    if file.ends_with(".hwp") {
        hwp5::read_document(&path).unwrap().document
    } else {
        hwpx::read_document(&path).unwrap().document
    }
}

fn para(text: &str) -> Value {
    json!({"type":"paragraph","runs":[{"type":"text","text":text}]})
}

fn spec(blocks: Value) -> Value {
    json!({"version":"1.0","page":{"width_mm":210,"height_mm":210},"sections":[{"blocks":blocks}]})
}

fn change() -> Value {
    json!({"type":"columns","count":2,"gap_mm":8,"divider":{"style":"solid","width_mm":0.12,"color":"#123456"}})
}

fn table(n: usize, w: u32, h: u32) -> Value {
    json!({"type":"table","placement":"inline","columns":vec![json!({"width_mm":w});n],
 "rows":[{"height_mm":h,"cells":(1..=n).map(|day|json!({"blocks":[para(&day.to_string())]})).collect::<Vec<_>>()}]})
}

fn definitions(doc: &Document) -> Vec<&hwp_model::ColumnDef> {
    doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Generic(g) => g.column_def.as_ref(),
            _ => None,
        })
        .collect()
}

fn calendar() -> Value {
    table(7, 20, 50)
}

fn layout_rows(dir: &Path, file: &str) -> Value {
    success(run(
        dir,
        &[
            "render",
            file,
            "-o",
            "out.pdf",
            "--layout-json",
            "rows.json",
        ],
    ));
    serde_json::from_slice(&fs::read(dir.join("rows.json")).unwrap()).unwrap()
}

// Hard line breaks put a single paragraph across two columns on the same
// page regardless of glyph widths. Its two boxes must not span the gutter.
fn check_fragments(dir: &Path, file: &str) {
    let mut runs = vec![json!({"type":"text","text":"A"})];
    for _ in 1..40 {
        runs.extend([
            json!({"type":"line_break"}),
            json!({"type":"text","text":"A"}),
        ]);
    }
    let mut input = spec(json!([{"type":"paragraph","runs":runs}]));
    input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
    compose(dir, &input, file);
    let layout = layout_rows(dir, file);
    let rows: Vec<_> = layout["pages"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["source_chars"].is_object())
        .collect();
    assert_eq!(rows.len(), 2, "{file} {rows:?}");
    assert_eq!(rows[0]["id"], rows[1]["id"]);
    for row in &rows {
        assert!(
            row["box"]["y1"].as_f64().unwrap() <= 190.0 * 72.0 / 25.4 + 1.0,
            "{file} {row:?}"
        );
    }
    // The hard break between the fragments is not painted. Every A
    // (even source offset) belongs to exactly one range in reading order.
    let ranges: Vec<_> = rows
        .iter()
        .map(|row| {
            let range = &row["source_chars"];
            range["start"].as_u64().unwrap()..range["end"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(ranges[0].start, 0);
    assert_eq!(ranges[0].end + 1, ranges[1].start, "{file} {rows:?}");
    assert_eq!(ranges[1].end, 79);
    assert_eq!(ranges[1].start % 2, 0);
    assert!(
        rows[0]["box"]["x1"].as_f64().unwrap() < 290.0
            && rows[1]["box"]["x0"].as_f64().unwrap() > 305.0,
        "{file} {rows:?}"
    );
}

/// #1010: without a gap, a line that ends at a tab stop on the edge of its column touches the next
/// column. The paragraph still has one row per column, each with its own characters. Compose
/// refuses tabs beside another column, so the lines are written into the composed document.
#[test]
fn a_paragraph_in_two_columns_without_a_gap_has_a_row_per_column() {
    let dir = workspace("touching");
    let mut runs = vec![json!({"type":"text","text":"AB"})];
    for _ in 1..40 {
        runs.extend([
            json!({"type":"line_break"}),
            json!({"type":"text","text":"AB"}),
        ]);
    }
    let mut input = spec(json!([{"type":"paragraph","runs":runs}]));
    input["sections"][0]["columns"] = json!({"count":2,"gap_mm":0});
    let mut doc = compose(&dir, &input, "plain.hwp");
    let edge = 85 * 7200 * 10 / 254;
    doc.header.tab_stops.push(TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: edge,
            kind: 1,
            fill: 0,
        }],
    });
    // Both writers derive the tab table from `tab_stops`.
    doc.header.tab_defs.clear();
    let tab_def = doc.header.tab_stops.len() as u16 - 1;
    let para = doc.sections[0]
        .paragraphs
        .iter_mut()
        .find(|p| p.own_text().contains("AB"))
        .unwrap();
    doc.header.para_shapes[para.para_shape.0 as usize].tab_def_id = tab_def;
    para.chars = std::mem::take(&mut para.chars)
        .into_iter()
        .flat_map(|ch| match ch {
            HwpChar::Text('B') => vec![HwpChar::tab(0, 0, 2), ch],
            _ => vec![ch],
        })
        .collect();
    // "A", the tab, "B" and the line break take 11 characters.
    assert_eq!(para.line_segs.len(), 40);
    for (i, line) in para.line_segs.iter_mut().enumerate() {
        line.text_start = i as u32 * 11;
    }
    for saved in [true, false] {
        let mut split = None;
        if !saved {
            for p in &mut doc.sections[0].paragraphs {
                p.line_segs.clear();
            }
        }
        for file in ["touching.hwp", "touching.hwpx"] {
            let path = dir.join(file);
            if file.ends_with(".hwp") {
                let options = hwp5::WriteOptions {
                    preserve_linesegs: saved,
                    ..Default::default()
                };
                hwp5::write_document(&doc, &path, &options).unwrap();
            } else {
                let options = hwpx::HwpxWriteOptions {
                    preserve_linesegs: saved,
                };
                hwpx::write_document_with(&doc, &path, &options).unwrap();
            }
            let read = if file.ends_with(".hwp") {
                hwp5::read_document(&path).unwrap().document
            } else {
                hwpx::read_document(&path).unwrap().document
            };
            let lines = read.sections[0]
                .paragraphs
                .iter()
                .find(|p| p.own_text().contains('B'))
                .unwrap()
                .line_segs
                .len();
            assert_eq!(lines, if saved { 40 } else { 0 }, "{file} saved={saved}");
            let layout = layout_rows(&dir, file);
            let rows: Vec<_> = layout["pages"][0]["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["source_chars"].is_object())
                .collect();
            let [left, right] = rows[..] else {
                panic!("{file} saved={saved}: {rows:?}")
            };
            assert_eq!(left["id"], right["id"]);
            let x = |row: &Value, k: &str| row["box"][k].as_f64().unwrap();
            assert!(
                (x(left, "x1") - x(right, "x0")).abs() < 0.5,
                "{file} saved={saved}: the parts must touch: {rows:?}"
            );
            let at = |row: &Value, k: &str| row["source_chars"][k].as_u64().unwrap();
            // The line break between the parts is not painted.
            assert_eq!(at(left, "start"), 0);
            assert_eq!(at(right, "start"), at(left, "end") + 1);
            assert_eq!(at(right, "start") % 11, 0);
            assert_eq!(at(right, "end"), 439);
            assert_eq!(
                *split.get_or_insert(at(right, "start")),
                at(right, "start"),
                "{file} saved={saved}"
            );
        }
    }
}

fn check_newsletter(dir: &Path, file: &str, long: bool) {
    let input = spec(json!([
        para("Cover"), {"type":"break","kind":"page"},
        para("Masthead"), table(1,140,12),
        change(), para("Left"), table(1,65,if long{105}else{32}),
        {"type":"break","kind":"column"}, para("Right"), table(1,65,16),
        {"type":"columns","count":1}, calendar(), para("Closing")
    ]));
    let doc = compose(dir, &input, file);
    let defs = definitions(&doc);
    let two = defs
        .iter()
        .find(|d| d.count == 2)
        .expect("missing two columns");
    assert!(two.same_width && two.gap == 2268);
    let line = two.divider.as_ref().unwrap();
    assert_eq!((line.line_type, line.width, line.color), (1, 1, 0x563412));
    assert_eq!(defs.last().unwrap().count, 1);
    if file.ends_with(".hwp") {
        let paras = &doc.sections[0].paragraphs;
        let page = paras[0]
            .controls
            .iter()
            .find_map(|ctrl| match ctrl {
                Control::SectionDef(s) => s.page,
                _ => None,
            })
            .unwrap();
        let body = page.width.0 - page.margin_left.0 - page.margin_right.0;
        // Hangul 12.30 saves 22960 and 48188 for these two boxes.
        let narrow = ((body - two.gap) / 2).div_euclid(4) * 4;
        let body = body.div_euclid(4) * 4;
        let mut resets = Vec::new();
        for p in &paras[1..] {
            if p.header.break_type & (2 | 8) != 0 {
                let first = p.line_segs.first().expect("missing native cache");
                assert_eq!(first.v_pos, 0, "{:?}", p.own_text());
                resets.push(first.seg_width);
            }
        }
        assert_eq!(resets, [narrow, narrow, body]);
    }
    let right = doc.sections[0]
        .paragraphs
        .iter()
        .find(|p| p.own_text() == "Right")
        .unwrap();
    assert_eq!(
        right.header.break_type & 8,
        8,
        "column break must start the right paragraph"
    );
    let texts: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .map(|p| p.own_text())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(texts, ["Cover", "Masthead", "Left", "Right", "Closing"]);
    let layout = layout_rows(dir, file);
    // Keep every fragment, even when a segment ID occurs more than once.
    let tables: Vec<_> = layout["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| {
            page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["kind"] == "table")
                .map(move |r| (page["page"].as_u64().unwrap(), &r["box"]))
        })
        .collect();
    assert_eq!(tables.len(), 4, "{file}: {tables:?}");
    let [(p, kpi), (l, left), (r, right), (c, cal)] = tables[..] else {
        unreachable!()
    };
    // The CLI layout report and SVG use system fonts. Keep exact pagination
    // in the golden run and check region order and geometry on every host.
    assert!(p <= l && l <= r && r <= c, "{file}: {tables:?}");
    if std::env::var("HWP_GOLDEN").as_deref() == Ok("1") {
        assert_eq!(
            (p, l, r, c),
            (2, 2, 2, if long { 3 } else { 2 }),
            "{file}: {tables:?}"
        );
    }
    let x = |b: &Value, k: &str| b[k].as_f64().unwrap();
    let mid = 105.0 * 72.0 / 25.4;
    let half_gap = 4.0 * 72.0 / 25.4;
    // The id of a body paragraph row is `<hash>.<section>.<paragraph>`. Each named paragraph is
    // drawn once, whole, inside its own column and above the table that follows it.
    let line = |text: &str| {
        let index = doc.sections[0]
            .paragraphs
            .iter()
            .position(|p| p.own_text() == text)
            .unwrap();
        let rows: Vec<_> = layout["pages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|page| {
                page["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|r| {
                        let id: Vec<_> = r["id"].as_str().unwrap().split('.').collect();
                        id[1..] == ["0", index.to_string().as_str()]
                    })
                    .map(move |r| (page["page"].as_u64().unwrap(), r))
            })
            .collect();
        let [(page, row)] = rows[..] else {
            panic!("{file} {text}: {rows:?}")
        };
        // A column definition before the text takes 8 characters.
        let at = |k: &str| row["source_chars"][k].as_u64().unwrap() as usize;
        assert_eq!(at("end") - at("start"), text.len(), "{file} {text}: {row}");
        (page, &row["box"])
    };
    let [masthead, left_text, right_text, closing] =
        ["Masthead", "Left", "Right", "Closing"].map(line);
    let margin = 20.0 * 72.0 / 25.4;
    for ((_, b), from, to) in [
        (left_text, margin, mid - half_gap),
        (right_text, mid + half_gap, 2.0 * mid - margin),
    ] {
        assert!(
            (x(b, "x0") - from).abs() < 1.0 && x(b, "x1") <= to + 1.0,
            "{file}: {b}"
        );
    }
    for (before, after) in [
        (masthead, (p, kpi)),
        ((p, kpi), left_text),
        (left_text, (l, left)),
        ((p, kpi), right_text),
        (right_text, (r, right)),
        ((c, cal), closing),
    ] {
        assert!(
            before.0 < after.0
                || before.0 == after.0 && x(before.1, "y1") <= x(after.1, "y0") + 1.0,
            "{file}: {before:?} {after:?}"
        );
    }
    assert!(
        x(kpi, "x1") > mid
            && x(left, "x1") <= mid - half_gap + 1.0
            && x(right, "x0") >= mid + half_gap - 1.0,
        "{tables:?}"
    );
    assert!(
        (p < l || x(kpi, "y1") <= x(left, "y0") + 1.0) && (l < r || x(left, "y1") > x(right, "y1")),
        "{tables:?}"
    );
    assert!(x(cal, "x0") < mid && x(cal, "x1") > mid && (x(cal, "x0") - x(kpi, "x0")).abs() < 1.0);
    let svg = hwp_render::render_document_svg(&doc, &Default::default());
    let dividers: Vec<_> = svg.pages[l as usize - 1]
        .lines()
        .filter(|s| s.contains("stroke=\"#123456\""))
        .collect();
    assert_eq!(dividers.len(), 1, "{file} {dividers:?}");
    let coords: Vec<f64> = dividers[0]
        .split_once("d=\"M")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap()
        .split([' ', 'L'])
        .map(|s| s.parse().unwrap())
        .collect();
    assert!((coords[0] - mid).abs() < 1.0 && (coords[2] - mid).abs() < 1.0);
    assert!(
        (p < l || coords[1] >= x(kpi, "y1") - 1.0) && coords[3] >= x(left, "y1") - 1.0,
        "{coords:?} {tables:?}"
    );
    if c == l {
        assert!(
            coords[3] <= x(cal, "y0") + 1.0 && x(left, "y1") <= x(cal, "y0") + 1.0,
            "{coords:?} {tables:?}"
        );
    }
}

#[test]
fn unequal_columns_end_above_the_calendar() {
    let dir = workspace("bands");
    for file in ["bands.hwpx", "bands.hwp"] {
        for long in [false, true] {
            check_newsletter(&dir, file, long);
        }
    }
}

fn refused(dir: &Path, input: &Value, file: &str, expected: &str) {
    fs::write(dir.join("spec.json"), input.to_string()).unwrap();
    fs::write(dir.join(file), b"original").unwrap();
    for dry in [true, false] {
        let mut args = vec!["compose", "spec.json", "-o", file, "--report"];
        if dry {
            args.push("--dry-run");
        }
        let out = run(dir, &args);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && error.contains(expected),
            "{file} {expected}: {error}"
        );
        if expected == "layout_overflow" {
            assert!(error.contains("column") && error.contains("81"), "{error}");
        }
        assert_eq!(fs::read(dir.join(file)).unwrap(), b"original");
    }
}

/// A 2.x spec nests its 1.0 body under `document`, so every body issue, whichever stage reports
/// it, must point there; the same body as a 1.0 spec keeps its own paths.
#[test]
fn body_issues_of_a_v2_spec_point_under_document() {
    let dir = workspace("v2-body-paths");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    // A name of the author stays as written, also when it looks like a path.
    let mut unknown = para("Styled");
    unknown["style"] = json!("$.sections[0]");
    let picture =
        |width: u32| json!({"type":"image","path":"band.png","width_mm":width,"height_mm":10});
    let mut captioned = picture(30);
    captioned["caption"] = json!({"text":"그림 1"});
    let mut tabbed = picture(30);
    tabbed["caption"] = json!({"text":"a\tb"});
    let mut kept = para("Kept");
    kept["keep_with_next"] = json!(true);
    kept["keep_lines"] = json!(true);
    let mut too_tall = spec(json!(vec![kept; 40]));
    too_tall["page"] = json!({"width_mm":100,"height_mm":120});
    // The break makes a second composed section out of the one entry of the spec.
    let mut after_break = too_tall.clone();
    let blocks = after_break["sections"][0]["blocks"].as_array_mut().unwrap();
    blocks.splice(
        0..0,
        [para("Head"), json!({"type":"break","kind":"section"})],
    );
    // Validation, compilation and layout each report through their own path. The last two columns
    // are the place in a 1.0 spec and in a 2.x body, and what the message has to say.
    for (stage, body, code, places, reasons) in [
        (
            "validation",
            spec(json!([para("Head"), unknown])),
            "unknown_reference",
            [
                "$.sections[0].blocks[1]",
                "$.document.sections[0].blocks[1]",
            ],
            ["style \\\"$.sections[0]\\\" does not exist"; 2],
        ),
        (
            "caption",
            spec(json!([tabbed])),
            "invalid_value",
            [
                "$.sections[0].blocks[0].caption.text",
                "$.document.sections[0].blocks[0].caption.text",
            ],
            [""; 2],
        ),
        (
            "validation in columns",
            spec(json!([para("Head"), change(), picture(140)])),
            "layout_overflow",
            [
                "$.sections[0].blocks[2]",
                "$.document.sections[0].blocks[2]",
            ],
            [""; 2],
        ),
        (
            "compilation",
            spec(json!([para("Head"), change(), captioned])),
            "compile_error",
            [
                "$.sections[0].blocks[2]",
                "$.document.sections[0].blocks[2]",
            ],
            [
                "layout of $.sections[0] yet",
                "layout of $.document.sections[0] yet",
            ],
        ),
        (
            "layout",
            too_tall,
            "keep_group_too_tall",
            [
                "$.sections[0].paragraphs[1]",
                "$.document.sections[0].blocks[0]",
            ],
            ["", "sections[0].paragraphs[1]"],
        ),
        (
            "layout after a section break",
            after_break,
            "keep_group_too_tall",
            [
                "$.sections[1].paragraphs[1]",
                "$.document.sections[0].blocks[2]",
            ],
            ["", "sections[1].paragraphs[1]"],
        ),
    ] {
        let nested = json!({"version":"2.1","document":body.clone(),"visuals":[]});
        for file in ["out.hwpx", "out.hwp"] {
            for dry in [true, false] {
                for (input, place, reason) in [
                    (&body, places[0], reasons[0]),
                    (&nested, places[1], reasons[1]),
                ] {
                    fs::write(dir.join("spec.json"), input.to_string()).unwrap();
                    let mut args = vec!["compose", "spec.json", "-o", file];
                    if dry {
                        args.push("--dry-run");
                    }
                    let out = run(&dir, &args);
                    let err = String::from_utf8_lossy(&out.stderr);
                    assert_eq!(out.status.code(), Some(1), "{stage} {place}: {err}");
                    assert!(
                        err.contains(code)
                            && err.contains(&format!("\"{place}"))
                            && err.contains(reason),
                        "{stage} {place}: {err}"
                    );
                }
            }
        }
    }
}

#[test]
fn wide_objects_are_checked_against_the_current_column() {
    let dir = workspace("width");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    let image = json!({"type":"image","path":"band.png","width_mm":140,"height_mm":10});
    let chart = json!({"type":"chart","width_mm":140,"height_mm":20,"data":{"kind":"bar","categories":["A"],"series":[{"name":"S","values":[1]}]}});
    for file in ["width.hwpx", "width.hwp"] {
        for obj in [calendar(), image.clone(), chart.clone()] {
            if file.ends_with(".hwp") && obj["type"] == "chart" {
                continue;
            }
            let mut input = spec(
                json!([para("Head"),change(),para("Left"),{"type":"break","kind":"column"},para("Right"),obj]),
            );
            refused(&dir, &input, file, "layout_overflow");
            input["sections"][0]["blocks"]
                .as_array_mut()
                .unwrap()
                .insert(5, json!({"type":"columns","count":1}));
            compose(&dir, &input, file);
        }
    }
}

#[test]
fn width_refusals_name_the_next_step() {
    let dir = workspace("width-next-step");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    let image = json!({"type":"image","path":"band.png","width_mm":140,"height_mm":10});
    let mut width = calendar();
    width["width_mm"] = json!(140);
    let mut margins = table(1, 80, 10);
    margins["outer_margin_mm"] = json!(5);
    let chart = json!({"type":"chart","width_mm":140,"height_mm":20,"data":{"kind":"bar","categories":["A"],"series":[{"name":"S","values":[1]}]}});
    for (object, path, steps) in [
        (
            image.clone(),
            ".width_mm",
            &["reduce width_mm to fit or place the image in a wider column"][..],
        ),
        (
            json!({"type":"paragraph","runs":[image]}),
            ".runs[0].width_mm",
            &["reduce width_mm to fit or place the image in a wider column"],
        ),
        (
            chart,
            ".width_mm",
            &[
                "reduce width_mm to fit or place the chart in a wider column",
                "81.000 mm",
            ],
        ),
        (
            margins,
            ".outer_margin_mm",
            &[
                "reduce the left and right margins or the column widths, or place the table in a wider column",
            ],
        ),
        (
            width,
            ".width_mm",
            &[
                "reduce the column widths to fit or place the table in a wider column",
                "reduce width_mm and the column widths to fit or place the table in a wider column",
            ],
        ),
    ] {
        let input = spec(json!([para("Head"), change(), object]));
        fs::write(dir.join("spec.json"), input.to_string()).unwrap();
        let out = run(
            &dir,
            &["compose", "spec.json", "-o", "next.hwpx", "--dry-run"],
        );
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{path}");
        assert!(
            error.contains(&format!("blocks[2]{path}")),
            "{path}: {error}"
        );
        for step in steps {
            assert!(error.contains(step), "{path}: {error}");
        }
    }
}

#[test]
fn section_counts_and_explicit_limits() {
    let dir = workspace("section");
    let mut input = spec(json!([para("One"), para("Two")]));
    for file in ["section.hwpx", "section.hwp"] {
        for count in 1..=4 {
            input["sections"][0]["columns"] = json!({"count":count});
            let doc = compose(&dir, &input, file);
            let defs = definitions(&doc);
            assert_eq!(defs.last().unwrap().count, count);
        }
        let mut bands = spec(json!([table(1, 30, 8)]));
        bands["sections"][0]["columns"] = json!({"count":4,"gap_mm":6});
        let blocks = bands["sections"][0]["blocks"].as_array_mut().unwrap();
        for _ in 1..4 {
            blocks.extend([json!({"type":"break","kind":"column"}), table(1, 30, 8)]);
        }
        let doc = compose(&dir, &bands, file);
        assert_eq!(definitions(&doc)[0].gap, 1701);
        let rows = layout_rows(&dir, file);
        let boxes: Vec<_> = rows["pages"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["kind"] == "table")
            .map(|row| &row["box"])
            .collect();
        assert_eq!(boxes.len(), 4, "{file} {boxes:?}");
        for (i, b) in boxes.iter().enumerate() {
            let expected = (20.0 + 44.0 * i as f64) * 72.0 / 25.4;
            assert!(
                (b["x0"].as_f64().unwrap() - expected).abs() < 1.0,
                "{file} {boxes:?}"
            );
        }
        check_fragments(&dir, file);
        for (value, key) in [
            (json!({"count":0}), "count"),
            (json!({"count":5}), "count"),
            (json!({"count":3,"gap_mm":90}), "gap_mm"),
            (json!({"count":2,"widths_mm":[40,110]}), "widths_mm"),
            (
                json!({"count":2,"divider":{"style":"solid","width_mm":0.13,"color":"#000000"}}),
                "width_mm",
            ),
        ] {
            input["sections"][0]["columns"] = value;
            refused(&dir, &input, file, key);
        }
        // The dedicated diagnostic, not the unknown-field error, which names the key as well.
        let widths = json!({"count":2,"widths_mm":[40,110]});
        let mut section = spec(json!([para("A")]));
        section["sections"][0]["columns"] = widths.clone();
        let mut block = widths;
        block["type"] = json!("columns");
        for (input, path) in [
            (section, "$.sections[0].columns.widths_mm"),
            (
                spec(json!([para("A"), block])),
                "$.sections[0].blocks[1].widths_mm",
            ),
        ] {
            for expected in ["unsupported_column_widths", path] {
                refused(&dir, &input, file, expected);
            }
        }
    }
}

#[test]
fn leading_definition_shifts_field_and_style_boundaries() {
    let dir = workspace("offsets");
    for file in ["styled.hwpx", "styled.hwp"] {
        for mask in 0..8 {
            let mut runs: Vec<_> = ["A ", "😀", " B"]
                .iter()
                .enumerate()
                .map(|(i, t)| json!({"type":"text","text":t,"bold":mask&(1<<i)!=0}))
                .collect();
            runs.insert(
                1,
                json!({"type":"hyperlink","text":"Link","url":"https://example.org/"}),
            );
            let p = json!({"type":"paragraph","runs":runs});
            let base = compose(&dir, &spec(json!([para("Head"), p])), file);
            let changed = compose(&dir, &spec(json!([para("Head"), change(), p])), file);
            let a = base.sections[0].paragraphs.last().unwrap();
            let b = changed.sections[0].paragraphs.last().unwrap();
            assert_eq!(b.own_text(), "A Link😀 B");
            assert_eq!(b.own_text(), a.own_text());
            assert_eq!(b.wchar_len(), a.wchar_len() + 8);
            assert_eq!(hwp_convert::list_fields(&changed)[0].value, "Link");
            for i in 0..a.wchar_len() {
                let shape = |p: &hwp_model::Paragraph, k| {
                    p.char_shape_runs
                        .iter()
                        .rfind(|(at, _)| *at <= k)
                        .map(|r| r.1)
                };
                assert_eq!(shape(a, i), shape(b, i + 8), "{file} {mask} {i}");
            }
        }
    }
}

#[test]
fn omitted_columns_keep_the_legacy_bytes() {
    let dir = workspace("legacy");
    let input: Value = serde_json::from_str(include_str!(
        "../../../examples/document-spec-v1/basic.json"
    ))
    .unwrap();
    // compose_typography pins this example's portable streams and entries.
    // Compare entire files on the same host, including the font-dependent
    // HWP preview and the OS-dependent HWPX zip headers.
    let mut explicit = input.clone();
    explicit["sections"][0]["columns"] = json!({"count":1});
    for file in ["basic.hwpx", "basic.hwp"] {
        compose(&dir, &input, file);
        let baseline = fs::read(dir.join(file)).unwrap();
        compose(&dir, &explicit, file);
        assert_eq!(baseline, fs::read(dir.join(file)).unwrap());
    }
}

#[test]
fn single_switch_with_full_width_table_survives_reopen() {
    let dir = workspace("single");
    let input = spec(
        json!([table(1,140,15),change(),para("Left"),{"type":"break","kind":"column"},para("Right")]),
    );
    for file in ["single.hwpx", "single.hwp"] {
        let doc = compose(&dir, &input, file);
        let layout = layout_rows(&dir, file);
        let rows: Vec<_> = layout["pages"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                r["kind"] == "para"
                    && r["source_chars"].is_object()
                    && r["id"].as_str().unwrap().matches('.').count() == 2
            })
            .collect();
        assert_eq!(rows.len(), 2, "{file} {rows:?}");
        assert!(
            rows[0]["box"]["x1"].as_f64().unwrap() < 290.0
                && rows[1]["box"]["x0"].as_f64().unwrap() > 305.0,
            "{file} {rows:?}"
        );
        let svg = hwp_render::render_document_svg(&doc, &Default::default());
        assert!(svg.pages[0].contains("stroke=\"#123456\""));
    }
}

#[test]
fn first_column_page_reserves_the_prefix_then_restores_the_full_height() {
    let dir = workspace("height");
    for single in [false, true] {
        let mut blocks = vec![para("Heading"); 9];
        blocks.push(change());
        if single {
            let mut runs = vec![json!({"type":"text","text":"X"})];
            for _ in 1..115 {
                runs.extend([
                    json!({"type":"line_break"}),
                    json!({"type":"text","text":"X"}),
                ]);
            }
            blocks.push(json!({"type":"paragraph","runs":runs}));
        } else {
            blocks.extend(vec![para("X"); 115]);
        }
        let doc = compose(&dir, &spec(Value::Array(blocks)), "spill.hwp");
        let section = &doc.sections[0];
        let page = section.section_def().unwrap().page.unwrap();
        let height = page.height.0
            - page.margin_top.0
            - page.margin_bottom.0
            - page.margin_header.0
            - page.margin_footer.0;
        let (prefix, body) = section.paragraphs.split_at(10);
        let last = prefix.last().unwrap().line_segs.last().unwrap();
        // Design rule B22 measures 1136 HU after the last full-width line.
        let top = last.v_pos + last.line_height + 1136;
        let mut prev = -1;
        let mut band = 0;
        let mut used_full = false;
        let mut lines = 0;
        for line in body.iter().flat_map(|p| &p.line_segs) {
            if line.v_pos <= prev {
                band += 1;
            }
            let end = line.v_pos + line.line_height;
            let limit = if band < 2 { height - top } else { height };
            assert!(
                end <= limit,
                "single={single} band={band} line {lines} ends at {end}, available {limit}"
            );
            used_full |= band >= 2 && end > height - top;
            prev = line.v_pos;
            lines += 1;
        }
        assert!(
            used_full && lines >= 115,
            "later columns must reclaim the prefix space"
        );
        let layout = layout_rows(&dir, "spill.hwp");
        let mut right = false;
        let mut later = false;
        for page_rows in layout["pages"].as_array().unwrap() {
            for row in page_rows["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["source_chars"].is_object())
            {
                let x = row["box"]["x0"].as_f64().unwrap();
                let y = row["box"]["y1"].as_f64().unwrap();
                let bottom = page.height.0 - page.margin_bottom.0 - page.margin_footer.0;
                assert!(
                    y <= f64::from(bottom) / 100.0 + 1.0,
                    "single={single} {row:?}"
                );
                if page_rows["page"] == 1 {
                    right |= x > 305.0;
                } else {
                    later |= x < 290.0;
                }
            }
        }
        assert!(
            right && later,
            "expected right column and continuation page"
        );
    }
}

fn divider_origin(doc: &Document) -> Option<f32> {
    divider_origins(doc).first().copied()
}

/// The top of every column divider on the first page, from the body top.
fn divider_origins(doc: &Document) -> Vec<f32> {
    use hwp_render::display::{Item, PathCmd};
    let mut fonts = hwp_render::FontStore::new_isolated();
    let list = hwp_render::layout::layout_document(doc, &mut fonts, &mut Default::default());
    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    let center = page.width.0 as f32 / 200.;
    list.pages[0]
        .items
        .iter()
        .filter_map(|item| {
            if let Item::Path {
                commands,
                stroke: Some(_),
                ..
            } = item
                && let [PathCmd::MoveTo(x, y), PathCmd::LineTo(x2, end)] = commands.as_slice()
                && (*x - center).abs() < 0.1
                && x == x2
            {
                return Some(
                    y.min(*end) - (page.margin_top.0 + page.margin_header.0) as f32 / 100.,
                );
            }
            None
        })
        .collect()
}

#[test]
fn region_matrix_uses_geometry_for_every_source() {
    use hwp_cli::document_spec::{SpecInputFormat, compile_spec, parse_spec};
    let dir = workspace("matrix");
    let mut failures = Vec::new();
    for shape in ["switch", "return", "start"] {
        for prefix in ["text", "table", "cacheless"] {
            for explicit in [false, true] {
                let first = if prefix == "table" {
                    table(1, 40, 10)
                } else {
                    para("Heading")
                };
                let mut blocks = vec![first];
                if shape != "start" {
                    blocks.push(change());
                }
                blocks.push(para("Left"));
                if explicit {
                    blocks.push(json!({"type":"break","kind":"column"}));
                }
                blocks.push(para("Right"));
                if shape == "return" {
                    blocks.extend([json!({"type":"columns","count":1}), para("Tail")]);
                }
                let mut input = spec(Value::Array(blocks));
                if shape == "start" {
                    let mut cols = change();
                    cols.as_object_mut().unwrap().remove("type");
                    input["sections"][0]["columns"] = cols;
                }
                let parsed = parse_spec(&input.to_string(), SpecInputFormat::Json).unwrap();
                for (file, other) in [
                    ("matrix.hwp", "converted.hwpx"),
                    ("matrix.hwpx", "converted.hwp"),
                ] {
                    let compiled = compile_spec(&parsed, &dir, &dir.join(file), false, false, &[])
                        .unwrap()
                        .document;
                    let reopened = compose(&dir, &input, file);
                    // Model a foreign producer without any application metadata.
                    let mut foreign = reopened.clone();
                    foreign.meta = Default::default();
                    foreign.metadata = Default::default();
                    if prefix == "cacheless" {
                        for p in &mut foreign.sections[0].paragraphs {
                            p.line_segs.clear();
                        }
                    }
                    let foreign_file = if file.ends_with(".hwp") {
                        hwp5::write_document(
                            &foreign,
                            &dir.join("source.hwp"),
                            &Default::default(),
                        )
                        .unwrap();
                        "source.hwp"
                    } else {
                        hwpx::write_document(&foreign, &dir.join("source.hwpx")).unwrap();
                        "source.hwpx"
                    };
                    success(run(&dir, &["convert", foreign_file, "-o", other]));
                    let converted = if other.ends_with(".hwp") {
                        hwp5::read_document(&dir.join(other)).unwrap().document
                    } else {
                        hwpx::read_document(&dir.join(other)).unwrap().document
                    };
                    for (source, doc) in [
                        ("spec", compiled),
                        ("reopened", reopened),
                        ("foreign", foreign),
                        ("converted", converted),
                    ] {
                        let actual = divider_origin(&doc);
                        let expected = if shape == "start" {
                            Some(0.)
                        } else {
                            doc.sections[0].paragraphs[1]
                                .line_segs
                                .last()
                                .map(|l| (l.v_pos + l.line_height + 1136) as f32 / 100.)
                        };
                        if actual.is_none()
                            || actual
                                .zip(expected)
                                .is_some_and(|(a, b)| (a - b).abs() > 0.02)
                        {
                            failures.push(format!("{shape} {prefix} break={explicit} {file} {source} {actual:?} vs {expected:?}"));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A body with no saved lines draws each region where its synthesized cache puts it: 1136 HU
/// below the last line box, without that line's spacing. The region matrix has no expected
/// value for a cacheless source, so the two paths are compared here. Texts of one, two and
/// three lines, an empty paragraph, and a two-column region that ends in a return.
#[test]
fn cacheless_regions_open_where_their_synthesized_lines_do() {
    let dir = workspace("cacheless-origin");
    let mut failures = Vec::new();
    let lines = |n: usize| {
        let mut runs = Vec::new();
        for _ in 1..n {
            runs.push(json!({"type":"text","text":"Line"}));
            runs.push(json!({"type":"line_break"}));
        }
        runs.push(json!({"type":"text","text":"Last"}));
        json!({"type":"paragraph","runs":runs})
    };
    for (name, before) in [
        ("one line", lines(1)),
        ("two lines", lines(2)),
        ("three lines", lines(3)),
        ("empty", para("")),
    ] {
        for returns in [false, true] {
            let mut blocks = vec![before.clone(), change(), para("Left"), para("Left")];
            if returns {
                blocks.extend([
                    json!({"type":"columns","count":1}),
                    para("Middle"),
                    change(),
                    para("Last"),
                ]);
            }
            let cached = compose(&dir, &spec(Value::Array(blocks)), "origin.hwp");
            let mut plain = cached.clone();
            for p in &mut plain.sections[0].paragraphs {
                p.line_segs.clear();
            }
            let (want, got) = (divider_origins(&cached), divider_origins(&plain));
            if want.len() != 1 + usize::from(returns)
                || got.len() != want.len()
                || want.iter().zip(&got).any(|(a, b)| (a - b).abs() > 0.02)
            {
                failures.push(format!("{name} returns={returns}: {got:?} vs {want:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn grown_and_captioned_tables_clear_the_next_region() {
    let dir = workspace("table-extent");
    let mut errors = Vec::new();
    for grown in [true, false] {
        let mut block = table(1, 140, 10);
        if grown {
            block["rows"][0]["cells"][0]["blocks"] = json!(vec![para("Line"); 7]);
        }
        let input = spec(json!([block, change(), para("Left")]));
        // Compose refuses a caption here, but other files have one, so take the captioned table of
        // a one-column document.
        block["caption"] = json!({"text":"Caption"});
        let captioned = spec(json!([block]));
        let [cached, plain] = ["extent.hwp", "extent.hwpx"].map(|file| {
            let mut doc = compose(&dir, &input, file);
            if !grown {
                let donor = compose(&dir, &captioned, file);
                doc.sections[0].paragraphs[1] = donor.sections[0].paragraphs[1].clone();
            }
            doc
        });
        let anchor = &cached.sections[0].paragraphs[1];
        let table = anchor
            .controls
            .iter()
            .find_map(|c| match c {
                Control::Table(t) => Some(t),
                _ => None,
            })
            .unwrap();
        let cell = &table.cells[0];
        let last = cell.paragraphs.last().unwrap().line_segs.last().unwrap();
        let margins = table.cell_margins(cell);
        let row = cell
            .height
            .0
            .max(last.v_pos + last.line_height + i32::from(margins[2]) + i32::from(margins[3]));
        let caption = table.caption.as_ref().map_or(0, |cap| {
            cap.gap + cap.paragraphs[0].line_segs[0].line_height
        });
        let outer = table.placement.as_ref().unwrap().out_margins;
        let height = row + caption + i32::from(outer[2]) + i32::from(outer[3]);
        let line = &anchor.line_segs[0];
        let expected = (line.v_pos + height + 1136) as f32 / 100.;
        if line.line_height < height {
            errors.push(format!(
                "grown={grown} line {} < {height}",
                line.line_height
            ));
        }
        // A saved anchor may still hold the height before cell growth or a caption.
        let mut stale = cached.clone();
        let old = &mut stale.sections[0].paragraphs[1].line_segs[0];
        old.line_height = cell.height.0;
        old.text_height = cell.height.0;
        old.baseline_gap = cell.height.0 * 85 / 100;
        for (format, doc) in [("HWP", &cached), ("HWPX", &plain), ("retained", &stale)] {
            let actual = divider_origin(doc).unwrap();
            if (actual - expected).abs() > 0.03 {
                errors.push(format!(
                    "{format} grown={grown} divider {actual} expected {expected}"
                ));
            }
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn native_column_prefix_positions_the_edited_suffix() {
    use hwp_render::lineseg::{
        BodyFlow, BodySeed, NativeBodyCache, synthesize_native_linesegs_seeded,
    };
    let dir = workspace("prefix");
    let input = spec(
        json!([para("Title"),change(),para("Left"),para("More"),{"type":"break","kind":"column"},para("Right"),para("End")]),
    );
    let original = compose(&dir, &input, "prefix.hwp");
    let paras = &original.sections[0].paragraphs;
    assert_eq!(paras.len(), 6);
    let width = paras[2].line_segs[0].seg_width;
    assert!(width < paras[1].line_segs[0].seg_width);
    let mut errors = vec![];
    for edit in 3..6 {
        for seeded in [false, true] {
            let mut doc = original.clone();
            let p = &mut doc.sections[0].paragraphs[edit];
            p.chars.insert(0, hwp_model::HwpChar::Text('A'));
            let source: Vec<_> = paras
                .iter()
                .enumerate()
                .map(|(i, p)| NativeBodyCache {
                    original: Some(p),
                    unchanged: i != edit,
                    floating_original: None,
                    successor_v_pos: None,
                })
                .collect();
            let seed = BodySeed {
                section: 0,
                paragraph: edit,
                v_pos_hu: hwp_render::lineseg::saved_body_cursor(
                    &paras[edit - 1],
                    original.header.para_shapes[paras[edit - 1].para_shape.0 as usize]
                        .spacing_bottom
                        / 2,
                )
                .unwrap(),
            };
            let flow = BodyFlow {
                seeds: if seeded {
                    std::slice::from_ref(&seed)
                } else {
                    &[]
                },
                preserve_nested: true,
            };
            let kept = synthesize_native_linesegs_seeded(
                &mut doc,
                &mut hwp_render::FontStore::new_isolated(),
                &mut Default::default(),
                &flow,
                &[source],
            );
            assert!(kept.starts_with(&(0..edit).map(|i| (0, i)).collect::<Vec<_>>()));
            for (i, p) in doc.sections[0].paragraphs.iter().enumerate().skip(edit) {
                let l = p.line_segs[0];
                let want = paras[i].line_segs[0];
                if (l.seg_width, l.v_pos) != (width, want.v_pos) {
                    errors.push((edit, seeded, i, l.seg_width, l.v_pos, width, want.v_pos));
                }
            }
        }
    }
    assert!(errors.is_empty(), "{errors:?}");
}

/// #881: a kept paragraph can carry a column break in its header and the column flag on its
/// first saved line. Both mark one boundary, so the edited suffix must not move with the flag.
#[test]
fn a_retained_column_break_with_a_line_flag_counts_once() {
    use hwp_model::HwpChar::{CharCtrl, Text};
    use hwp_model::paragraph::ctrl_char;
    use hwp_render::lineseg::{BodyFlow, NativeBodyCache, synthesize_native_linesegs_seeded};
    let dir = workspace("prefix-flag");
    for count in [2, 3] {
        let mut blocks = vec![para("Head"); 15];
        blocks.extend([
            json!({"type":"columns","count":count,"gap_mm":8}),
            para("Left"),
            json!({"type":"break","kind":"column"}),
            para("Right"),
        ]);
        blocks.extend(vec![para("X"); 120]);
        let original = compose(&dir, &spec(Value::Array(blocks)), "flag.hwp");
        let right = original.sections[0]
            .paragraphs
            .iter()
            .position(|p| p.header.break_type & 0x08 != 0)
            .expect("a column break");
        let positions = |flag: u32| {
            let mut original = original.clone();
            original.sections[0].paragraphs[right].line_segs[0].flags &= !3;
            original.sections[0].paragraphs[right].line_segs[0].flags |= flag;
            let mut doc = original.clone();
            // A second line, so no later saved position fits again.
            doc.sections[0].paragraphs[right + 1]
                .chars
                .splice(0..0, [Text('A'), CharCtrl(ctrl_char::LINE_BREAK)]);
            let source = original.sections[0]
                .paragraphs
                .iter()
                .enumerate()
                .map(|(i, p)| NativeBodyCache {
                    original: Some(p),
                    unchanged: i != right + 1,
                    floating_original: None,
                    successor_v_pos: None,
                })
                .collect();
            let kept = synthesize_native_linesegs_seeded(
                &mut doc,
                &mut hwp_render::FontStore::new_isolated(),
                &mut Default::default(),
                &BodyFlow {
                    seeds: &[],
                    preserve_nested: true,
                },
                &[source],
            );
            assert!(kept.contains(&(0, right)), "{count}: the break is kept");
            doc.sections[0].paragraphs[right + 1..]
                .iter()
                .flat_map(|p| &p.line_segs)
                .map(|l| (l.v_pos, l.flags))
                .collect::<Vec<_>>()
        };
        let plain = positions(0);
        assert!(
            plain.windows(2).any(|w| w[1].0 < w[0].0),
            "{count}: the suffix fills its column"
        );
        assert_eq!(positions(2), plain, "{count} columns");
    }
}

#[test]
fn column_fields_keep_the_divider_and_line_width() {
    let dir = workspace("fields");
    for file in ["fields.hwpx", "fields.hwp"] {
        for run in [
            json!({"type":"hyperlink","text":"Link","url":"https://example.org/"}),
            json!({"type":"field","name":"title","value":"Here"}),
        ] {
            let input = spec(
                json!([para("Title"), change(),{"type":"paragraph","runs":[run]},para("More")]),
            );
            let doc = compose(&dir, &input, file);
            assert!(divider_origin(&doc).is_some(), "{file} {run}");
            if file.ends_with(".hwp") {
                let ps = &doc.sections[0].paragraphs;
                assert!(ps[2].line_segs[0].seg_width < ps[1].line_segs[0].seg_width);
            }
        }
    }
}

#[test]
fn column_objects_without_flow_geometry_are_diagnosed() {
    let dir = workspace("support");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    for file in ["unsupported.hwpx", "unsupported.hwp"] {
        for object in [
            json!({"type":"equation","script":"x"}),
            json!({"type":"image","path":"band.png","width_mm":30,"height_mm":10,"placement":"floating"}),
            json!({"type":"paragraph","runs":[{"type":"text","text":"Mixed"},{"type":"image","path":"band.png","width_mm":30,"height_mm":10}]}),
        ] {
            let input = spec(json!([para("Head"), change(), object]));
            refused(&dir, &input, file, "column layout");
        }
    }
}

#[test]
fn measured_column_visual_lines() {
    let dir = workspace("visual");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    for (chart, height, gap, next) in [(false, 8504, 7228, 11304), (true, 11339, 9638, 14139)] {
        for v2 in [false, true] {
            for file in ["visual.hwpx", "visual.hwp"] {
                if chart && file.ends_with(".hwp") {
                    continue;
                }
                let object = if chart {
                    json!({"type":"chart","width_mm":70,"height_mm":40,"data":{"kind":"bar","categories":["A","B"],"series":[{"name":"S","values":[1,2]}]}})
                } else {
                    json!({"type":"image","path":"band.png","width_mm":60,"height_mm":30})
                };
                let mut input = spec(
                    json!([para("Title"),change(),para("Left"),object,para("Next"),{"type":"break","kind":"column"},para("Right"),{"type":"columns","count":1},para("End")]),
                );
                if v2 {
                    input["sections"][0]["blocks"][3] = para("");
                    let content = if chart {
                        json!({"type":"chart","data":object["data"]})
                    } else {
                        json!({"type":"image","path":"band.png"})
                    };
                    input = json!({"version":"2.1","document":input,"visuals":[{"id":"visual","location":{"section":0,"paragraph":3},"alt":"Visual","width_mm":object["width_mm"],"height_mm":object["height_mm"],"content":content}]});
                }
                let mut doc = compose(&dir, &input, file);
                assert!(divider_origin(&doc).is_some(), "{file} {chart} {v2}");
                if file.ends_with(".hwpx") {
                    hwp_render::lineseg::synthesize_linesegs(
                        &mut doc,
                        &mut hwp_render::FontStore::new_isolated(),
                        &mut Default::default(),
                    );
                }
                let ps = &doc.sections[0].paragraphs;
                let line = ps[3].line_segs[0];
                assert_eq!(
                    (
                        line.v_pos,
                        line.line_height,
                        line.text_height,
                        line.baseline_gap,
                        line.line_spacing,
                        line.seg_width
                    ),
                    (1900, height, height, gap, 600, 22960),
                    "{file} {chart} {v2}"
                );
                assert_eq!(ps[4].line_segs[0].v_pos, next);
                if v2 {
                    input["visuals"][0]["width_mm"] = json!(90);
                    refused(&dir, &input, file, "column layout");
                }
                for ctrl in &mut doc.sections[0].paragraphs[3].controls {
                    match ctrl {
                        Control::Picture(p) => {
                            p.placement.get_or_insert_with(Default::default).out_margins[0] = 1
                        }
                        Control::Generic(g) if g.chart.is_some() => {
                            g.chart.as_mut().unwrap().placement.out_margins[0] = 1
                        }
                        _ => {}
                    }
                }
                assert_eq!(
                    hwp_render::layout::unsupported_column_paragraph(&doc.sections[0], |_, w| w
                        + 4),
                    Some((3, false))
                );
            }
        }
    }
}

#[test]
fn right_column_picture_precedes_a_full_width_return() {
    let dir = workspace("right-image");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    let input = spec(
        json!([para("Title"),change(),para("Left"),{"type":"break","kind":"column"},para("Right"),{"type":"image","path":"band.png","width_mm":60,"height_mm":30},{"type":"columns","count":1},para("End")]),
    );
    for file in ["right.hwp", "right.hwpx"] {
        let mut doc = compose(&dir, &input, file);
        assert!(divider_origin(&doc).is_some());
        if file.ends_with(".hwpx") {
            hwp_render::lineseg::synthesize_linesegs(
                &mut doc,
                &mut hwp_render::FontStore::new_isolated(),
                &mut Default::default(),
            );
        }
        let line = doc.sections[0].paragraphs[5].line_segs[0];
        assert_eq!((line.v_pos, line.seg_width), (0, 48188));
    }
}

#[test]
fn grown_native_anchor_reserves_space_for_both_columns() {
    use hwp_render::lineseg::{BodyFlow, NativeBodyCache, synthesize_native_linesegs_seeded};
    let dir = workspace("native-grown");
    let mut blocks = vec![table(1, 140, 10), change()];
    blocks.extend(vec![para("X"); 100]);
    let mut original = compose(&dir, &spec(Value::Array(blocks)), "native.hwp");
    let mut failures = Vec::new();
    // First grow the cell, then edit the paragraph after the retained anchor.
    for edit in [1, 2] {
        let mut doc = original.clone();
        let section = &mut doc.sections[0];
        let page = section.section_def().unwrap().page.unwrap();
        let body = page.height.0
            - page.margin_top.0
            - page.margin_bottom.0
            - page.margin_header.0
            - page.margin_footer.0;
        if edit == 1 {
            let t = section.paragraphs[1]
                .controls
                .iter_mut()
                .find_map(|c| {
                    if let Control::Table(t) = c {
                        Some(t)
                    } else {
                        None
                    }
                })
                .unwrap();
            let mut p = t.cells[0].paragraphs[0].clone();
            p.line_segs.clear();
            t.cells[0].paragraphs = vec![p; 8];
        } else {
            section.paragraphs[edit]
                .chars
                .push(hwp_model::HwpChar::Text('A'));
        }
        let source = original.sections[0]
            .paragraphs
            .iter()
            .enumerate()
            .map(|(i, p)| NativeBodyCache {
                original: Some(p),
                unchanged: i != edit,
                floating_original: None,
                successor_v_pos: None,
            })
            .collect();
        let kept = synthesize_native_linesegs_seeded(
            &mut doc,
            &mut hwp_render::FontStore::new_isolated(),
            &mut Default::default(),
            &BodyFlow {
                seeds: &[],
                preserve_nested: true,
            },
            &[source],
        );
        assert_eq!(kept.contains(&(0, 1)), edit == 2);
        let paragraphs = &doc.sections[0].paragraphs;
        let line = paragraphs[1].line_segs[0];
        let t = paragraphs[1]
            .controls
            .iter()
            .find_map(|c| {
                if let Control::Table(t) = c {
                    Some(t)
                } else {
                    None
                }
            })
            .unwrap();
        let cell = &t.cells[0];
        let last = cell.paragraphs.last().unwrap().line_segs.last().unwrap();
        let margins = t.cell_margins(cell);
        let outer = t.placement.as_ref().unwrap().out_margins;
        let grown = last.v_pos
            + last.line_height
            + i32::from(margins[2])
            + i32::from(margins[3])
            + i32::from(outer[2])
            + i32::from(outer[3]);
        if edit == 1 {
            // The line of the edited table is as tall as the table, as in a fresh compose (#985).
            assert_eq!(line.line_height, grown);
        } else {
            assert!(grown > line.line_height, "{grown} vs {}", line.line_height);
        }
        let top = line.v_pos + grown + 1136;
        let mut previous = -1;
        let mut column = 0;
        for l in paragraphs[2..].iter().flat_map(|p| &p.line_segs) {
            if l.v_pos <= previous {
                column += 1;
            }
            previous = l.v_pos;
            let bottom = if column < 2 { top } else { 0 } + l.v_pos + l.line_height;
            if bottom > body {
                failures.push((edit, column, bottom, body));
                break;
            }
        }
        // A file saved before #985 keeps the height the line had before the table grew.
        let short = original.sections[0].paragraphs[1].line_segs[0];
        original = doc;
        original.sections[0].paragraphs[1].line_segs[0] = short;
    }
    assert!(
        failures.is_empty(),
        "line past body bottom (edited paragraph, column, bottom, body): {failures:?}"
    );
}

/// The paragraph boxes of a document laid out with only the fonts of `dir`, as (page, body
/// paragraph index, top, bottom).
fn fixture_boxes(document: &Document, dir: &Path) -> Vec<(usize, usize, f64, f64)> {
    let mut fonts = hwp_render::FontStore::new_isolated();
    fonts.load_dir(dir);
    let (_, map) = hwp_render::layout::layout_document_with_segments(
        document,
        &mut fonts,
        &mut Default::default(),
    );
    map.rows
        .iter()
        .filter(|row| row.kind == hwp_render::segment_map::kind::PARA)
        .filter_map(|row| {
            let id: Vec<_> = row.id.split('.').collect();
            let bbox = row.bbox.filter(|_| id.len() == 3)?;
            Some((
                row.page,
                id[2].parse().unwrap(),
                f64::from(bbox.y0),
                f64::from(bbox.y1),
            ))
        })
        .collect()
}

/// Rows of a rendered file as (page, body paragraph index, x0, y0, y1).
fn paragraph_boxes(dir: &Path, file: &str) -> Vec<(usize, usize, f64, f64, f64)> {
    let layout = layout_rows(dir, file);
    let mut out = vec![];
    for (page, p) in layout["pages"].as_array().unwrap().iter().enumerate() {
        for row in p["rows"].as_array().unwrap() {
            let id: Vec<_> = row["id"].as_str().unwrap().split('.').collect();
            if row["kind"] == "para" && id.len() == 3 {
                let at = |key: &str| row["box"][key].as_f64().unwrap();
                out.push((
                    page + 1,
                    id[2].parse().unwrap(),
                    at("x0"),
                    at("y0"),
                    at("y1"),
                ));
            }
        }
    }
    out
}

/// #984: a section strip is as wide as a line of the column it stands in, in the saved table and
/// in the drawn page, also where the heading itself changes the columns.
#[test]
fn a_section_strip_is_as_wide_as_its_column() {
    let dir = workspace("strip-width");
    let heading = |text: &str| json!({"type":"paragraph","style":"개요 3","runs":[{"type":"text","text":text}]});
    let wrap = |blocks: Value| {
        let mut document = spec(blocks);
        document["styles"] = json!({"개요 3":{}});
        json!({"version":"2.0","document":document,"report_blocks":{"section_strips":true}})
    };
    let two = json!({"type":"columns","count":2,"gap_mm":8});
    let one = json!({"type":"columns","count":1});
    let input = wrap(json!([
        heading("1. Wide"), two, heading("2. Left"), para("Text"),
        {"type":"break","kind":"column"}, heading("3. Right"),
        one, heading("4. Wide")
    ]));
    for file in ["strips.hwpx", "strips.hwp"] {
        let doc = compose(&dir, &input, file);
        let strips: Vec<i32> = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .filter_map(|c| match c {
                Control::Table(t) => Some(t.cells.iter().map(|c| c.width.0).sum()),
                _ => None,
            })
            .collect();
        // The body is 170 mm wide; two columns share what the 8 mm gap leaves of it.
        assert_eq!(strips, [48188, 22960, 22960, 48188], "{file}");
        let layout = layout_rows(&dir, file);
        let tables: Vec<_> = layout["pages"][0]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["kind"] == "table")
            .map(|row| {
                let x = |key: &str| row["box"][key].as_f64().unwrap();
                (x("x0"), x("x1"))
            })
            .collect();
        let left = 20.0 * 72.0 / 25.4;
        let (body, column, step) = (481.88, 229.60, 252.28);
        let expected = [
            (left, left + body),
            (left, left + column),
            (left + step, left + step + column),
            (left, left + body),
        ];
        assert_eq!(tables.len(), expected.len(), "{file}: {tables:?}");
        for (table, expected) in tables.iter().zip(expected) {
            // Half a point: a cell border is drawn over the edge.
            assert!(
                (table.0 - expected.0).abs() < 0.5 && (table.1 - expected.1).abs() < 0.5,
                "{file}: {tables:?}"
            );
        }
    }
}

/// #984: a column that leaves no room for the title beside the number of a strip is refused at
/// the heading, and a slightly smaller gap is enough.
#[test]
fn a_section_strip_without_room_for_its_title_is_refused() {
    let dir = workspace("strip-room");
    let input = |gap: f64| {
        let mut document = spec(json!([
            {"type":"columns","count":4,"gap_mm":gap},
            {"type":"paragraph","style":"개요 3","runs":[{"type":"text","text":"1. A"}]}
        ]));
        document["styles"] = json!({"개요 3":{}});
        json!({"version":"2.0","document":document,"report_blocks":{"section_strips":true}})
    };
    for file in ["room.hwpx", "room.hwp"] {
        // (170 - 3 * 30.6) / 4 = 19.55 mm, below the 19.597 mm a strip needs.
        for expected in [
            "$.document.sections[0].blocks[1]",
            "a section strip needs a line of at least 19.597 mm",
        ] {
            refused(&dir, &input(30.6), file, expected);
        }
        compose(&dir, &input(30.5), file);
    }
}

/// #984: a letter can be wider than it is high. The title of a strip beside a column is measured with
/// the fonts of the run, here only one, whose `A` is three times as wide as it is high.
#[test]
fn a_section_strip_title_wider_than_its_cell_in_the_font_is_refused_beside_a_column() {
    use hwp_cli::document_spec::SpecInputFormat;
    use hwp_cli::document_spec_v2::{compile_spec_v2_with_fonts, parse_spec_v2};
    let dir = workspace("strip-measured");
    let mut font = font::weight_font("HWP Layout Fixture", 400);
    let advances = [0x02, 0x58, 0x00, 0x64, 0x02, 0x1c];
    let at = font.windows(6).position(|bytes| bytes == advances);
    let at = at.expect("the advance widths") + 4;
    font[at..at + 2].copy_from_slice(&3000u16.to_be_bytes());
    let file = dir.join("wide.ttf");
    fs::write(&file, font).unwrap();
    // The title is 13 pt high, and its cell 32.6, 49.6, 78.0 and 36.9 pt wide.
    for (columns, width, title, fits) in [
        (true, 98, "1. 가 A", false),
        (true, 110, "1. 가 A", true),
        (true, 110, "1. 가\u{a0}A", false),
        (true, 130, "1. 가\u{a0}A", true),
        (false, 68, "1. 가 A", true),
    ] {
        let heading =
            json!({"type":"paragraph","style":"개요 3","runs":[{"type":"text","text":title}]});
        let mut document = spec(if columns {
            json!([{"type":"columns","count":2,"gap_mm":5}, heading])
        } else {
            json!([heading])
        });
        document["page"] =
            json!({"width_mm":width,"height_mm":297,"margin_left_mm":20,"margin_right_mm":20});
        document["styles"] = json!({"개요 3":{}});
        let input =
            json!({"version":"2.0","document":document,"report_blocks":{"section_strips":true}});
        let input = parse_spec_v2(&input.to_string(), SpecInputFormat::Json).unwrap();
        for (output, dry) in [("a.hwpx", true), ("a.hwpx", false), ("a.hwp", false)] {
            let fonts = std::slice::from_ref(&file);
            let done =
                compile_spec_v2_with_fonts(&input, &dir, Path::new(output), dry, &[], Some(fonts));
            let error = done.err().map(|error| format!("{error:?}"));
            assert_eq!(
                error.is_none(),
                fits,
                "{columns} {width} {title}: {error:?}"
            );
            if let Some(error) = error {
                assert!(
                    error.contains("$.document.sections[0].blocks[1]"),
                    "{error}"
                );
                assert!(error.contains("wider than its cell"), "{error}");
            }
        }
    }
}

/// #984: a line never breaks beside a no-break space, so letters that such spaces join can reach
/// into the next column, also after a part of the title that breaks. A document without columns keeps its strip of 150 mm.
#[test]
fn a_section_strip_title_joined_by_no_break_spaces_is_refused_in_a_narrow_column() {
    let dir = workspace("strip-joined");
    let input = |count: u32, width: u32, title: &str| {
        let heading =
            json!({"type":"paragraph","style":"개요 3","runs":[{"type":"text","text":title}]});
        let blocks = match count {
            1 => json!([heading]),
            _ => json!([{"type":"columns","count":count,"gap_mm":5}, heading]),
        };
        let mut document = spec(blocks);
        document["page"] =
            json!({"width_mm":width,"height_mm":297,"margin_left_mm":20,"margin_right_mm":20});
        document["styles"] = json!({"개요 3":{}});
        json!({"version":"2.0","document":document,"report_blocks":{"section_strips":true}})
    };
    let joined = "1. 사\u{a0}업\u{a0}개\u{a0}요";
    for file in ["joined.hwpx", "joined.hwp"] {
        for expected in [
            "$.document.sections[0].blocks[1]",
            "Use ordinary spaces for the no-break spaces in the title",
        ] {
            refused(&dir, &input(2, 105, joined), file, expected);
        }
        compose(&dir, &input(2, 105, "1. 사 업 개 요"), file);
        compose(&dir, &input(2, 148, joined), file);
        let late = "1. 사업추진계획수립\u{a0}및\u{a0}평가";
        refused(&dir, &input(2, 148, late), file, "Use ordinary spaces");
        compose(&dir, &input(2, 210, late), file);
        compose(&dir, &input(2, 148, "1. 사업추진계획수립 및 평가"), file);
        for (width, strip) in [(210, 42520), (105, 18424)] {
            let doc = compose(&dir, &input(1, width, joined), file);
            let widths: Vec<i32> = (doc.sections[0].paragraphs.iter())
                .flat_map(|p| &p.controls)
                .filter_map(|c| match c {
                    Control::Table(t) => Some(t.cells.iter().map(|c| c.width.0).sum()),
                    _ => None,
                })
                .collect();
            assert_eq!(widths, [strip], "{file} {width}");
        }
    }
}

fn synthesized(mut doc: Document) -> Document {
    if doc.sections[0].paragraphs[0].line_segs.is_empty() {
        hwp_render::lineseg::synthesize_linesegs(
            &mut doc,
            &mut hwp_render::FontStore::new_isolated(),
            &mut Default::default(),
        );
    }
    doc
}

/// #881: a full-width region that opens near the page bottom holds one line, and the next line
/// is the first of the following page. Both are saved at `v_pos` 0 and only the advance of the
/// line before (its height and spacing) tells the two apart.
#[test]
fn a_full_width_return_near_the_page_bottom_wraps_where_the_cache_does() {
    use hwp_render::lineseg::{BodyFlow, NativeBodyCache, synthesize_native_linesegs_seeded};
    let dir = workspace("return-wrap");
    let mut wrapped = 0;
    let mut errors = vec![];
    for step in 0..4 {
        let mut strip = table(1, 60, 1);
        strip["rows"][0]["height_mm"] = json!(225. + 0.5 * f64::from(step));
        let mut input = spec(json!([
            para("Title"),
            {"type":"columns","count":2,"gap_mm":8},
            strip,
            {"type":"break","kind":"column"},
            para("Right"),
            {"type":"columns","count":1},
            para("E0"),
            para("E1"),
            para("E2"),
            para("E3")
        ]));
        input["page"]["height_mm"] = json!(297);
        let original = compose(&dir, &input, "return.hwp");
        let paras = &original.sections[0].paragraphs;
        let first = paras.len() - 4;
        let saved: Vec<_> = paras[first..]
            .iter()
            .map(|p| p.line_segs[0].v_pos)
            .collect();
        if saved[0] != 0 || saved[1] != 0 {
            continue;
        }
        wrapped += 1;
        let pages: Vec<_> = paragraph_boxes(&dir, "return.hwp")
            .into_iter()
            .filter(|row| row.1 >= first)
            .map(|row| row.0)
            .collect();
        if pages[0] + 1 != pages[1] || pages[1..] != [pages[1]; 3] {
            errors.push(format!("{step} render: pages {pages:?}, saved {saved:?}"));
        }
        for edit in first + 2..paras.len() {
            let mut doc = original.clone();
            doc.sections[0].paragraphs[edit]
                .chars
                .insert(0, hwp_model::HwpChar::Text('A'));
            let source = paras
                .iter()
                .enumerate()
                .map(|(i, p)| NativeBodyCache {
                    original: Some(p),
                    unchanged: i != edit,
                    floating_original: None,
                    successor_v_pos: None,
                })
                .collect();
            synthesize_native_linesegs_seeded(
                &mut doc,
                &mut hwp_render::FontStore::new_isolated(),
                &mut Default::default(),
                &BodyFlow {
                    seeds: &[],
                    preserve_nested: true,
                },
                &[source],
            );
            let edited: Vec<_> = doc.sections[0].paragraphs[first..]
                .iter()
                .map(|p| p.line_segs[0].v_pos)
                .collect();
            if edited != saved {
                errors.push(format!(
                    "{step} edit {edit}: {edited:?}, expected {saved:?}"
                ));
            }
        }
    }
    assert!(wrapped > 0, "no height reaches the wrap");
    assert!(errors.is_empty(), "{errors:#?}");
}

/// #881: a hard break in a full-width paragraph of a section with columns advances one line,
/// not two, whether the lines come from a cache or not.
#[test]
fn a_full_width_hard_break_advances_one_line() {
    let dir = workspace("full-width-break");
    let two = json!({"type":"paragraph","runs":[
        {"type":"text","text":"Mast"},{"type":"line_break"},{"type":"text","text":"Two"}
    ]});
    let input = spec(json!([
        two, change(), para("Left"), {"type":"break","kind":"column"}, para("Right"),
        {"type":"columns","count":1}, two, para("End")
    ]));
    for file in ["break.hwpx", "break.hwp"] {
        let doc = compose(&dir, &input, file);
        let boxes = paragraph_boxes(&dir, file);
        // Paragraph 0 only carries the section definition.
        for index in [1, 4] {
            let rows: Vec<_> = boxes.iter().filter(|row| row.1 == index).collect();
            let top = rows.iter().map(|r| r.3).fold(f64::MAX, f64::min);
            let bottom = rows.iter().map(|r| r.4).fold(0., f64::max);
            // Two 10 pt lines 16 pt apart: less than two and a half advances in total.
            assert!(
                (20. ..34.).contains(&(bottom - top)),
                "{file} {index}: {rows:?}"
            );
        }
        // The region opens one line advance lower than under a one-line title.
        let mut single = input.clone();
        single["sections"][0]["blocks"][0] = para("Mast");
        let above = divider_origin(&compose(&dir, &single, &format!("one-{file}"))).unwrap();
        let origin = divider_origin(&doc).unwrap();
        assert!(
            (origin - above - 16.).abs() < 0.02,
            "{file}: {above} {origin}"
        );
    }
}

/// #881: the body of a rotated page or a page with a binding gutter. The line widths are what
/// Hangul 12.30.0 saved for the same pages (rule 07, "Page body width").
#[test]
fn page_orientation_and_gutter_set_the_body_and_column_width() {
    let dir = workspace("page-body");
    for (orientation, gutter, one, two, paper, left) in [
        ("portrait", 0, 48188, 22960, [59528, 84189], 20.),
        ("portrait", 20, 42520, 20124, [59528, 84189], 40.),
        ("landscape", 0, 72848, 35288, [59528, 84189], 20.),
        ("landscape", 20, 67180, 32456, [59528, 84189], 40.),
    ] {
        for file in ["page.hwpx", "page.hwp", "plain.hwpx", "plain.hwp"] {
            let case = format!("{orientation} {gutter} {file}");
            let plain = file.starts_with("plain");
            let mut input = if plain {
                spec(json!([para("Head"), para("Body")]))
            } else {
                spec(
                    json!([para("Head"), change(), para("Left"), {"type":"break","kind":"column"}, para("Right")]),
                )
            };
            input["page"] = json!({"width_mm":210,"height_mm":297,"orientation":orientation,"gutter_mm":gutter});
            let doc = synthesized(compose(&dir, &input, file));
            let page = doc.sections[0].section_def().unwrap().page.unwrap();
            // Hangul stores the portrait extent and marks the rotation with the attribute.
            assert_eq!([page.width.0, page.height.0], paper, "{case}");
            assert_eq!(page.attr & 1 == 1, orientation == "landscape", "{case}");
            let widths: Vec<_> = doc.sections[0]
                .paragraphs
                .iter()
                .map(|p| p.line_segs[0].seg_width)
                .collect();
            let want = if plain {
                vec![one; 3]
            } else {
                vec![one, one, two, two]
            };
            assert_eq!(widths, want, "{case}");

            // WordprocessingML stores the extent as drawn.
            success(run(&dir, &["convert", file, "-o", &format!("{file}.docx")]));
            let mut docx =
                zip::ZipArchive::new(fs::File::open(dir.join(format!("{file}.docx"))).unwrap())
                    .unwrap();
            let body = std::io::read_to_string(docx.by_name("word/document.xml").unwrap()).unwrap();
            let size = if orientation == "landscape" {
                r#"<w:pgSz w:w="16837" w:h="11905" w:orient="landscape"/>"#
            } else {
                r#"<w:pgSz w:w="11905" w:h="16837"/>"#
            };
            assert!(body.contains(size), "{case}: {body}");

            let layout = layout_rows(&dir, file);
            let size = |key: &str| layout["pages"][0][key].as_f64().unwrap();
            assert_eq!(
                size("width_pt") > size("height_pt"),
                orientation == "landscape",
                "{case}"
            );
            let pt = |mm: f64| mm / 25.4 * 72.;
            let boxes = paragraph_boxes(&dir, file);
            assert!(
                (boxes[0].2 - pt(left)).abs() < 1.5,
                "{case}: the body starts at {left} mm: {boxes:?}"
            );
            if !plain {
                let right = pt(left) + (f64::from(two) + 2268.) / 100.;
                assert!(
                    (boxes.last().unwrap().2 - right).abs() < 1.5,
                    "{case}: the right column starts at {right}: {boxes:?}"
                );
            }
        }
    }
}

/// #881: a visual is checked against the width a column really has: without the gutter, along
/// the rotated paper, and without rejecting an exact fit for a rounding difference of 1 HWPUNIT.
#[test]
fn column_visuals_are_checked_against_the_usable_width() {
    let dir = workspace("usable-width");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    for (page, count, gap, fits, wide) in [
        (json!({"width_mm":210,"height_mm":297}), 4, 6, 38., 38.5),
        (
            json!({"width_mm":210,"height_mm":297,"gutter_mm":20}),
            2,
            8,
            71.,
            76.,
        ),
        (
            json!({"width_mm":210,"height_mm":297,"orientation":"landscape"}),
            2,
            8,
            124.5,
            125.5,
        ),
        (
            json!({"width_mm":210,"height_mm":297,"orientation":"landscape","gutter_mm":20}),
            2,
            8,
            114.5,
            115.5,
        ),
    ] {
        for v2 in [false, true] {
            for file in ["fit.hwpx", "fit.hwp"] {
                let build = |width: f64| {
                    let object =
                        json!({"type":"image","path":"band.png","width_mm":width,"height_mm":10});
                    let mut input = spec(json!([
                        para("Head"),
                        {"type":"columns","count":count,"gap_mm":gap},
                        if v2 { para("") } else { object }
                    ]));
                    input["page"] = page.clone();
                    if v2 {
                        input = json!({"version":"2.1","document":input,"visuals":[{
                            "id":"visual","location":{"section":0,"paragraph":2},"alt":"Visual",
                            "width_mm":width,"height_mm":10,
                            "content":{"type":"image","path":"band.png"}}]});
                    }
                    input
                };
                compose(&dir, &build(fits), file);
                refused(
                    &dir,
                    &build(wide),
                    file,
                    if v2 { "column layout" } else { "wide" },
                );
            }
        }
    }
}

/// #881 AC7: a table of contents inserts a table that a section with columns does not place yet
/// (#984), so compose refuses the combination by name.
#[test]
fn report_blocks_with_columns_are_refused_by_name() {
    let dir = workspace("report-blocks");
    let heading = json!({"type":"paragraph","style":"개요 2","runs":[{"type":"text","text":"H"}]});
    let two = json!({"type":"columns","count":2,"gap_mm":8});
    let mut leading = spec(json!([heading, para("Left")]));
    leading["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
    let later = spec(json!([heading, two, para("Left")]));
    let mut second = spec(json!([heading]));
    second["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({"blocks":[para("Head"), two, para("Left")]}));
    let one = spec(json!([heading, {"type":"columns","count":1}, para("Body")]));
    for block in ["toc", "body_toc"] {
        let wrap = |document: &Value| {
            let mut document = document.clone();
            document["styles"] = json!({"개요 2":{},"본문":{}});
            if block != "body_toc" {
                return json!({"version":"2.0","document":document,"report_blocks":{block:true}});
            }
            // The contents of a numbered body need a section before it.
            let sections = document["sections"].as_array_mut().unwrap();
            sections.insert(0, json!({"blocks":[para("Cover")]}));
            sections[1]["id"] = json!("body");
            let range = json!({"first_section":"body","last_section":"body"});
            json!({"version":"2.1","document":document,"report_blocks":{block:range}})
        };
        for file in ["blocks.hwpx", "blocks.hwp"] {
            for document in [&leading, &later, &second] {
                refused(
                    &dir,
                    &wrap(document),
                    file,
                    &format!("$.report_blocks.{block}"),
                );
                refused(&dir, &wrap(document), file, "single-column");
                refused(&dir, &wrap(document), file, "a multi-column section yet");
            }
            compose(&dir, &wrap(&one), file);
        }
    }
}

/// #881: a table that does not fit below the left column's text but fits the empty right column
/// goes there, as the synthesized cache of the `.hwp` file does, and not to the next page.
#[test]
fn a_table_too_tall_for_the_left_column_uses_the_right_one() {
    let dir = workspace("table-column");
    for file in ["table.hwp", "table.hwpx"] {
        let mut right = Vec::new();
        for lines in 14..=19 {
            let mut blocks = vec![para("Title"), change()];
            blocks.extend((0..lines).map(|i| para(&format!("L{i}"))));
            blocks.extend([table(1, 40, 21), para("End")]);
            compose(&dir, &spec(json!(blocks)), file);
            let layout = layout_rows(&dir, file);
            let pages = layout["pages"].as_array().unwrap();
            // System fonts set the page count, so only the golden run checks it.
            if std::env::var("HWP_GOLDEN").as_deref() == Ok("1") {
                assert_eq!(pages.len(), 1, "{file} after {lines} lines");
            }
            let rows = pages[0]["rows"].as_array().unwrap();
            let at = |row: &Value, edge: &str| row["box"][edge].as_f64().unwrap();
            let table = rows.iter().find(|row| row["kind"] == "table").unwrap();
            // All the text before the table stays in the left column. The paragraph after a table
            // on the left may already start the right one.
            let index = |row: &Value| -> usize {
                let id = row["id"].as_str().unwrap();
                id.split('.').nth(2).unwrap().parse().unwrap()
            };
            assert!(
                rows.iter()
                    .filter(|row| index(row) < index(table))
                    .all(|row| at(row, "x0") < 297.),
                "{file} after {lines} lines"
            );
            right.push(at(table, "x0") > 297.);
        }
        // The two formats differ by the space above the full-width title, so the first table that
        // moves is not the same one. Each moves within this range.
        assert!(right.is_sorted(), "{file}: {right:?}");
        assert_eq!((right[0], right[5]), (false, true), "{file}: {right:?}");
    }
}

/// #881: a kept group cannot follow a column change yet, so the rule is refused by name, whether it
/// comes from the block or from a style and wherever the section turns multi-column.
#[test]
fn keep_rules_in_a_multi_column_section_are_refused_by_name() {
    let dir = workspace("keep-rules");
    let with = |mut block: Value, rule: &str, value: bool| {
        block[rule] = json!(value);
        block
    };
    let mut styled = para("Styled");
    styled["style"] = json!("Child");
    let mut cases = vec![
        (
            with(table(1, 40, 10), "keep_with_next", true),
            "keep_with_next",
        ),
        (styled.clone(), "keep_lines"),
    ];
    for rule in ["keep_with_next", "keep_lines"] {
        cases.push((with(para("Kept"), rule, true), rule));
    }
    let wrap = |blocks: Value, leading: bool| {
        let mut input = spec(blocks);
        input["styles"] = json!({"Parent":{"keep_lines":true},"Child":{"based_on":"Parent"}});
        if leading {
            input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
        }
        input
    };
    for file in ["keep.hwpx", "keep.hwp"] {
        for (block, rule) in &cases {
            let mut outer = table(1, 60, 20);
            outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), block]);
            let cell = ".rows[0].cells[0].blocks[1]";
            for (input, path) in [
                (wrap(json!([block, change(), para("Left")]), false), "0]"),
                (wrap(json!([para("Head"), change(), block]), false), "2]"),
                (wrap(json!([para("Left"), block]), true), "1]"),
                (
                    wrap(json!([outer, change(), para("Left")]), false),
                    &format!("0]{cell}"),
                ),
                (
                    wrap(json!([para("Left"), outer]), true),
                    &format!("1]{cell}"),
                ),
            ] {
                refused(&dir, &input, file, &format!("$.sections[0].blocks[{path}"));
                refused(
                    &dir,
                    &input,
                    file,
                    &format!("{rule} cannot be combined with the multi-column layout"),
                );
                refused(&dir, &input, file, &format!("Set {rule} to false"));
            }
            // Another section may keep its rule, and one column takes it as before.
            let mut other = wrap(json!([para("Head"), change(), para("Left")]), false);
            other["sections"]
                .as_array_mut()
                .unwrap()
                .push(json!({"blocks":[block, para("End")]}));
            compose(&dir, &other, file);
        }
        let off = with(styled.clone(), "keep_lines", false);
        compose(
            &dir,
            &wrap(json!([off, change(), para("Left")]), false),
            file,
        );
    }
}

/// #881: the next region would start over a line closer than its own height, and a caption is not
/// measured, so compose refuses both by name wherever the section turns multi-column.
#[test]
fn captions_and_tight_lines_in_a_multi_column_section_are_refused() {
    let dir = workspace("tight-lines");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    let caption = |mut block: Value, caption: Value| {
        block["caption"] = caption;
        (
            block,
            "a caption cannot be combined with the multi-column layout",
            "Remove caption from this block",
        )
    };
    let image = || json!({"type":"image","path":"band.png","width_mm":30,"height_mm":10});
    let english = json!({"text":"표 1","caption_en":"Table 1"});
    let styled = |style: &str| {
        let mut block = para("Styled");
        block["style"] = json!(style);
        block
    };
    let cases = [
        caption(table(1, 40, 10), json!({"text":"표 1"})),
        caption(table(1, 40, 10), english.clone()),
        caption(image(), json!({"text":"그림 1"})),
        caption(image(), english),
        (
            styled("Child"),
            "line_height_percent below 100 cannot be combined with the multi-column layout",
            "Set line_height_percent to 100 or more",
        ),
    ];
    let wrap = |blocks: Value, leading: bool| {
        let mut input = spec(blocks);
        input["styles"] = json!({
            "Parent":{"line_height_percent":99},"Child":{"based_on":"Parent"},
            "Full":{"line_height_percent":100}
        });
        if leading {
            input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
        }
        input
    };
    for file in ["tight.hwpx", "tight.hwp"] {
        for (block, reason, remedy) in &cases {
            // The rule reaches a block in a table cell, which grows the row the same way.
            let mut outer = table(1, 60, 20);
            outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), block]);
            for (block, cell) in [(block, ""), (&outer, ".rows[0].cells[0].blocks[1]")] {
                for (input, at) in [
                    (wrap(json!([block, change(), para("Left")]), false), 0),
                    (wrap(json!([para("Head"), change(), block]), false), 2),
                    (wrap(json!([para("Left"), block]), true), 1),
                    (
                        wrap(
                            json!([para("Head"), {"type":"break","kind":"section"}, change(), block]),
                            false,
                        ),
                        3,
                    ),
                ] {
                    let path = format!("$.sections[0].blocks[{at}]{cell}");
                    for expected in [*reason, *remedy, path.as_str()] {
                        refused(&dir, &input, file, expected);
                    }
                }
            }
            // A header is laid out across the page.
            let mut header = wrap(json!([para("Head"), change(), para("Left")]), false);
            header["sections"][0]["header"] = json!({"default":[outer]});
            compose(&dir, &header, file);
            // The layout check also covers a spec that wraps this one.
            let v2 = json!({"version":"2.1","document":
                wrap(json!([para("Head"), change(), block]), false)});
            refused(&dir, &v2, file, reason);
            // Another section takes the block as before.
            let mut other = wrap(json!([para("Head"), change(), para("Left")]), false);
            other["sections"]
                .as_array_mut()
                .unwrap()
                .push(json!({"blocks":[block, para("End")]}));
            compose(&dir, &other, file);
        }
        compose(
            &dir,
            &wrap(json!([styled("Full"), change(), para("Left")]), false),
            file,
        );
    }
}

/// #881: compose does not know which stop a tab reaches, and the leader of one past the line is
/// drawn over the next column. A section with several columns refuses every tab in its text.
#[test]
fn tabs_are_refused_in_a_multi_column_section() {
    let dir = workspace("tabs");
    let tabbed = |style: &str| {
        let mut block = para("Name\tPage");
        block["style"] = json!(style);
        block
    };
    let input = |blocks: Value, columns: bool| {
        let mut input = spec(blocks);
        input["styles"] = json!({
            "Plain":{},
            "Stops":{"tab_stops":[{"position_mm":40,"align":"right","leader":"solid"}]}
        });
        if columns {
            input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
        }
        input
    };
    let in_cell = |width: u32, block: Value| {
        let mut outer = table(1, width, 20);
        outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), block]);
        outer
    };
    let field = json!({"type":"field","name":"total","value":"Name\tPage"});
    let mut untabbed = para("Name");
    untabbed["style"] = json!("Stops");
    for file in ["tabs.hwpx", "tabs.hwp"] {
        for (block, cell) in [
            (para("Name\tPage"), ""),
            (tabbed("Plain"), ""),
            (tabbed("Stops"), ""),
            (field.clone(), ""),
            (in_cell(60, tabbed("Stops")), ".rows[0].cells[0].blocks[1]"),
            (
                in_cell(60, in_cell(40, para("Name\tPage"))),
                ".rows[0].cells[0].blocks[1].rows[0].cells[0].blocks[1]",
            ),
        ] {
            // Columns for the whole section, after the block and before it.
            for (blocks, columns, at) in [
                (json!([para("Head"), block]), true, 1),
                (json!([block, change(), para("Left")]), false, 0),
                (json!([para("Head"), change(), block]), false, 2),
            ] {
                for expected in [
                    "a tab character cannot be combined",
                    "Remove the tab from the text of this block",
                    &format!("$.sections[0].blocks[{at}]{cell}"),
                ] {
                    refused(&dir, &input(blocks.clone(), columns), file, expected);
                }
            }
        }
        // Stops without a tab in the text, a header, which is laid out across the page, and
        // sections in one column keep composing.
        let mut accepted = input(json!([untabbed, in_cell(60, untabbed.clone())]), true);
        accepted["sections"][0]["header"] = json!({"default":[tabbed("Stops")]});
        accepted["sections"]
            .as_array_mut()
            .unwrap()
            .push(json!({"blocks":[tabbed("Stops"), in_cell(60, tabbed("Stops")), field]}));
        compose(&dir, &accepted, file);
    }
}

/// #881: an image wider than its table cell reaches the text of the next column. A section in one
/// column and a header take it as before.
#[test]
fn a_cell_image_wider_than_its_cell_is_refused_in_a_multi_column_section() {
    let dir = workspace("cell-image");
    image::RgbImage::new(6, 1)
        .save(dir.join("band.png"))
        .unwrap();
    // Without a row height or cell formatting, only the column layout checks the cell width.
    let plain = |n: usize, width: u32| {
        let mut block = table(n, width, 15);
        block["rows"][0]
            .as_object_mut()
            .unwrap()
            .remove("height_mm");
        block
    };
    let holder = |width: f32| {
        let mut block = plain(2, 40);
        block["rows"][0]["cells"][1]["blocks"] =
            json!([{"type":"image","path":"band.png","width_mm":width,"height_mm":10}]);
        block
    };
    let nested = |width: f32| {
        let mut block = plain(1, 80);
        let mut inner = plain(1, 40);
        inner["rows"][0]["cells"][0]["blocks"] =
            holder(width)["rows"][0]["cells"][1]["blocks"].clone();
        block["rows"][0]["cells"][0]["blocks"] = json!([inner]);
        block
    };
    for file in ["cell.hwpx", "cell.hwp"] {
        for (block, cell) in [
            (holder(60.0), ".rows[0].cells[1].blocks[0]"),
            (
                nested(60.0),
                ".rows[0].cells[0].blocks[0].rows[0].cells[0].blocks[0]",
            ),
        ] {
            for (blocks, at) in [
                (json!([para("Head"), change(), block]), 2),
                (json!([block, change(), para("Left")]), 0),
            ] {
                let path = format!("$.sections[0].blocks[{at}]{cell}.width_mm");
                refused(&dir, &spec(blocks.clone()), file, "column width 36.403 mm");
                refused(&dir, &spec(blocks), file, &path);
            }
            compose(&dir, &spec(json!([para("Head"), block])), file);
        }
        // The usable width of a 40 mm cell leaves out the 1.8 mm margins of its sides.
        compose(
            &dir,
            &spec(json!([para("Head"), change(), holder(36.0)])),
            file,
        );
    }
    // A header is laid out across the page.
    let mut header = spec(json!([para("Head"), change(), para("Left")]));
    header["sections"][0]["header"] = json!({"default":[holder(60.0)]});
    for file in ["cell.hwp", "cell.hwpx"] {
        compose(&dir, &header, file);
    }
}

/// #881 AC11: the row height leaves these objects out, so the next region would start inside the
/// table (#1000). Compose refuses them by name in a cell at any depth.
#[test]
fn unmeasured_cell_objects_are_refused_in_a_multi_column_section() {
    let dir = workspace("cell-objects");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let text = || json!({"type":"text","text":"Mixed"});
    let image = || json!({"type":"image","path":"dot.png","width_mm":20,"height_mm":45});
    let equation = json!({"type":"equation","script":"a over b","width_mm":20,"height_mm":45});
    let runs = |runs: Value| json!({"type":"paragraph","runs":runs});
    let chart = json!({"type":"chart","width_mm":30,"height_mm":45,"data":{"kind":"bar",
        "categories":["A"],"series":[{"name":"S","values":[1]}]}});
    let within = |width: u32, block: &Value| {
        let mut outer = table(1, width, 10);
        outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), block]);
        outer
    };
    let shared = "an image that shares a table cell paragraph with text or another object";
    let own = "Give each image in the cell a paragraph of its own";
    let mut floating = image();
    floating["placement"] = json!("floating");
    let afloat = "a floating image in a table cell";
    let inline = "Set placement to inline on this image";
    let formula = "an equation in a table cell";
    let single = "Move it to a single-column section";
    let cases = [
        (
            table(1, 30, 45),
            "a table inside a table cell",
            "Move it out of the cell",
        ),
        (chart, "a chart or drawing in a table cell", "Move it out"),
        (equation.clone(), formula, single),
        (runs(json!([text(), equation])), formula, single),
        (runs(json!([text(), image()])), shared, own),
        (runs(json!([image(), image()])), shared, own),
        (floating, afloat, inline),
    ];
    for file in ["cell.hwpx", "cell.hwp"] {
        for (object, what, remedy) in &cases {
            // No `.hwp` holds a chart, with or without columns.
            if object["type"] == "chart" && file == "cell.hwp" {
                continue;
            }
            let once = within(60, object);
            let twice = within(70, &once);
            let inner = ".rows[0].cells[0].blocks[1]";
            let deep = format!("{inner}{inner}");
            for (block, cell) in [(&once, inner), (&twice, deep.as_str())] {
                // Columns for the whole section, after the block and before it.
                for (blocks, columns, at) in [
                    (json!([para("Head"), block]), true, 1),
                    (json!([block, change(), para("Left")]), false, 0),
                    (json!([para("Head"), change(), block]), false, 2),
                ] {
                    let mut input = spec(blocks);
                    if columns {
                        input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
                    }
                    let message = format!("{what} cannot be combined with the multi-column layout");
                    let path = format!("\"$.sections[0].blocks[{at}]{cell}\"");
                    for expected in [message.as_str(), remedy, path.as_str()] {
                        refused(&dir, &input, file, expected);
                    }
                }
            }
            // One column takes the same content, and so does a header, which is laid out across
            // the page. HWP output with a picture there fails its own check without columns (#880).
            compose(&dir, &spec(json!([para("Head"), twice])), file);
            if file == "cell.hwpx" || ![shared, afloat].contains(what) {
                let mut header = spec(json!([para("Head"), change(), para("Left")]));
                header["sections"][0]["header"] = json!({"default":[once]});
                compose(&dir, &header, file);
            }
        }
        // The height of an image alone in its paragraph is measured.
        let alone = within(60, &image());
        compose(&dir, &spec(json!([alone, change(), alone])), file);
    }
}

/// #881 AC11: the synthesized line of a table can be lower than its grid when only merged cells
/// cover a row and a cell ends in a line break (#1013). Compose refuses the two together.
#[test]
fn a_cell_line_break_beside_merged_rows_is_refused_in_a_multi_column_section() {
    let dir = workspace("cell-line-break");
    let ends = |runs: Value| json!([{"type":"paragraph","runs":runs}]);
    let text = json!({"type":"text","text":"Cell"});
    let line = json!({"type":"line_break"});
    let broken = ends(json!([text, line]));
    let inside = ends(json!([text, line, text]));
    let cell = |span: u32, blocks: &Value| json!({"row_span":span,"blocks":blocks});
    // The middle row holds the start of a merged cell and the end of another, and nothing else.
    let staggered = |blocks: &Value| {
        let plain = json!([para("Cell")]);
        json!({"type":"table","placement":"inline","columns":[{"width_mm":30},{"width_mm":30}],
            "rows":[{"height_mm":10,"cells":[cell(2, blocks), cell(1, &plain)]},
                {"height_mm":10,"cells":[cell(2, &plain)]},
                {"height_mm":10,"cells":[cell(1, &plain)]}]})
    };
    // The same cell and break, with a cell of its own in every row.
    let mut own_rows = staggered(&broken);
    own_rows["rows"][1]["cells"][0]["row_span"] = json!(1);
    own_rows["rows"][2]["cells"] = json!([cell(1, &broken), cell(1, &broken)]);
    let what = "a line break at the end of a cell in a table with a row where every cell is merged";
    for file in ["break.hwpx", "break.hwp"] {
        let block = staggered(&broken);
        for (blocks, columns, at) in [
            (json!([para("Head"), block]), true, 1),
            (json!([block, change(), para("Left")]), false, 0),
            (json!([para("Head"), change(), block]), false, 2),
        ] {
            let mut input = spec(blocks);
            if columns {
                input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
            }
            let message = format!("{what} cannot be combined with the multi-column layout");
            let path = format!("\"$.sections[0].blocks[{at}]\"");
            let remedy = "Remove the line break, or give each row a cell with row_span 1";
            for expected in [message.as_str(), remedy, path.as_str()] {
                refused(&dir, &input, file, expected);
            }
        }
        // One column and a header take the table, and columns take each half of the pair.
        compose(&dir, &spec(json!([para("Head"), block])), file);
        let mut header = spec(json!([para("Head"), change(), para("Left")]));
        header["sections"][0]["header"] = json!({"default":[block]});
        compose(&dir, &header, file);
        for table in [&staggered(&inside), &own_rows] {
            compose(&dir, &spec(json!([table, change(), table])), file);
        }
    }
}

/// #881 AC12: the saved line of a table counts the first character size of a cell paragraph only
/// (#987), so larger text after it would let the next region start inside the table.
#[test]
fn larger_text_later_in_a_cell_paragraph_is_refused_in_a_multi_column_section() {
    let dir = workspace("cell-mixed-sizes");
    let run = |text: &str, size: f64| json!({"type":"text","text":text,"font_size_pt":size});
    let paragraph = |runs: Value| json!({"type":"paragraph","runs":runs});
    let grown = paragraph(json!([run("small ", 10.0), run("large", 24.0)]));
    let after_break = paragraph(json!([run("a", 10.0), {"type":"line_break"}, run("b", 12.0)]));
    let sorted = paragraph(json!([run("large ", 24.0), run("small", 10.0)]));
    let alone = paragraph(json!([run("large", 24.0)]));
    let holding = |blocks: Value| {
        let mut table = table(1, 60, 10);
        table["rows"][0]["cells"][0]["blocks"] = blocks;
        table
    };
    let what = "text larger than the first character of its paragraph in a table cell";
    for file in ["mixed.hwpx", "mixed.hwp"] {
        for first in [&grown, &after_break] {
            let block = holding(json!([para("Cell"), first]));
            for (blocks, columns, at) in [
                (json!([para("Head"), block]), true, 1),
                (json!([block, change(), para("Left")]), false, 0),
                (json!([para("Head"), change(), block]), false, 2),
            ] {
                let mut input = spec(blocks);
                if columns {
                    input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
                }
                let message = format!("{what} cannot be combined with the multi-column layout");
                let path = format!("\"$.sections[0].blocks[{at}].rows[0].cells[0].blocks[1]\"");
                let remedy = "Put the larger text first or in a paragraph of its own";
                for expected in [message.as_str(), remedy, path.as_str()] {
                    refused(&dir, &input, file, expected);
                }
            }
            // One column takes the cell.
            compose(&dir, &spec(json!([para("Head"), block])), file);
        }
        // Both remedies compose, and so does the paragraph outside a table.
        let kept = holding(json!([sorted, para("Cell"), alone]));
        compose(&dir, &spec(json!([grown, kept, change(), kept])), file);
    }
}

/// #881 AC12: a field or link that opens a cell paragraph has the size of its own text from its
/// start, so it is no larger text after a smaller first character.
#[test]
fn a_leading_field_in_a_cell_sets_the_size_of_its_line() {
    let dir = workspace("cell-leading-field");
    let field = json!({"type":"field","name":"who","value":"Name"});
    let styled = |mut value: Value, style: &str| {
        value["style"] = json!(style);
        value
    };
    let paragraph = |runs: Value| json!({"type":"paragraph","runs":runs});
    let link = json!({"type":"hyperlink","text":"Link","url":"https://example.org/"});
    let text = json!({"type":"text","text":" x"});
    let large = json!({"type":"text","text":" x","font_size_pt":24});
    let page = |blocks: Value| {
        let mut table = table(1, 60, 10);
        table["rows"][0]["cells"][0]["blocks"] = blocks;
        let mut input = spec(json!([para("Head"), table, change(), para("Left")]));
        input["styles"] = json!({"big":{"font_size_pt":24},"small":{"font_size_pt":7}});
        input
    };
    for file in ["field.hwpx", "field.hwp"] {
        for (block, size) in [
            (styled(field.clone(), "big"), 2400),
            (paragraph(json!([styled(field.clone(), "big"), text])), 2400),
            // A link takes the size of the default text.
            (styled(paragraph(json!([link, text])), "small"), 1000),
        ] {
            let doc = compose(&dir, &page(json!([block])), file);
            let cells = doc.sections[0].paragraphs.iter().flat_map(|p| &p.controls);
            let table = cells
                .filter_map(|c| match c {
                    Control::Table(table) => Some(table),
                    _ => None,
                })
                .next()
                .unwrap();
            let held = &table.cells[0].paragraphs[0];
            let (at, shape) = held.char_shape_runs[0];
            let base = doc.header.char_shapes[usize::from(shape.0)].base_size;
            assert_eq!((at, base), (0, size), "{file}: {block}");
        }
        // Text that really grows after the field is still refused.
        for runs in [json!([field, large]), json!([link, large])] {
            let input = page(json!([paragraph(runs)]));
            refused(&dir, &input, file, "text larger than the first character");
        }
    }
}

/// #881 AC11: the same rule covers an image that spec 2.1 places in a cell paragraph.
#[test]
fn a_cell_visual_beside_text_is_refused_in_a_multi_column_section() {
    let dir = workspace("cell-visual");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let page = |text: &str, columns: bool| {
        let mut photos = table(1, 60, 10);
        photos["id"] = json!("photos");
        photos["rows"][0]["cells"][0]["blocks"] = json!([para(text)]);
        let mut blocks = vec![para("Head"), photos];
        if columns {
            blocks.extend([change(), para("Left")]);
        }
        let visual = |id: &str, location: Value| {
            json!({"id":id,"location":location,"alt":"Dot","width_mm":30,"height_mm":45,
                "content":{"type":"image","path":"dot.png"}})
        };
        blocks.push(para(""));
        let last = blocks.len() - usize::from(columns);
        json!({"version":"2.1","document":spec(json!(blocks)),"visuals":[
            visual("body", json!({"section":0,"paragraph":last})),
            visual("photo", json!({"section":0,
                "cell":{"table":"photos","row":0,"column":0,"paragraph":0}}))]})
    };
    for file in ["visual.hwpx", "visual.hwp"] {
        for expected in [
            "visual \\\"photo\\\": an image that shares a table cell paragraph",
            "multi-column layout of $.document.sections[0]",
            "Give each image in the cell a paragraph of its own",
            "\"$.visuals[1].location.cell\"",
        ] {
            refused(&dir, &page("Mixed", true), file, expected);
        }
        compose(&dir, &page("Mixed", false), file);
        compose(&dir, &page("", true), file);
        // Every picture of one table is checked, not only the first (#1039).
        let pair = |second: &str| {
            let mut input = page("", true);
            let photos = &mut input["document"]["sections"][0]["blocks"][1];
            photos["columns"] = json!([{"width_mm":38},{"width_mm":38}]);
            photos["rows"][0]["cells"] = json!([{"blocks":[para("")]},{"blocks":[para(second)]}]);
            for (index, column) in [(0, 0), (1, 1)] {
                let visual = &mut input["visuals"][index];
                visual["width_mm"] = json!(20);
                visual["location"] = json!({"section":0,
                    "cell":{"table":"photos","row":0,"column":column,"paragraph":0}});
            }
            input
        };
        for expected in [
            "visual \\\"photo\\\": an image that shares a table cell paragraph",
            "\"$.visuals[1].location.cell\"",
        ] {
            refused(&dir, &pair("Mixed"), file, expected);
        }
        let doc = compose(&dir, &pair(""), file);
        let cells: Vec<usize> = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .filter_map(|c| match c {
                Control::Table(table) => Some(&table.cells),
                _ => None,
            })
            .flatten()
            .map(|cell| {
                cell.paragraphs[0]
                    .controls
                    .iter()
                    .filter(|c| matches!(c, Control::Picture(_)))
                    .count()
            })
            .collect();
        assert_eq!(cells, [1, 1], "{file}");
    }
}

/// #881: a refused visual is named by its index, its id and its section.
#[test]
fn a_visual_wider_than_its_column_is_named() {
    let dir = workspace("visual-name");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let visual = |id: &str, section: usize, width: u32| {
        json!({"id":id,"location":{"section":section,"paragraph":2},"alt":"Dot",
            "width_mm":width,"height_mm":20,"content":{"type":"image","path":"dot.png"}})
    };
    let mut document = spec(json!([para("Head"), para("")]));
    document["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({"blocks":[para("Head"), para("")],"columns":{"count":2,"gap_mm":8}}));
    let input = json!({"version":"2.1","document":document,
        "visuals":[visual("whole", 0, 120), visual("chart", 1, 120)]});
    for file in ["name.hwpx", "name.hwp"] {
        for expected in [
            "\"$.visuals[1]\"",
            "visual \\\"chart\\\" in $.document.sections[1]",
            "column layout",
        ] {
            refused(&dir, &input, file, expected);
        }
    }
}

/// #881: a `columns` block changes the body only. The shared block schema also admits it in cells,
/// headers and footers, where content after it must not hide it.
#[test]
fn a_columns_block_outside_the_body_is_refused() {
    let dir = workspace("columns-context");
    let blocks = json!([change(), para("After")]);
    let mut cell = table(1, 60, 10);
    cell["rows"][0]["cells"][0]["blocks"] = blocks.clone();
    let mut cases = vec![(spec(json!([cell])), "blocks[0].rows[0].cells[0].blocks[0]")];
    for (part, path) in [
        ("header", "header.default[0]"),
        ("footer", "footer.default[0]"),
    ] {
        let mut input = spec(json!([para("Body")]));
        input["sections"][0][part] = json!({"default":blocks});
        cases.push((input, path));
    }
    for file in ["context.hwpx", "context.hwp"] {
        for (input, path) in &cases {
            for expected in [
                "unsupported_context",
                "place column changes in the section body",
                path,
            ] {
                refused(&dir, input, file, expected);
            }
        }
    }
}

/// #881: the width an image can take in a cell is the one the writer saves, whatever the rounding
/// of the merged columns adds up to, wherever the span starts and whether or not the row states a
/// height.
#[test]
fn an_image_in_a_merged_cell_follows_the_saved_cell_width() {
    let dir = workspace("merged-cell");
    image::RgbImage::new(6, 1)
        .save(dir.join("band.png"))
        .unwrap();
    // The cell spans `n` columns after `before` others, and two rows when there are others.
    let page = |(before, n): (usize, usize), width: f64, units: Option<i32>, height: bool| {
        let rows = if before == 0 { 1 } else { 2 };
        let mut cell = json!({"col_span":n,"row_span":rows,"blocks":[para("Cell")]});
        if let Some(units) = units {
            let mm = f64::from(units) * 25.4 / 7200.0;
            cell["blocks"] =
                json!([{"type":"image","path":"band.png","width_mm":mm,"height_mm":10}]);
        }
        let mut cells = vec![json!({"blocks":[para("Left")]}); before];
        let mut table_rows = vec![json!({"cells":cells}); rows];
        cells.push(cell);
        table_rows[0]["cells"] = json!(cells);
        if height {
            for row in &mut table_rows {
                row["height_mm"] = json!(20);
            }
        }
        let block = json!({"type":"table","placement":"inline",
            "columns":vec![json!({"width_mm":width}); before + n],"rows":table_rows});
        spec(json!([para("Head"), change(), block]))
    };
    for file in ["merged.hwpx", "merged.hwp"] {
        for (span, width) in [
            ((0, 1), 40.0),
            ((0, 3), 13.33),
            ((0, 8), 10.0),
            ((0, 16), 5.0),
            ((0, 13), 6.13),
            ((1, 7), 10.0),
            ((2, 13), 5.0),
        ] {
            let saved = compose(&dir, &page(span, width, None, false), file);
            let usable = saved.sections[0]
                .paragraphs
                .iter()
                .flat_map(|p| &p.controls)
                .find_map(|c| match c {
                    Control::Table(table) => {
                        let cell = &table.cells[span.0];
                        assert_eq!(usize::from(cell.col_span), span.1);
                        let [left, right, ..] = table.cell_margins(cell);
                        Some(cell.width.0 - i32::from(left) - i32::from(right))
                    }
                    _ => None,
                })
                .unwrap();
            for height in [false, true] {
                // The width checks of spec 1.0 allow one HWPUNIT more.
                compose(&dir, &page(span, width, Some(usable + 1), height), file);
                let input = page(span, width, Some(usable + 2), height);
                let path = format!(".rows[0].cells[{}].blocks[0].width_mm", span.0);
                refused(&dir, &input, file, &path);
            }
        }
    }
}

/// #881: a column width far below zero is reported, and the padding taken from it does not overflow.
#[test]
fn an_out_of_range_column_width_in_a_padded_table_is_refused() {
    let dir = workspace("negative-width");
    for file in ["negative.hwpx", "negative.hwp"] {
        let mut block = table(1, 40, 10);
        block["columns"][0]["width_mm"] = json!(-1e12);
        block["rows"][0]["cells"][0]["padding_mm"] = json!(1);
        let input = spec(json!([para("Head"), change(), block]));
        refused(
            &dir,
            &input,
            file,
            "$.sections[0].blocks[2].columns[0].width_mm",
        );
    }
}

/// #881: a floating table in a cell turns the column layout off just as one in the body does.
#[test]
fn a_floating_table_is_refused_at_any_depth_of_a_multi_column_section() {
    let dir = workspace("floating-cell");
    let mut floating = table(1, 40, 10);
    floating["placement"] = json!("floating");
    let mut outer = table(1, 60, 20);
    outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), floating]);
    for file in ["float.hwpx", "float.hwp"] {
        for (block, cell) in [(&floating, ""), (&outer, ".rows[0].cells[0].blocks[1]")] {
            for (blocks, at) in [
                (json!([para("Head"), change(), block]), 2),
                (json!([block, change(), para("Left")]), 0),
            ] {
                let input = spec(blocks);
                for expected in [
                    "a floating table cannot be combined with the multi-column layout",
                    "Set placement to inline",
                    &format!("\"$.sections[0].blocks[{at}]{cell}\""),
                ] {
                    refused(&dir, &input, file, expected);
                }
            }
            compose(&dir, &spec(json!([para("Head"), block])), file);
        }
    }
}

/// #881: 52.4 mm in a 52.4 mm column differ in the last `f32` digit only.
#[test]
fn a_visual_as_wide_as_its_column_fits() {
    let dir = workspace("exact-fit");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let image = |w: f32| json!({"type":"image","path":"dot.png","width_mm":w,"height_mm":20});
    let sized = |w: f32| {
        let mut value = table(1, 40, 20);
        value["columns"][0]["width_mm"] = json!(w);
        value
    };
    let run_image = |w: f32| json!({"type":"paragraph","runs":[image(w)]});
    let page = |block: Value| {
        let columns = json!({"type":"columns","count":3,"gap_mm":6.4});
        let mut input = spec(json!([para("Head"), columns, para("Left"), block]));
        input["page"] =
            json!({"width_mm":210,"height_mm":297,"margin_left_mm":20,"margin_right_mm":20});
        input
    };
    for file in ["fit.hwpx", "fit.hwp"] {
        for block in [image(52.4), sized(52.4), run_image(52.4)] {
            compose(&dir, &page(block), file);
        }
        for block in [image(52.5), sized(52.5), run_image(52.5)] {
            refused(&dir, &page(block), file, "52.400 mm; reduce");
        }
        // A visual of a 2.x spec follows the same limit.
        for (width, fits) in [(52.4, true), (52.41, false)] {
            let input = json!({"version":"2.1","document":page(para("")),"visuals":[{
                "id":"visual","location":{"section":0,"paragraph":3},"alt":"Visual",
                "width_mm":width,"height_mm":20,
                "content":{"type":"image","path":"dot.png"}}]});
            if fits {
                compose(&dir, &input, file);
            } else {
                refused(&dir, &input, file, "column layout");
            }
        }
    }
}

/// #881: a picture, a table and a 2.x visual take the same widths, up to one HWPUNIT over the
/// column of the spec. The compiled column can be narrower, since the paper, the margins and the
/// gaps are rounded on their own.
#[test]
fn every_visual_follows_one_width_limit() {
    let dir = workspace("one-limit");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let page = |width: f64, height: f64, margin: f64, gutter: f64| json!({"width_mm":width,"height_mm":height,"margin_left_mm":margin,"margin_right_mm":margin,"gutter_mm":gutter});
    let mut wide = page(300., 200., 20., 0.);
    wide["orientation"] = json!("landscape");
    for (index, (page, count, gap, column)) in [
        (page(190., 297., 14., 10.), 2, 12., 70.),
        (page(210., 297., 20., 0.), 3, 6.2, (170. - 12.4) / 3.),
        (page(210., 297., 20., 0.), 4, 6.2, (170. - 18.6) / 4.),
        (page(200., 280., 17.3, 7.1), 2, 5.3, (158.3 - 5.3) / 2.),
        // The local conversion of the 2.x visuals gave some lengths over 119.7 mm one more.
        (wide, 2, 3.52, 128.24),
    ]
    .into_iter()
    .enumerate()
    {
        let limit = (column / 25.4 * 7200_f64).round() + 1.;
        for over in -2..=2 {
            let width = (limit + f64::from(over)) * 25.4 / 7200.;
            let content = json!({"type":"image","path":"dot.png"});
            let mut image = content.clone();
            image["width_mm"] = json!(width);
            image["height_mm"] = json!(20);
            let mut sized = table(1, 40, 20);
            sized["columns"][0]["width_mm"] = json!(width);
            for (kind, object) in [("image", image), ("table", sized), ("visual", para(""))] {
                let mut input = spec(json!([
                    para("Head"),
                    {"type":"columns","count":count,"gap_mm":gap},
                    object
                ]));
                input["page"] = page.clone();
                if kind == "visual" {
                    input = json!({"version":"2.1","document":input,"visuals":[{
                        "id":"visual","location":{"section":0,"paragraph":2},"alt":"Visual",
                        "width_mm":width,"height_mm":20,"content":content}]});
                }
                fs::write(dir.join("spec.json"), input.to_string()).unwrap();
                // Only a 2.x visual is built differently for the two formats.
                let files: &[&str] = match kind {
                    "visual" => &["one.hwpx", "one.hwp"],
                    _ => &["one.hwpx"],
                };
                for file in files {
                    let out = run(&dir, &["compose", "spec.json", "-o", file, "--dry-run"]);
                    let error = String::from_utf8_lossy(&out.stderr);
                    let case = format!("page {index} {kind} {file} {over}: {error}");
                    assert_eq!(out.status.success(), over <= 0, "{case}");
                    assert!(over <= 0 || error.contains(" mm"), "{case}");
                }
            }
        }
    }
}

/// #881: the picture of a drawing shape also covers its outline, so it can be wider than the
/// width of the shape. The column check measures the picture.
#[test]
fn a_shape_picture_wider_than_its_column_is_refused() {
    let dir = workspace("shape-picture");
    for (width, fits) in [(78, true), (81, false)] {
        let input = json!({"version":"2.1",
            "document":spec(json!([para("Head"), change(), para("")])),
            "visuals":[{"id":"visual","location":{"section":0,"paragraph":2},"alt":"Visual",
                "width_mm":width,"height_mm":20,
                "policy":{"hwp":"force_visual_fallback","hwpx":"force_visual_fallback"},
                "content":{"type":"shape","kind":"rect",
                    "border":{"style":"solid","color":"#000000","width_mm":2.0}}}]});
        for file in ["shape.hwpx", "shape.hwp"] {
            if fits {
                compose(&dir, &input, file);
            } else {
                refused(&dir, &input, file, "81.000 mm column layout");
            }
        }
    }
}

/// #1038: a bookmark draws nothing, so a section with several columns breaks its lines and places
/// its text, pictures and tables as it does without one. The marks stand at the end of a paragraph:
/// the line starts after one in the middle are #1009.
#[test]
fn bookmarks_leave_the_columns_as_they_are() {
    let dir = workspace("bookmarks");
    image::RgbImage::new(14, 1)
        .save(dir.join("band.png"))
        .unwrap();
    let long = || para(&"가".repeat(250));
    let picture = json!({"type":"image","path":"band.png","width_mm":30,"height_mm":20});
    let table = json!({"type":"table","placement":"inline","columns":[{"width_mm":40}],
        "rows":[{"height_mm":15,"cells":[{"blocks":[para("칸")]}]}]});
    let mut input = spec(json!([long(), para("끝"), picture, table, long()]));
    input["sections"][0]["columns"] = json!({"count":2,"gap_mm":8});
    compose(&dir, &input, "plain.hwpx");
    let plain = hwpx::read_document(&dir.join("plain.hwpx"))
        .unwrap()
        .document;
    let written = |name: &str, document: &Document| {
        let [hwpx, hwp] = ["hwpx", "hwp"].map(|extension| format!("{name}.{extension}"));
        hwpx::write_document(document, &dir.join(&hwpx)).unwrap();
        success(run(&dir, &["convert", &hwpx, "-o", &hwp]));
        let saved = hwp5::read_document(&dir.join(&hwp)).unwrap().document;
        let lines: Vec<Vec<_>> = (saved.sections[0].paragraphs.iter())
            .map(|paragraph| {
                (paragraph.line_segs.iter())
                    .map(|line| {
                        (
                            line.text_start,
                            line.v_pos,
                            line.line_height,
                            line.seg_width,
                        )
                    })
                    .collect()
            })
            .collect();
        // A box is empty where the host has no font for the text.
        let boxes = [&hwpx, &hwp].map(|file| {
            let layout = layout_rows(&dir, file);
            let pages = layout["pages"].as_array().unwrap().iter();
            let rows = pages.flat_map(|page| page["rows"].as_array().unwrap());
            let rows = rows.filter(|row| row["kind"] == "para");
            // The id starts with a hash of the content, which holds the bookmark.
            let place = |row: &Value| {
                row["id"]
                    .as_str()
                    .unwrap()
                    .split_once('.')
                    .unwrap()
                    .1
                    .to_string()
            };
            rows.map(|row| (place(row), row["box"].clone()))
                .collect::<Vec<_>>()
        });
        (lines, boxes)
    };
    let expected = written("plain", &plain);
    let page = plain.sections[0].section_def().unwrap().page.as_ref();
    let column = page.unwrap().body_width() / 2;
    for line in expected.0.iter().flatten() {
        assert!(line.3 < column, "setup: {line:?}");
    }

    // One bookmark as the command makes it, put at the end of the other paragraphs too.
    success(run(
        &dir,
        &[
            "edit",
            "plain.hwpx",
            "-o",
            "edited.hwpx",
            "--create-bookmark",
            "끝=>mark",
        ],
    ));
    let edited = hwpx::read_document(&dir.join("edited.hwpx"))
        .unwrap()
        .document;
    let source = (edited.sections[0].paragraphs.iter())
        .find(|paragraph| paragraph.controls.iter().any(is_bookmark))
        .unwrap();
    let at = source.controls.iter().position(is_bookmark).unwrap();
    let mark = source.controls[at].clone();
    let character = (source.chars.iter())
        .find(|c| matches!(c, HwpChar::ExtCtrl { ctrl_index: Some(i), .. } if *i == at as u32))
        .unwrap();
    let paragraphs = plain.sections[0].paragraphs.len();
    let marked = |chosen: &[usize]| {
        let mut document = plain.clone();
        for &index in chosen {
            let paragraph = &mut document.sections[0].paragraphs[index];
            let mut character = character.clone();
            if let HwpChar::ExtCtrl { ctrl_index, .. } = &mut character {
                *ctrl_index = Some(paragraph.controls.len() as u32);
            }
            let end = (paragraph.chars.iter())
                .rposition(|c| !matches!(c, HwpChar::CharCtrl(_)))
                .map_or(0, |last| last + 1);
            paragraph.chars.insert(end, character);
            paragraph.controls.push(mark.clone());
        }
        document
    };
    for index in 1..paragraphs {
        assert_eq!(written("one", &marked(&[index])), expected, "{index}");
    }
    let all: Vec<_> = (1..paragraphs).collect();
    assert_eq!(written("all", &marked(&all)), expected, "all");
}

fn is_bookmark(control: &Control) -> bool {
    control.ctrl_id() == *b"bokm"
}

/// Converting `.hwpx` to `.hwp` marks the paragraphs that define columns as Hangul and compose do:
/// both bits on the first paragraph of the section, `0x02` on the later ones (#1007).
#[test]
fn a_converted_column_definition_carries_the_column_bit() {
    let dir = workspace("column-bit");
    let spec = spec(json!([
        para("above"), change(), para("left"), para("more"),
        {"type":"columns","count":1,"gap_mm":0}, para("below")
    ]));
    compose(&dir, &spec, "source.hwpx");
    success(run(
        &dir,
        &["convert", "source.hwpx", "-o", "converted.hwp"],
    ));
    let marked = |doc: &Document| -> Vec<(bool, u8)> {
        doc.sections[0]
            .paragraphs
            .iter()
            .map(|p| (p.defines_columns(), p.header.break_type))
            .collect()
    };
    let converted = marked(
        &hwp5::read_document(&dir.join("converted.hwp"))
            .unwrap()
            .document,
    );
    let composed = marked(&compose(&dir, &spec, "composed.hwp"));
    assert_eq!(converted, composed, "converted against composed");
    assert_eq!(converted[0], (true, 0x03));
    assert_eq!(
        converted[1..]
            .iter()
            .filter(|p| **p == (true, 0x02))
            .count(),
        2,
        "{converted:?}"
    );
    assert!(
        converted[1..]
            .iter()
            .all(|(defines, bits)| *defines || *bits == 0)
    );
    // The check of an edit expects the bit the writer adds.
    let edit = ["--replace", "below=>under", "--verify"];
    let edit = [&["edit", "source.hwpx", "-o", "edited.hwp"], &edit[..]].concat();
    success(run(&dir, &edit));
    let edited = hwp5::read_document(&dir.join("edited.hwp")).unwrap();
    assert_eq!(marked(&edited.document), converted, "edited");
}

/// #881: the header list of a `.hwp` states the width of the body on the drawn page, without the
/// gutter. Hangul keeps the exact difference there, not the rounded line width.
#[test]
fn a_hwp_header_list_states_the_width_of_the_body() {
    let dir = workspace("header-width");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    for (orientation, width) in [("portrait", 42521), ("landscape", 67182)] {
        // The writer states the width only for a document with a picture.
        let image = json!({"type":"image","path":"dot.png","width_mm":10,"height_mm":10});
        let mut input = spec(json!([para("Body"), image]));
        input["page"] = json!({"width_mm":210,"height_mm":297,"orientation":orientation,
            "margin_left_mm":20,"margin_right_mm":20,"gutter_mm":20});
        input["sections"][0]["header"] = json!({"default":[para("Header")]});
        let doc = compose(&dir, &input, "header.hwpx");
        let path = dir.join("header.hwp");
        hwp5::write_document(&doc, &path, &hwp5::WriteOptions::default()).unwrap();
        let doc = hwp5::read_document(&path).unwrap().document;
        let stated: Vec<_> = doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .filter_map(|c| match c {
                Control::Generic(g) if g.ctrl_id == *b"head" => {
                    Some(&g.paragraph_lists[0].header_data)
                }
                _ => None,
            })
            .map(|data| i32::from_le_bytes(data[8..12].try_into().unwrap()))
            .collect();
        assert_eq!(stated, [width], "{orientation}");
    }
}

/// #881: a tall picture without a keep rule moves to the next column. A keep rule in another
/// section must not turn that into a kept group that is too tall.
#[test]
fn a_keep_rule_elsewhere_does_not_reject_a_tall_column_picture() {
    let dir = workspace("unrelated-keep");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let image = json!({"type":"image","path":"dot.png","width_mm":60,"height_mm":160});
    let mut input = spec(json!([
        para("Head"),
        change(),
        para("Left"),
        image,
        para("End")
    ]));
    input["page"] = json!({"width_mm":210,"height_mm":210});
    let mut kept = para("Kept");
    kept["keep_lines"] = json!(true);
    input["sections"]
        .as_array_mut()
        .unwrap()
        .push(json!({"blocks":[kept]}));
    for file in ["tall.hwpx", "tall.hwp"] {
        compose(&dir, &input, file);
    }
}

/// #1002: the paper, the margins and each gap are rounded on their own when they are stored, so a
/// gap that leaves a sliver in millimetres can leave no width in the file.
#[test]
fn a_gap_that_leaves_no_stored_column_width_is_refused() {
    let dir = workspace("gap-width");
    // 153 mm less two 10 mm margins is stored as 37700, and each 66.497 mm gap as 18850.
    let page = |landscape: bool| {
        if landscape {
            json!({"width_mm":100,"height_mm":153,"orientation":"landscape",
                "margin_left_mm":10,"margin_right_mm":10,"margin_top_mm":10,"margin_bottom_mm":10})
        } else {
            json!({"width_mm":153,"height_mm":210,"margin_left_mm":10,"margin_right_mm":10})
        }
    };
    for file in ["gap.hwpx", "gap.hwp"] {
        for landscape in [false, true] {
            for leading in [true, false] {
                let input = |gap: f64| {
                    let columns = json!({"count":3,"gap_mm":gap});
                    let mut input = if leading {
                        let mut input = spec(json!([para("A")]));
                        input["sections"][0]["columns"] = columns;
                        input
                    } else {
                        let mut block = columns;
                        block["type"] = json!("columns");
                        spec(json!([para("Head"), block, para("A")]))
                    };
                    input["page"] = page(landscape);
                    input
                };
                let path = if leading {
                    "$.sections[0].columns.gap_mm"
                } else {
                    "$.sections[0].blocks[1].gap_mm"
                };
                // The message names the largest gap that fits, and that gap composes.
                for expected in [path, "of the 132.997 mm body", "at most 66.479 mm"] {
                    refused(&dir, &input(66.497), file, expected);
                }
                refused(&dir, &input(66.482), file, path);
                let doc = compose(&dir, &input(66.479), file);
                assert_eq!(
                    definitions(&doc).last().unwrap().count,
                    3,
                    "{file} landscape={landscape} leading={leading}"
                );
            }
        }
        // 100 mm less two 49.99 mm margins is stored as 6, too little for two columns at any gap.
        let mut input = spec(json!([para("A")]));
        input["sections"][0]["columns"] = json!({"count":2,"gap_mm":0});
        input["page"] =
            json!({"width_mm":100,"height_mm":210,"margin_left_mm":49.99,"margin_right_mm":49.99});
        refused(
            &dir,
            &input,
            file,
            "even without a gap; reduce the page margins",
        );
    }
}

/// #1002: a line takes the width of the stored column rounded down to 4 HWPUNIT, which can be a few
/// units more or less than the column in millimetres.
#[test]
fn paragraph_margins_are_checked_against_the_stored_line_width() {
    let dir = workspace("stored-line");
    let input = |side: f64, columns: Value, left: f64, opening: bool| {
        let mut block = para("Text");
        block["style"] = json!("Deep");
        let mut input = if opening {
            // The column setting of the entry holds again after the section break.
            let one = json!({"type":"columns","count":1});
            let section = json!({"type":"break","kind":"section"});
            let mut input = spec(json!([para("Head"), one, para("Wide"), section, block]));
            input["sections"][0]["columns"] = columns;
            input
        } else {
            let mut change = columns;
            change["type"] = json!("columns");
            spec(json!([
                para("Head"),
                change,
                para("Left"),
                para("More"),
                block
            ]))
        };
        input["page"] =
            json!({"width_mm":210,"height_mm":210,"margin_left_mm":side,"margin_right_mm":side});
        input["styles"] = json!({"Deep":{"margin_left_mm":left}});
        input
    };
    for file in ["line.hwpx", "line.hwp"] {
        for opening in [false, true] {
            // Three columns of 50.33 mm hold lines of 14264, all of it taken by the margin.
            let full = input(25.0, json!({"count":3,"gap_mm":4.5}), 50.32, opening);
            refused(&dir, &full, file, "has no room for text in the");
            refused(&dir, &full, file, "$.sections[0].blocks[4]");
            // Two columns of 76 mm hold lines of 21544, 4 more than the margin.
            let fits = input(29.0, json!({"count":2,"gap_mm":0}), 75.99, opening);
            compose(&dir, &fits, file);
        }
    }
}

/// #1002: margins and an indent as wide as the column leave the line no width, and its text is
/// painted in the next column.
#[test]
fn margins_that_take_the_whole_column_are_refused() {
    let dir = workspace("margin-width");
    let with = |style: &str| {
        let mut block = para("Text");
        block["style"] = json!(style);
        block
    };
    let page = |block: &Value, columned: bool| {
        let mut input = if columned {
            spec(
                json!([para("Head"), {"type":"columns","count":4,"gap_mm":6}, para("Left"), block]),
            )
        } else {
            spec(json!([para("Head"), para("Left"), block]))
        };
        input["styles"] = json!({
            "Parent":{"margin_left_mm":45},"Deep":{"based_on":"Parent"},
            "Right":{"margin_right_mm":38},"Both":{"margin_left_mm":20,"margin_right_mm":20},
            "Indent":{"margin_left_mm":20,"indent_first_line_mm":18},
            "Hanging":{"margin_left_mm":20,"indent_first_line_mm":-18},
            "Cell":{"margin_left_mm":29},
            "Left37":{"margin_left_mm":37},"Left20":{"margin_left_mm":20},
            "Indent17":{"margin_left_mm":20,"indent_first_line_mm":17}
        });
        input
    };
    let in_cell = |block: Value| {
        let mut outer = table(1, 30, 20);
        outer["rows"][0]["cells"][0]["blocks"] = json!([para("Cell"), block]);
        outer
    };
    for file in ["margin.hwpx", "margin.hwp"] {
        for (block, setting, width) in [
            (
                with("Parent"),
                "margin_left_mm 45.000, 12756 HWPUNIT",
                "37.987 mm",
            ),
            (
                with("Deep"),
                "margin_left_mm 45.000, 12756 HWPUNIT",
                "37.987 mm",
            ),
            (
                with("Right"),
                "margin_right_mm 38.001, 10772 HWPUNIT",
                "37.987 mm",
            ),
            (
                with("Both"),
                "margin_right_mm 19.999, 5669 HWPUNIT",
                "37.987 mm",
            ),
            (
                with("Indent"),
                "indent_first_line_mm 17.999, 5102 HWPUNIT",
                "37.987 mm",
            ),
            (
                with("Hanging"),
                "indent_first_line_mm -17.999, -5102 HWPUNIT",
                "37.987 mm",
            ),
            (
                in_cell(with("Cell")),
                "margin_left_mm 28.998, 8220 HWPUNIT",
                "table cell",
            ),
            (
                in_cell(with("Deep")),
                "margin_left_mm 45.000, 12756 HWPUNIT",
                "table cell",
            ),
        ] {
            let input = page(&block, true);
            for expected in [
                "has no room for text",
                setting,
                width,
                "$.sections[0].blocks[3]",
            ] {
                refused(&dir, &input, file, expected);
            }
            // Without a second column the text stays on the page, as before.
            compose(&dir, &page(&block, false), file);
        }
        for block in [with("Left37"), with("Indent17"), in_cell(with("Left20"))] {
            compose(&dir, &page(&block, true), file);
        }
        // A 10 mm cell is 1815 inside its default padding, and a line there starts from 1812. An
        // indent of 6.39 mm (1811) leaves 1 of it, and one of 6.378 mm (1808) leaves the 4 it needs.
        let narrow = |indent: f64| {
            let mut outer = table(1, 10, 20);
            outer["rows"][0]["cells"][0]["blocks"] = json!([with("Fine")]);
            let mut input = page(&outer, true);
            input["styles"]["Fine"] = json!({"indent_first_line_mm":indent});
            input
        };
        refused(
            &dir,
            &narrow(6.39),
            file,
            "indent_first_line_mm 6.389, 1811 HWPUNIT",
        );
        compose(&dir, &narrow(6.378), file);
        // A table has many first paragraphs, so the message names the cell, at every level.
        let mut outer = table(2, 15, 20);
        outer["rows"] = json!([outer["rows"][0], outer["rows"][0]]);
        outer["rows"][1]["cells"][0]["blocks"] = json!([with("Deep")]);
        refused(
            &dir,
            &page(&outer, true),
            file,
            "paragraph 0 of the table cell at row 1, column 0 (counted from 0) in paragraph 3",
        );
        // A cell can be too narrow for text without any margin: 3.61 mm is stored as 1023, and the
        // default padding leaves 3 of it, which is rounded down to a line of 0. 3.611 mm leaves 4.
        // A cell without text needs no line width.
        let spacer = |width: f64, text: &str| {
            let mut outer = table(1, 10, 20);
            outer["columns"][0]["width_mm"] = json!(width);
            outer["rows"][0]["cells"][0]["blocks"] = json!([para(text)]);
            outer
        };
        for expected in [
            "has no room for text in the 0.000 mm width of its table cell",
            "use a wider table cell",
            "$.sections[0].blocks[3]",
        ] {
            refused(&dir, &page(&spacer(3.61, "1"), true), file, expected);
        }
        // Padding wider than the cell leaves no width, not a negative one. A table with a row height
        // or a format is refused for its padding before this check.
        let mut plain = spacer(3.0, "1");
        plain["rows"][0]
            .as_object_mut()
            .unwrap()
            .remove("height_mm");
        refused(
            &dir,
            &page(&plain, true),
            file,
            "in the 0.000 mm width of its table cell, 2.999 mm (850 HWPUNIT) wide with padding of 1.799 mm (510 HWPUNIT) left and 1.799 mm (510 HWPUNIT) right;",
        );
        // A margin of 0.004 mm takes 1 of the 4 units that the 3.611 mm cell leaves for a line.
        let mut margined = spacer(3.611, "1");
        margined["rows"][0]["cells"][0]["blocks"] = json!([with("Hair")]);
        let mut input = page(&margined, true);
        input["styles"]["Hair"] = json!({"margin_left_mm":0.004});
        refused(
            &dir,
            &input,
            file,
            "right (margin_left_mm 0.004, 1 HWPUNIT); reduce the margins",
        );
        for (block, columned) in [
            (spacer(3.611, "1"), true),
            (spacer(3.61, ""), true),
            (spacer(3.61, "1"), false),
        ] {
            compose(&dir, &page(&block, columned), file);
        }
    }
}

/// #1003: every column of a table is rounded on its own when it is stored, so many narrow columns
/// can reach into the next text column although their lengths add up to the width of this one.
#[test]
fn a_table_is_checked_with_the_width_the_file_stores() {
    let dir = workspace("stored-width");
    let sized = |n: usize, w: f64| {
        let mut value = table(n, 1, 10);
        for column in value["columns"].as_array_mut().unwrap() {
            column["width_mm"] = json!(w);
        }
        value
    };
    let page = |blocks: Value| {
        let mut input = spec(blocks);
        input["page"] =
            json!({"width_mm":210,"height_mm":210,"margin_left_mm":24,"margin_right_mm":24});
        input
    };
    let two = || json!({"type":"columns","count":2,"gap_mm":0});
    let one = || json!({"type":"columns","count":1});
    for file in ["stored.hwpx", "stored.hwp"] {
        // 18 x 1276 = 22968 HWPUNIT in a column of 22961.
        let input = page(json!([para("Head"), two(), para("Left"), sized(18, 4.5)]));
        for expected in [
            "layout_overflow",
            "column widths total 81 mm; available column width is 81.000 mm",
            "stores the total as 22968 HWPUNIT, and at most 22962 HWPUNIT fits",
        ] {
            refused(&dir, &input, file, expected);
        }
        // 4.498 mm is stored as 1275, and 18 x 1275 = 22950.
        compose(
            &dir,
            &page(json!([para("Head"), two(), para("Left"), sized(18, 4.498)])),
            file,
        );
        // The margins outside the table are stored on their own too: 15 x 1531 + 283 = 23248 in a
        // column of 23244.
        let margined = |left: f64| {
            let mut wide = sized(15, 5.4);
            wide["outer_margin_mm"] = json!([left, 0, 0, 0]);
            let mut input = page(json!([para("Head"), two(), para("Left"), wide]));
            input["page"]["margin_left_mm"] = json!(23);
            input["page"]["margin_right_mm"] = json!(23);
            input
        };
        for expected in [
            "$.sections[0].blocks[3].outer_margin_mm",
            "stores the total as 23248 HWPUNIT, and at most 23245 HWPUNIT fits",
        ] {
            refused(&dir, &margined(1.0), file, expected);
        }
        // Just below 1 mm the lengths stay under the column width, and only the stored sum does not.
        for expected in [
            "table and outer margins total 81.998 mm; available column width is 82.000 mm",
            "stores the total as 23248 HWPUNIT, and at most 23245 HWPUNIT fits",
        ] {
            refused(&dir, &margined(0.998), file, expected);
        }
        compose(&dir, &margined(0.98), file);
        // The totals are named too when the lengths alone are too wide: 1.01 mm is stored as 286.
        for expected in [
            "table and outer margins total 82.010 mm; available column width is 82.000 mm",
            "the total is 23247 HWPUNIT, the file stores the total as 23251 HWPUNIT, and at most 23245 HWPUNIT fits",
        ] {
            refused(&dir, &margined(1.01), file, expected);
        }
        let long = page(json!([para("Head"), two(), para("Left"), sized(2, 40.52)]));
        for expected in [
            "column widths total 81.04 mm; available column width is 81.000 mm",
            "stores the total as 22972 HWPUNIT, and at most 22962 HWPUNIT fits",
        ] {
            refused(&dir, &long, file, expected);
        }
        // Here the converted total is the one over the limit: 92.504 mm is 26222, and the four columns
        // are stored as 26220. The outer margins can do the same.
        let converted = |block: Value| {
            let mut input = page(json!([para("Head"), two(), para("Left"), block]));
            input["page"]["margin_left_mm"] = json!(12.5);
            input["page"]["margin_right_mm"] = json!(12.5);
            input
        };
        let mut margined = sized(3, 23.126);
        margined["outer_margin_mm"] = json!([23.126, 0, 0, 0]);
        for (block, path) in [
            (sized(4, 23.126), "$.sections[0].blocks[3].columns"),
            (margined, "$.sections[0].blocks[3].outer_margin_mm"),
        ] {
            for expected in [
                path,
                "the total is 26222 HWPUNIT, and at most 26221 HWPUNIT fits",
            ] {
                refused(&dir, &converted(block.clone()), file, expected);
            }
        }
        // A declared width that is too wide is named beside the available one.
        let mut declared = sized(1, 81.0);
        declared["width_mm"] = json!(81.008);
        let declared = page(json!([para("Head"), two(), para("Left"), declared]));
        for expected in [
            "$.sections[0].blocks[3].width_mm",
            "table width 81.008 mm (22963 HWPUNIT) exceeds available column width 81.000 mm (at most 22962 HWPUNIT)",
        ] {
            refused(&dir, &declared, file, expected);
        }
        // Both have three decimals: with two, this available width would look like the larger one.
        let mut declared = sized(1, 80.925);
        declared["width_mm"] = json!(80.929);
        let gap = json!({"type":"columns","count":2,"gap_mm":8.15});
        let mut declared = page(json!([para("Head"), gap, para("Left"), declared]));
        declared["page"]["margin_left_mm"] = json!(20);
        declared["page"]["margin_right_mm"] = json!(20);
        let too_wide = "table width 80.929 mm (22941 HWPUNIT) exceeds available column width 80.925 mm (at most 22940 HWPUNIT)";
        refused(&dir, &declared, file, too_wide);
        // A declared width that is not the sum of the columns is refused with that sum.
        let mut unequal = sized(1, 40.0);
        unequal["width_mm"] = json!(40.012);
        refused(
            &dir,
            &page(json!([para("Head"), unequal])),
            file,
            "table width 40.012 mm must equal column sum 40 mm",
        );
        // The column here is 23091 HWPUNIT and printed as 81.462 mm, which would be 23092. So the
        // message gives the limit, not that number as the value of the printed width.
        let mut rounded = page(json!([
            para("Head"),
            {"type":"columns","count":2,"gap_mm":7.077},
            para("Left"),
            sized(1, 81.47),
        ]));
        rounded["page"]["margin_left_mm"] = json!(20);
        rounded["page"]["margin_right_mm"] = json!(20);
        refused(
            &dir,
            &rounded,
            file,
            "stores the total as 23094 HWPUNIT, and at most 23092 HWPUNIT fits",
        );
        // A declared width of 81.4653 mm is 23093 HWPUNIT, and 81.465 mm would be 23092 and fit.
        let mut exact = rounded.clone();
        exact["sections"][0]["blocks"][3] = sized(1, 81.4653);
        exact["sections"][0]["blocks"][3]["width_mm"] = json!(81.4653);
        refused(
            &dir,
            &exact,
            file,
            "table width 81.4653 mm (23093 HWPUNIT) exceeds available column width 81.462 mm (at most 23092 HWPUNIT)",
        );
        // Refused for its column as well, both messages give the same declared width.
        exact["sections"][0]["blocks"][3]["columns"][0]["width_mm"] = json!(81.455);
        for expected in [
            "table width 81.4653 mm (23093 HWPUNIT) exceeds",
            "table width 81.4653 mm must equal column sum 81.455 mm",
        ] {
            refused(&dir, &exact, file, expected);
        }
        exact["sections"][0]["blocks"][3] = sized(1, 81.465);
        exact["sections"][0]["blocks"][3]["width_mm"] = json!(81.465);
        compose(&dir, &exact, file);
        // The column sum is given unrounded: 82.0049 mm is 23245 HWPUNIT and fits, and 82.005 mm
        // would be 23246 and be refused. The width composes as the message shows it.
        let gap = json!({"type":"columns","count":2,"gap_mm":6});
        let mut shown = page(json!([para("Head"), gap, para("Left"), sized(1, 82.0049)]));
        shown["page"]["margin_left_mm"] = json!(20);
        shown["page"]["margin_right_mm"] = json!(20);
        for (width, expected) in [
            (81.9, "table width 81.9 mm must equal column sum 82.0049 mm"),
            (82.005, "table width 82.005 mm (23246 HWPUNIT) exceeds"),
        ] {
            shown["sections"][0]["blocks"][3]["width_mm"] = json!(width);
            refused(&dir, &shown, file, expected);
        }
        shown["sections"][0]["blocks"][3]["width_mm"] = json!(82.0049);
        compose(&dir, &shown, file);
        // Four columns of 2000 mm in all add up to 2000.0001 mm, more than a dimension may be.
        let mut widest = page(json!([para("Head"), sized(4, 500.0)]));
        for (key, value) in [
            ("width_mm", 2000),
            ("height_mm", 2000),
            ("margin_left_mm", 0),
            ("margin_right_mm", 0),
        ] {
            widest["page"][key] = json!(value);
        }
        let table = &mut widest["sections"][0]["blocks"][1];
        for (column, width) in [511.2, 511.2, 511.2, 466.4].iter().enumerate() {
            table["columns"][column]["width_mm"] = json!(width);
        }
        table["width_mm"] = json!(1999);
        let expected = "table width 1999 mm must equal column sum 2000.0001 mm (less than 0.01 mm apart); a width may be at most 2000 mm";
        refused(&dir, &widest, file, expected);
        widest["sections"][0]["blocks"][1]["width_mm"] = json!(2000);
        compose(&dir, &widest, file);
        // 1000 + 1000.006 mm is too wide for the page as well: both messages give the same sum.
        let mut near = page(json!([para("Head"), sized(2, 1000.0)]));
        near["page"] = widest["page"].clone();
        let table = &mut near["sections"][0]["blocks"][1];
        table["width_mm"] = json!(1999);
        for (column, sum) in [(1000.006, "2000.006"), (1000.0084, "2000.0084")] {
            near["sections"][0]["blocks"][1]["columns"][1]["width_mm"] = json!(column);
            for expected in [
                format!("column widths total {sum} mm; available column width is 2000.000 mm"),
                format!(
                    "must equal column sum {sum} mm (less than 0.01 mm apart); a width may be at most 2000 mm"
                ),
            ] {
                refused(&dir, &near, file, &expected);
            }
        }
        // 1000 + 1000.01 mm is too far from 2000 mm, so no width matches and the message says so.
        let mut over = page(json!([para("Head"), sized(2, 1000.0)]));
        over["page"] = widest["page"].clone();
        let table = &mut over["sections"][0]["blocks"][1];
        table["columns"][1]["width_mm"] = json!(1000.01);
        table["width_mm"] = json!(2000);
        let expected = "table width 2000 mm must equal column sum 2000.01 mm, which is more than a width may be (2000 mm); reduce the column widths";
        refused(&dir, &over, file, expected);
        // Without width_mm the columns do not fit either, so the message does not offer that.
        let out = run(&dir, &["compose", "spec.json", "-o", file, "--dry-run"]);
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && error.contains(expected), "{error}");
        assert!(!error.contains("omit width_mm"), "{error}");
        // Columns that are too wide in both totals are refused with both: 15 x 5.47 mm is 23258
        // converted and 15 x 1551 = 23265 stored, in a column of 23244.
        let mut both = page(json!([para("Head"), two(), para("Left"), sized(15, 5.47)]));
        both["page"]["margin_left_mm"] = json!(23);
        both["page"]["margin_right_mm"] = json!(23);
        refused(
            &dir,
            &both,
            file,
            "the total is 23258 HWPUNIT, the file stores the total as 23265 HWPUNIT, and at most 23245 HWPUNIT fits",
        );
        // The gap leaves no column at all: three gaps of 60 mm in a body of 170 mm. The table in it is
        // measured against no width, not against a negative one.
        let mut none = page(json!([
            para("Head"),
            {"type":"columns","count":4,"gap_mm":60},
            para("Left"),
            sized(1, 30.0),
        ]));
        none["sections"][0]["blocks"][3]["width_mm"] = json!(30);
        none["page"]["margin_left_mm"] = json!(20);
        none["page"]["margin_right_mm"] = json!(20);
        for expected in [
            "leaves no room for 4 columns",
            "column widths total 30 mm; available column width is 0.000 mm",
            "the file stores the total as 8504 HWPUNIT, and at most 1 HWPUNIT fits",
            "table width 30 mm (8504 HWPUNIT) exceeds available column width 0.000 mm (at most 1 HWPUNIT)",
        ] {
            refused(&dir, &none, file, expected);
        }
        // With the column too wide as well, both refusals give the same available width.
        declared["sections"][0]["blocks"][3]["columns"][0]["width_mm"] = json!(80.929);
        for expected in [
            too_wide,
            "column widths total 80.929 mm; available column width is 80.925 mm",
            "stores the total as 22941 HWPUNIT, and at most 22940 HWPUNIT fits",
        ] {
            refused(&dir, &declared, file, expected);
        }
        // Across the full body only the converted total is held to the limit, so the message names
        // that one also where the file stores more than the limit.
        let full = |block: Value| page(json!([para("Head"), two(), para("Left"), one(), block]));
        let mut margined = sized(1, 162.0);
        margined["outer_margin_mm"] = json!([1.01, 0, 0, 0]);
        for (block, expected) in [
            (sized(36, 4.51), "the total is 46023 HWPUNIT"),
            (margined, "the total is 46208 HWPUNIT"),
        ] {
            let expected = format!("{expected}, and at most 45922 HWPUNIT fits");
            refused(&dir, &full(block), file, &expected);
        }
        // The page stores each of these two columns as 24095. The message names the nominal width,
        // which is the one the table is held to.
        let mut nominal = page(json!([para("Head"), two(), para("Left"), sized(4, 21.25)]));
        nominal["page"]["margin_left_mm"] = json!(20);
        nominal["page"]["margin_right_mm"] = json!(20);
        refused(
            &dir,
            &nominal,
            file,
            "stores the total as 24096 HWPUNIT, and at most 24095 HWPUNIT fits",
        );
        // The page stores a body of 10 HWPUNIT here, and half of it is rounded up to 6. The table
        // is beside another text column all the same.
        // Two columns of 0.013 mm are stored as 4 each, and two of 0.012 mm as 3 each.
        let narrow = |width: f64| {
            let mut block = sized(2, width);
            block["cell_defaults"] = json!({"padding_mm":[0,0,0,0]});
            for cell in block["rows"][0]["cells"].as_array_mut().unwrap() {
                cell["blocks"] = json!([para("")]);
            }
            let mut input = page(json!([para("Head"), two(), para("Left"), block]));
            input["page"] = json!({"width_mm":100,"height_mm":210,
                "margin_left_mm":49.98,"margin_right_mm":49.98});
            input
        };
        refused(
            &dir,
            &narrow(0.013),
            file,
            "stores the total as 8 HWPUNIT, and at most 7 HWPUNIT fits",
        );
        compose(&dir, &narrow(0.012), file);
        // Across the full body no text column is beside the table: 24 x 1913 = 45912 in 45921, and
        // 36 x 1276 = 45936, 15 more than the body.
        for blocks in [
            json!([para("Head"), sized(36, 4.5)]),
            json!([para("Head"), two(), para("Left"), one(), sized(36, 4.5)]),
        ] {
            compose(&dir, &page(blocks), file);
        }
    }
}

/// #1003: the rules for several columns cover a whole `sections[]` entry, on both sides of a
/// section break inside it.
#[test]
fn a_section_break_does_not_end_the_multi_column_rules() {
    let dir = workspace("entry-boundary");
    image::RgbImage::new(4, 4)
        .save(dir.join("dot.png"))
        .unwrap();
    let with = |mut block: Value, key: &str, value: Value| {
        block[key] = value;
        block
    };
    let section = || json!({"type":"break","kind":"section"});
    let table = || table(1, 40, 10);
    let wrapped = "가나다라 ".repeat(60);
    let equation = json!({"type":"equation","script":"a over b"});
    let styled = |style: &str| with(para("Styled"), "style", json!(style));
    let mut cases = vec![
        (with(table(), "caption", json!({"text":wrapped})), "caption"),
        (
            with(
                table(),
                "caption",
                json!({"text":"표","caption_en":"Table"}),
            ),
            "caption",
        ),
        (
            with(table(), "caption", json!({"text":"표\n둘"})),
            "caption",
        ),
        (
            with(table(), "keep_with_next", json!(true)),
            "keep_with_next",
        ),
        (
            with(para("Kept"), "keep_with_next", json!(true)),
            "keep_with_next",
        ),
        (with(para("Kept"), "keep_lines", json!(true)), "keep_lines"),
        (styled("Tight"), "line_height_percent"),
        (
            with(table(), "placement", json!("floating")),
            "floating table",
        ),
        (para("A\tB"), "tab"),
        (styled("Deep"), "has no room for text"),
        (equation, "column layout"),
    ];
    let image = json!({"type":"image","path":"dot.png","width_mm":10,"height_mm":10});
    cases.push((with(image, "placement", json!("floating")), "column layout"));
    for file in ["entry.hwpx", "entry.hwp"] {
        for (block, expected) in &cases {
            for (blocks, at) in [
                (
                    json!([
                        para("Head"),
                        block,
                        change(),
                        para("A"),
                        section(),
                        para("End")
                    ]),
                    1,
                ),
                (
                    json!([
                        para("Head"),
                        change(),
                        para("A"),
                        section(),
                        para("One"),
                        block
                    ]),
                    5,
                ),
                (
                    json!([para("Head"), block, section(), change(), para("A")]),
                    1,
                ),
            ] {
                let mut input = spec(blocks);
                input["styles"] =
                    json!({"Tight":{"line_height_percent":90},"Deep":{"margin_left_mm":180}});
                refused(&dir, &input, file, expected);
                refused(&dir, &input, file, &format!("$.sections[0].blocks[{at}]"));
            }
        }
        // A floating visual of the 2.1 format is refused on the single-column side too. After a column
        // break the message does not send the author to a paragraph before it, which would not help.
        let column_break = || json!({"type":"break","kind":"column"});
        let single = "cannot stand in a section with several columns";
        for (blocks, at, expected) in [
            (
                json!([para("Head"), para(""), section(), change(), para("A")]),
                [0, 2],
                "column layout",
            ),
            (
                json!([
                    para("Head"),
                    change(),
                    para("A"),
                    section(),
                    para("One"),
                    para("")
                ]),
                [1, 2],
                "column layout",
            ),
            (
                json!([
                    para("Head"),
                    column_break(),
                    para(""),
                    section(),
                    change(),
                    para("A")
                ]),
                [0, 2],
                single,
            ),
            (
                json!([
                    para("Head"),
                    change(),
                    para("A"),
                    section(),
                    para("One"),
                    column_break(),
                    para("")
                ]),
                [1, 2],
                single,
            ),
        ] {
            let input = json!({"version":"2.1","document":spec(blocks),
                "visuals":[{"id":"visual","location":{"section":at[0],"paragraph":at[1]},
                    "alt":"Visual","width_mm":20,"height_mm":20,
                    "placement":{"mode":"floating","anchor":"paragraph","wrap":"top_and_bottom",
                        "horizontal":{"offset_mm":0},"vertical":{"offset_mm":0}},
                    "content":{"type":"image","path":"dot.png"}}]});
            refused(&dir, &input, file, expected);
        }
        // Another paragraph of the entry cannot hold a visual placed from the paper, so the message
        // for a paragraph with a table names a separate entry. A one-column entry has the choice.
        let on_paper = |blocks: Value, at: [usize; 2]| {
            json!({"version":"2.1","document":spec(blocks),
                "visuals":[{"id":"visual","location":{"section":at[0],"paragraph":at[1]},
                    "alt":"Visual","width_mm":20,"height_mm":20,
                    "placement":{"mode":"floating","anchor":"paper","wrap":"behind_text",
                        "horizontal":{"offset_mm":0},"vertical":{"offset_mm":0}},
                    "content":{"type":"image","path":"dot.png"}}]})
        };
        let shared = on_paper(
            json!([
                para("Head"),
                change(),
                para("A"),
                section(),
                para("One"),
                table()
            ]),
            [1, 2],
        );
        for expected in [
            "a paper or page anchor needs a paragraph without a table",
            "move the visual to a separate sections[] entry with one column",
            "$.visuals[0].placement.anchor",
        ] {
            refused(&dir, &shared, file, expected);
        }
        refused(
            &dir,
            &on_paper(json!([para("Head"), table()]), [0, 2]),
            file,
            "Name another paragraph for one of them",
        );
        // An inline picture beside text is refused on both sides of the break, and passes in an entry
        // of its own.
        let beside_text = || {
            json!({"type":"paragraph","runs":[
                {"type":"text","text":"Beside "},
                {"type":"image","path":"dot.png","width_mm":10,"height_mm":10}]})
        };
        for (blocks, at) in [
            (
                json!([para("Head"), beside_text(), section(), change(), para("A")]),
                1,
            ),
            (
                json!([
                    para("Head"),
                    change(),
                    para("A"),
                    section(),
                    para("One"),
                    beside_text()
                ]),
                5,
            ),
        ] {
            let input = spec(blocks);
            refused(&dir, &input, file, "column layout");
            refused(&dir, &input, file, &format!("$.sections[0].blocks[{at}]"));
        }
        let mut separate = spec(json!([para("Head"), change(), para("A")]));
        separate["sections"]
            .as_array_mut()
            .unwrap()
            .push(json!({"blocks":[para("One"), beside_text()]}));
        compose(&dir, &separate, file);
        // An exact fit passes on both sides of the break, and is stored as wide as it was checked:
        // 170.404 mm is 48303.5 HWPUNIT, which the two conversions round differently.
        for (blocks, at) in [
            (json!([para("Head"), para(""), change(), para("A")]), [0, 2]),
            (
                json!([
                    para("Head"),
                    change(),
                    para("A"),
                    section(),
                    para("One"),
                    para("")
                ]),
                [1, 2],
            ),
        ] {
            let mut document = spec(blocks);
            document["page"] = json!({"width_mm":210,"height_mm":210,
                "margin_left_mm":19.8,"margin_right_mm":19.8});
            let input = json!({"version":"2.1","document":document,
                "visuals":[{"id":"visual","location":{"section":at[0],"paragraph":at[1]},
                    "alt":"Visual","width_mm":170.404,"height_mm":20,
                    "content":{"type":"image","path":"dot.png"}}]});
            let doc = compose(&dir, &input, file);
            let width = doc.sections[at[0]]
                .paragraphs
                .iter()
                .flat_map(|p| &p.controls)
                .find_map(|c| match c {
                    Control::Picture(picture) => Some(picture.width.0),
                    _ => None,
                });
            assert_eq!(width, Some(48303), "{file} {at:?}");
        }
    }
}

/// #1003: a caption is stored as plain text, which has no place for a line break or a tab.
#[test]
fn control_characters_in_a_caption_are_refused_in_one_column() {
    let dir = workspace("caption-controls");
    let caption = |value: Value| {
        let mut block = table(1, 40, 10);
        block["caption"] = value;
        spec(json!([para("Head"), block]))
    };
    for file in ["caption.hwpx", "caption.hwp"] {
        for c in [
            '\n', '\t', '\r', '\u{b}', '\u{1}', '\u{1f}', '\u{fffe}', '\u{ffff}',
        ] {
            for (value, field) in [
                (json!({"text":format!("표{c}하나")}), "text"),
                (
                    json!({"text":"표","caption_en":format!("Table{c}one")}),
                    "caption_en",
                ),
            ] {
                for expected in [
                    format!("$.sections[0].blocks[1].caption.{field}"),
                    "remove the line breaks, tabs, other characters".to_owned(),
                ] {
                    refused(&dir, &caption(value.clone()), file, &expected);
                }
            }
        }
        for c in [' ', '\u{7f}', '\u{85}', '\u{ad}', '\u{200b}', '\u{fffd}'] {
            compose(&dir, &caption(json!({"text":format!("표{c}하나")})), file);
        }
    }
}

/// #1039: a 2.x refusal quotes a list name as it is written, also when the name holds the words that
/// lead the path in a column refusal. The path of the refusal starts at `$.document`.
#[test]
fn a_refusal_keeps_the_words_of_a_list_name() {
    let dir = workspace("list-name");
    let name = "cannot be combined with the multi-column layout of $.lists";
    let mut document = spec(json!([para("Head")]));
    document["lists"] = json!({name:{"kind":"ordered","levels":[{"marker":"<{n}>","start":3}]}});
    for (input, path) in [
        (document.clone(), "\"$.lists\""),
        (
            json!({"version":"2.0","document":document,"visuals":[]}),
            "\"$.document.lists\"",
        ),
    ] {
        for expected in [path, &format!("'{name}'")] {
            refused(&dir, &input, "list.hwp", expected);
        }
    }
}

/// #994: in a one-column section a hard break advances the pitch of its saved line and nothing more,
/// so both formats keep the lines at their saved distance and break the page at the same line. The
/// lines use a synthetic face, so the boxes do not depend on the fonts of the host.
#[test]
fn hard_breaks_keep_the_saved_pitch_in_one_column() {
    const LINES: usize = 46;
    let dir = workspace("one-column-breaks");
    let family = "HWP Layout Fixture";
    fs::write(dir.join("fixture.ttf"), font::weight_font(family, 400)).unwrap();
    let mut runs = vec![json!({"type":"text","text":"AAAA"})];
    for _ in 1..LINES {
        runs.push(json!({"type":"line_break"}));
        runs.push(json!({"type":"text","text":"AAAA"}));
    }
    for percent in [80, 100, 160] {
        let mut input = spec(json!([{"type":"paragraph","style":"a","runs":runs}]));
        input["styles"] =
            json!({"a":{"font_family":family,"font_size_pt":10,"line_height_percent":percent}});
        for side in ["top", "bottom", "left", "right"] {
            input["page"][format!("margin_{side}_mm")] = json!(20);
        }
        let pitch = f64::from(percent) / 10.;
        let mut formats = vec![];
        for file in ["break.hwpx", "break.hwp"] {
            // One box per page: the lines of the paragraph on that page.
            let boxes: Vec<_> = fixture_boxes(&compose(&dir, &input, file), &dir)
                .into_iter()
                .filter(|row| row.1 == 1)
                .collect();
            let drawn: f64 = boxes.iter().map(|row| row.3 - row.2).sum();
            let saved = (LINES - boxes.len()) as f64 * pitch + boxes.len() as f64 * 10.;
            // Each page's box also holds up to 2.5 pt of leading. The defect added a whole line for
            // each break.
            assert!(
                (drawn - saved).abs() < 3. * boxes.len() as f64,
                "{file} at {percent}%: {drawn} instead of {saved}: {boxes:?}"
            );
            formats.push(boxes);
        }
        // The same page breaks: a line more on one page makes its box higher by a whole pitch. The
        // place of the first line on a page differs between the formats and is not compared.
        let [hwpx, hwp] = &formats[..] else {
            unreachable!()
        };
        assert!(
            hwpx.len() == hwp.len()
                && hwpx
                    .iter()
                    .zip(hwp)
                    .all(|(a, b)| { a.0 == b.0 && ((a.3 - a.2) - (b.3 - b.2)).abs() < 3. }),
            "{percent}%: {hwpx:?} and {hwp:?}"
        );
    }
}

/// 2x1 transparent GIF89a.
const PIXEL_GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x02, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

/// The one picture a document draws, as (page, x, top, bottom), and whether the render reports a
/// line that is taller than the page.
fn drawn_picture(document: &Document, name: &str) -> ((usize, f32, f32, f32), bool) {
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    let (list, _) = hwp_render::layout::layout_document_with_segments(
        document,
        &mut hwp_render::FontStore::new_isolated(),
        &mut issues,
    );
    let images: Vec<_> = list
        .pages
        .iter()
        .enumerate()
        .flat_map(|(page, p)| p.items.iter().map(move |item| (page, item)))
        .filter_map(|(page, item)| match item {
            hwp_render::display::Item::Image { x, y, h, .. } => Some((page, *x, *y, y + h)),
            _ => None,
        })
        .collect();
    let [image] = images[..] else {
        panic!("{name}: {images:?}");
    };
    let reported = issues
        .finish()
        .issues
        .iter()
        .any(|issue| issue.code == hwp_render::RenderIssueCode::ParagraphLineContentOverflow);
    (image, reported)
}

/// #994: an inline picture that no longer fits below the text, but fits an empty page or column,
/// moves there whole in both formats, also when it is exactly as high as the body. A taller one
/// is reported. The space before its paragraph counts in the fit.
#[test]
fn an_inline_picture_that_fits_an_empty_page_moves_there() {
    let dir = workspace("picture-page-fit");
    std::fs::write(dir.join("p.gif"), PIXEL_GIF).unwrap();
    for columns in [1, 2] {
        // The body is 160 mm high. A picture taller than that is placed like its text line, which
        // no longer fits after 23 lines. In two columns the last of those lines may move with it.
        for (lines, height, moves) in [
            (6, 100, false),
            (6, 140, true),
            (6, 160, true),
            (6, 170, false),
            (23, 170, true),
        ] {
            let mut blocks = vec![];
            if columns == 2 {
                blocks.push(json!({"type":"columns","count":2,"gap_mm":8}));
            }
            blocks.extend((0..lines).map(|_| para("Line")));
            blocks.push(json!({"type":"image","path":"p.gif","width_mm":40,"height_mm":height}));
            blocks.push(para("After"));
            let mut input = spec(json!(blocks));
            input["page"]["height_mm"] = json!(210);
            for side in ["top", "bottom"] {
                input["page"][format!("margin_{side}_mm")] = json!(25);
            }
            for side in ["header", "footer"] {
                input["page"][format!("margin_{side}_mm")] = json!(0);
            }
            for file in ["picture.hwpx", "picture.hwp"] {
                let document = compose(&dir, &input, file);
                let name = format!("{file}, {columns} column(s), {lines} lines, {height} mm");
                let ((page, x, top, bottom), reported) = drawn_picture(&document, &name);
                let moved = page > 0 || x > 74. * 72. / 25.4;
                assert_eq!(moved, moves, "{name}: {page} {x}");
                if moves {
                    assert!(
                        (70. ..if height > 160 { 115. } else { 95. }).contains(&top)
                            && (height > 160 || bottom < 185. * 72. / 25.4 + 0.1),
                        "{name}: {top} {bottom}"
                    );
                }
                assert_eq!(reported, height > 160, "{name}");
            }
        }
    }
    // 5 mm before the paragraph: 154 mm still fits the body with it, 156 mm fits only without it.
    // The two columns of the first page are about 152 mm high and hold 145 mm with the space.
    // Without lines and space, the picture follows the only line of its page.
    for (columns, lines, space_mm, height, target) in [
        (1, 6, 5, 154, Some((1, false))),
        (1, 6, 5, 156, None),
        (2, 6, 5, 145, Some((0, true))),
        (2, 6, 5, 150, Some((1, false))),
        (2, 0, 5, 150, Some((1, false))),
        (2, 6, 5, 154, Some((1, false))),
        (2, 6, 5, 156, None),
        (2, 6, 5, 160, None),
        (1, 0, 0, 160, Some((1, false))),
    ] {
        let mut blocks = vec![];
        if columns == 2 {
            blocks.push(json!({"type":"columns","count":2,"gap_mm":8}));
        }
        blocks.extend((0..lines).map(|_| para("Line")));
        blocks.push(json!({"type":"image","path":"p.gif","width_mm":40,"height_mm":height}));
        blocks.push(para("After"));
        let mut input = spec(json!(blocks));
        for side in ["top", "bottom"] {
            input["page"][format!("margin_{side}_mm")] = json!(25);
        }
        for side in ["header", "footer"] {
            input["page"][format!("margin_{side}_mm")] = json!(0);
        }
        let mut document = compose(&dir, &input, "spaced.hwpx");
        let picture = document.sections[0].paragraphs.len() - 2;
        let mut shape = document.header.para_shapes
            [document.sections[0].paragraphs[picture].para_shape.0 as usize]
            .clone();
        // Stored at twice the distance.
        shape.spacing_top = 2 * space_mm * 7200 / 254 * 10;
        document.sections[0].paragraphs[picture].para_shape.0 =
            document.header.para_shapes.len() as _;
        document.header.para_shapes.push(shape);
        for paragraph in &mut document.sections[0].paragraphs {
            paragraph.line_segs.clear();
        }
        let saved = synthesized(document.clone());
        assert!(!saved.sections[0].paragraphs[picture].line_segs.is_empty());
        for (form, document) in [("without saved lines", document), ("saved lines", saved)] {
            let name = format!(
                "{form}, {columns} column(s), {lines} lines, {height} mm after {space_mm} mm"
            );
            let ((page, x, top, bottom), reported) = drawn_picture(&document, &name);
            assert_eq!(
                ((page, x > 74. * 72. / 25.4), reported),
                (target.unwrap_or((0, false)), target.is_none()),
                "{name}: {top} {bottom}"
            );
        }
    }
}

/// Position, start and width of the saved lines of every body paragraph.
fn saved_lines(doc: &Document) -> Vec<Vec<(i32, i32, i32)>> {
    let paras = doc.sections[0].paragraphs.iter();
    paras
        .map(|p| {
            let lines = p.line_segs.iter();
            lines.map(|l| (l.v_pos, l.col_start, l.seg_width)).collect()
        })
        .collect()
}

/// #985: `ahwp edit` stores the lines it breaks again in the columns, as a fresh compose of the same
/// text does, before, at and after an explicit column break, and also where the edit adds or removes
/// lines or a paragraph.
#[test]
fn an_edit_of_a_native_file_keeps_the_columns() {
    let dir = workspace("edit-columns");
    let long = "가나다 라마바 ".repeat(40);
    let texts = [
        "Title",
        "First left",
        "Second left",
        "First right",
        "Second right",
        "Last",
    ];
    let blocks = |texts: &[String], right: usize| {
        let mut blocks: Vec<Value> = texts.iter().map(|text| para(text)).collect();
        blocks.insert(right, json!({"type":"break","kind":"column"}));
        blocks.insert(1, change());
        spec(Value::Array(blocks))
    };
    let texts = texts.map(String::from);
    compose(&dir, &blocks(&texts, 3), "original.hwp");
    // The text and its change: the letters of each paragraph, a new one after it, and its removal. A
    // paragraph that carries a break, or the one the break is counted from, is not removed.
    let mut edits = vec![];
    for (at, old) in texts.iter().enumerate() {
        for new in ["Changed", long.trim_end()] {
            let mut want = texts.to_vec();
            want[at] = new.into();
            edits.push((["--replace".to_string(), format!("{old}=>{new}")], want, 3));
        }
        if at > 0 {
            let right = if at < 3 { 4 } else { 3 };
            let mut want = texts.to_vec();
            want.insert(at + 1, "New".into());
            let new = format!("{old}=>New");
            edits.push((["--insert-para".to_string(), new], want, right));
        }
    }
    for at in [2, 4, 5] {
        let right = if at < 3 { 2 } else { 3 };
        let mut want = texts.to_vec();
        want.remove(at);
        edits.push((
            ["--delete-para".to_string(), texts[at].clone()],
            want,
            right,
        ));
    }
    let mut wrong = vec![];
    for ([flag, change], want, right) in edits {
        let want = saved_lines(&compose(&dir, &blocks(&want, right), "fresh.hwp"));
        let args = ["edit", "original.hwp", &flag, &change, "-o", "edited.hwp"];
        success(run(&dir, &args));
        let edited = hwp5::read_document(&dir.join("edited.hwp")).unwrap();
        let got = saved_lines(&edited.document);
        if got != want {
            let i = (0..want.len()).find(|&i| got.get(i) != want.get(i));
            let i = i.unwrap_or(0);
            let first =
                |lines: &[Vec<(i32, i32, i32)>]| lines.get(i).and_then(|p| p.first()).copied();
            let change: String = change.chars().take(30).collect();
            wrong.push(format!(
                "{flag} {change}: paragraph {i} {:?}, not {:?}",
                first(&got),
                first(&want)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #1038: an edit that adds a bookmark to a native file with columns keeps every saved line, and the
/// next edit of a paragraph with or beside the bookmark breaks its lines in the columns too.
#[test]
fn an_edit_of_a_native_file_with_a_bookmark_keeps_the_columns() {
    let dir = workspace("edit-bookmark");
    let long = "가나다 라마바 ".repeat(40);
    let long = long.trim_end();
    let compose_texts = |texts: [&str; 4], name: &str| {
        let mut blocks: Vec<Value> = texts.iter().map(|text| para(text)).collect();
        blocks.insert(1, change());
        saved_lines(&compose(&dir, &spec(Value::Array(blocks)), name))
    };
    let texts = ["Title", "First", long, "Last"];
    let original = compose_texts(texts, "original.hwp");
    for anchor in ["First", "Last"] {
        let mark = format!("{anchor}=>mark");
        let args = ["edit", "original.hwp", "--create-bookmark", &mark];
        success(run(&dir, &[&args[..], &["-o", "marked.hwp"]].concat()));
        let read = |name: &str| hwp5::read_document(&dir.join(name)).unwrap().document;
        let marked = read("marked.hwp");
        let mut controls = marked.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls);
        assert!(controls.any(is_bookmark), "setup: {anchor}");
        assert_eq!(saved_lines(&marked), original, "{anchor}");
        for at in [1, 3] {
            let mut want = texts;
            want[at] = long;
            let want = compose_texts(want, "fresh.hwp");
            let change = format!("{}=>{long}", texts[at]);
            let args = [
                "edit",
                "marked.hwp",
                "--replace",
                &change,
                "-o",
                "edited.hwp",
            ];
            success(run(&dir, &args));
            assert_eq!(saved_lines(&read("edited.hwp")), want, "{anchor}, {at}");
        }
    }
}

/// #1038: a bookmark leaves the saved lines of every paragraph of a native file, also below a switch
/// of columns in the middle of a page with a footnote, which an edit does not break again.
#[test]
fn a_new_bookmark_keeps_the_lines_of_a_native_file() {
    let dir = workspace("bookmark-native");
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    let before = hwp5::read_document(&sample).unwrap().document;
    let paragraphs = &before.sections[0].paragraphs;
    let texts: Vec<String> = paragraphs.iter().map(|p| p.plain_text()).collect();
    let all = texts.join("\n");
    let mut checked = 0;
    for (at, text) in texts.iter().enumerate().skip(16) {
        let ending: Vec<char> = text.trim_end().chars().rev().take(12).collect();
        let anchor: String = ending.into_iter().rev().collect();
        let plain = paragraphs[at].controls.is_empty() && paragraphs[at].line_segs.len() > 1;
        if !plain || all.matches(&anchor).count() != 1 {
            continue;
        }
        let args = ["--create-bookmark", &format!("{anchor}=>mark"), "-o"];
        let input = sample.to_str().unwrap();
        success(run(
            &dir,
            &[&["edit", input], &args[..], &["marked.hwp"]].concat(),
        ));
        let after = hwp5::read_document(&dir.join("marked.hwp"))
            .unwrap()
            .document;
        let marked = &after.sections[0].paragraphs;
        assert!(marked[at].controls.iter().any(is_bookmark), "setup: {at}");
        for (old, new) in paragraphs.iter().zip(marked) {
            assert_eq!(old.line_segs, new.line_segs, "{at}");
        }
        checked += 1;
    }
    assert!(checked > 3, "{checked}");
}

/// #985: the second edit of a file that had no saved lines keeps the columns, although the first one
/// left lines in the edited paragraph only.
#[test]
fn a_second_edit_of_a_file_without_lines_keeps_the_columns() {
    let dir = workspace("edit-twice");
    let blocks = |last: &str| {
        let end = json!({"type":"break","kind":"column"});
        spec(json!([
            para("Title"),
            change(),
            para("Left"),
            end,
            para(last)
        ]))
    };
    compose(&dir, &blocks("Last"), "original.hwpx");
    let args = [
        "convert",
        "original.hwpx",
        "-o",
        "0.hwp",
        "--preserve-layout",
    ];
    success(run(&dir, &args));
    for (i, change) in ["Last=>Once", "Once=>Twice", "Twice=>Again"]
        .iter()
        .enumerate()
    {
        let (from, to) = (format!("{i}.hwp"), format!("{}.hwp", i + 1));
        success(run(&dir, &["edit", &from, "--replace", change, "-o", &to]));
        let edited = hwp5::read_document(&dir.join(&to)).unwrap().document;
        let want = saved_lines(&compose(&dir, &blocks("Once"), "fresh.hwp"));
        let got = saved_lines(&edited);
        assert_eq!(got.last(), want.last(), "edit {}", i + 1);
        assert!(got[0].is_empty(), "the other paragraphs stay without lines");
    }
}

/// #985: a changed space after a paragraph, and a table that grew, move the lines below them in the
/// column as in a fresh compose, also where unchanged paragraphs stand between the two edits.
#[test]
fn an_edit_moves_the_lines_below_a_changed_space_or_table() {
    let dir = workspace("edit-space");
    for right in [false, true] {
        let blocks = |spaced: bool, last: &str| {
            let end = json!({"type":"break","kind":"column"});
            let mut blocks = vec![para("Title"), change()];
            if right {
                blocks.extend([para("Left"), end]);
            }
            let mut first = para("First");
            if spaced {
                first["style"] = json!("spaced");
            }
            blocks.extend([first, para("Second"), para(last)]);
            let mut spec = spec(Value::Array(blocks));
            spec["styles"] = json!({"spaced": {"spacing_after_pt": 36}});
            spec
        };
        compose(&dir, &blocks(false, "Last"), "original.hwp");
        let args = ["edit", "original.hwp", "--set-para", "First=>bottom:12.7"];
        let args = [&args[..], &["--replace", "Last=>End", "-o", "edited.hwp"]].concat();
        success(run(&dir, &args));
        let edited = hwp5::read_document(&dir.join("edited.hwp"))
            .unwrap()
            .document;
        let want = compose(&dir, &blocks(true, "End"), "fresh.hwp");
        assert_eq!(saved_lines(&edited), saved_lines(&want), "right {right}");

        let blocks = |letters: &str| {
            let mut runs = vec![];
            for letter in letters.split('\n') {
                runs.extend([
                    json!({"type":"line_break"}),
                    json!({"type":"text","text":letter}),
                ]);
            }
            let text = json!({"type":"paragraph","runs":runs[1..]});
            let end = json!({"type":"break","kind":"column"});
            let mut grid = table(1, 40, 10);
            grid["rows"][0]["cells"][0] = json!({"blocks":[text]});
            let mut blocks = vec![para("Title"), change()];
            if right {
                blocks.extend([para("Left"), end]);
            }
            blocks.extend([grid, text, para("Last")]);
            spec(Value::Array(blocks))
        };
        compose(&dir, &blocks("X"), "original.hwp");
        for letters in ["A", "A\nB\nC\nD"] {
            let change = format!("X=>{letters}");
            let args = [
                "edit",
                "original.hwp",
                "--replace",
                &change,
                "-o",
                "edited.hwp",
            ];
            success(run(&dir, &args));
            let edited = hwp5::read_document(&dir.join("edited.hwp"))
                .unwrap()
                .document;
            let want = compose(&dir, &blocks(letters), "fresh.hwp");
            assert_eq!(
                saved_lines(&edited),
                saved_lines(&want),
                "{letters:?} right {right}"
            );
        }
    }
}

/// #985: an unchanged table below a changed space keeps the height of its rows, and a paragraph that
/// an edit moves to the next page takes the ones below it along.
#[test]
fn an_edit_moves_what_stands_below_it_to_the_right_place() {
    let dir = workspace("edit-below");
    let edits = |original: &Value, edits: &[&[&str]], fresh: &Value| {
        let original = compose(&dir, original, "edited.hwp");
        for args in edits {
            std::fs::rename(dir.join("edited.hwp"), dir.join("original.hwp")).unwrap();
            let args = [&["edit", "original.hwp"], *args, &["-o", "edited.hwp"]].concat();
            success(run(&dir, &args));
        }
        let edited = hwp5::read_document(&dir.join("edited.hwp")).unwrap();
        let fresh = compose(&dir, fresh, "fresh.hwp");
        assert_eq!(
            saved_lines(&edited.document),
            saved_lines(&fresh),
            "{edits:?}"
        );
        [original, fresh].map(|doc| saved_lines(&doc))
    };
    let edit = |original: &Value, args: &[&str], fresh: &Value| edits(original, &[args], fresh);
    let end = || json!({"type":"break","kind":"column"});

    let blocks = |spaced: bool, last: &str| {
        let mut runs = vec![json!({"type":"text","text":"A"})];
        for letter in ["B", "C", "D"] {
            runs.extend([
                json!({"type":"line_break"}),
                json!({"type":"text","text":letter}),
            ]);
        }
        let mut grid = table(1, 40, 10);
        grid["rows"][0]["cells"][0] = json!({"blocks":[{"type":"paragraph","runs":runs}]});
        let mut first = para("First");
        if spaced {
            first["style"] = json!("spaced");
        }
        let blocks = json!([
            para("Title"),
            change(),
            para("Left"),
            end(),
            first,
            grid,
            para(last)
        ]);
        let mut spec = spec(blocks);
        spec["styles"] = json!({"spaced": {"spacing_after_pt": 36}});
        spec
    };
    let args = ["--set-para", "First=>bottom:12.7", "--replace", "Last=>End"];
    edit(&blocks(false, "Last"), &args, &blocks(true, "End"));

    // Y opened the page before the edit, and X does after it.
    let blocks = |large: bool, last: &str| {
        let mut blocks = vec![change(), para("Left"), end()];
        blocks.extend((0..35).map(|_| para("R")));
        let mut x = para("X");
        if large {
            x["style"] = json!("large");
        }
        blocks.extend([x, para("Y"), para(last)]);
        let mut spec = spec(Value::Array(blocks));
        spec["page"] = json!({"width_mm":210,"height_mm":297,"margin_top_mm":11});
        spec["styles"] = json!({"large": {"font_size_pt": 16, "line_height_percent": 100}});
        spec
    };
    let args = [
        "--set-format",
        "X:size=16",
        "--set-para",
        "X=>line-spacing:100%",
    ];
    let args = [&args[..], &["--replace", "Z=>W"]].concat();
    let lines = edit(&blocks(false, "Z"), &args, &blocks(true, "W"));
    let tops = lines.map(|lines| {
        lines[lines.len() - 3..]
            .iter()
            .map(|p| p[0].0)
            .collect::<Vec<_>>()
    });
    let expected = [vec![66500, 0, 1900], vec![0, 1900, 3800]];
    assert_eq!(tops, expected, "setup");

    // X takes the same advance with a taller line, so the columns below it begin lower.
    let blocks = |large: bool, last: &str| {
        let mut x = para("X");
        if large {
            x["style"] = json!("large");
        }
        let mut blocks = vec![x, change(), para("Left"), end()];
        blocks.extend((0..34).map(|_| para("R")));
        blocks.push(para(last));
        let mut spec = spec(Value::Array(blocks));
        spec["page"] = json!({"width_mm":210,"height_mm":297,"margin_top_mm":18});
        spec["styles"] = json!({"large": {"font_size_pt": 16, "line_height_percent": 100}});
        spec
    };
    let lines = edit(&blocks(false, "Z"), &args, &blocks(true, "W"));
    let tops = lines.map(|lines| [2, 1].map(|back| lines[lines.len() - back][0].0));
    assert_eq!(tops, [[62700, 0], [0, 1900]], "setup");

    // The first edit keeps the height of the object of the table.
    let blocks = |rows: usize, last: &str| {
        let mut grid = table(1, 40, 10);
        grid["rows"] = json!(vec![grid["rows"][0].clone(); rows]);
        spec(json!([change(), para("Left"), end(), grid, para(last)]))
    };
    let steps: [&[&str]; 2] = [&["--delete-row", "0:1"], &["--replace", "Last=>End"]];
    edits(&blocks(2, "Last"), &steps, &blocks(1, "End"));

    // On the landscape page the table is taller than the body, and its line as low as its row
    // height.
    let blocks = |orientation: &str, last: &str| {
        let letters = (0..28).flat_map(|at| {
            let text = json!({"type":"text","text":"a"});
            [json!({"type":"line_break"}), text]
                .into_iter()
                .skip(usize::from(at == 0))
        });
        let mut grid = table(1, 40, 10);
        grid["outer_margin_mm"] = json!(2);
        let runs = letters.collect::<Vec<_>>();
        grid["rows"][0]["cells"][0] = json!({"blocks":[{"type":"paragraph","runs":runs}]});
        let mut blocks = vec![change(), para("Left"), end()];
        blocks.extend((0..12).map(|_| para("R")));
        blocks.extend([grid, para(last)]);
        let mut spec = spec(Value::Array(blocks));
        spec["page"] = json!({"width_mm":210,"height_mm":297,"orientation":orientation});
        spec
    };
    for (from, to) in [("landscape", "portrait"), ("portrait", "landscape")] {
        let to_arg = format!("orientation:{to}");
        let args = ["--set-page", &to_arg, "--replace", "Last=>End"];
        edit(&blocks(from, "Last"), &args, &blocks(to, "End"));
    }
}

/// #985: an inline table in columns takes the same room in an edit as in a fresh compose, whether
/// its rows fit their height, need more or need more than the body, with and without outer margins,
/// and also where a version before #985 left its line as low as its object.
#[test]
fn an_edit_gives_every_table_the_room_of_a_fresh_compose() {
    let dir = workspace("edit-tables");
    let blocks = |letters: usize, margin: u32, spaced: bool, last: &str| {
        let letters = (0..letters).flat_map(|at| {
            let text = json!({"type":"text","text":"a"});
            [json!({"type":"line_break"}), text]
                .into_iter()
                .skip(usize::from(at == 0))
        });
        let runs = letters.collect::<Vec<_>>();
        let mut grid = table(1, 40, 10);
        grid["outer_margin_mm"] = json!(margin);
        grid["rows"][0]["cells"][0] = json!({"blocks":[{"type":"paragraph","runs":runs}]});
        let mut first = para("First");
        if spaced {
            first["style"] = json!("spaced");
        }
        let end = json!({"type":"break","kind":"column"});
        let mut spec = spec(json!([
            change(),
            para("Left"),
            end,
            first,
            grid,
            para(last)
        ]));
        spec["page"] = json!({"width_mm":210,"height_mm":297,"orientation":"landscape"});
        spec["styles"] = json!({"spaced": {"spacing_after_pt": 36}});
        spec
    };
    let mut wrong = vec![];
    for margin in [0, 6] {
        let low = compose(&dir, &blocks(1, margin, false, "Last"), "low.hwp");
        for letters in [1, 4, 22, 25, 30] {
            for spaced in [false, true] {
                let want = compose(&dir, &blocks(letters, margin, spaced, "End"), "fresh.hwp");
                let original = blocks(letters, margin, false, "Last");
                let mut original = compose(&dir, &original, "original.hwp");
                for old in [false, true] {
                    if old {
                        let at = original.sections[0].paragraphs.len() - 2;
                        let line = |doc: &Document| doc.sections[0].paragraphs[at].line_segs[0];
                        let (kept, short) = (line(&original).v_pos, line(&low));
                        let lines = &mut original.sections[0].paragraphs[at].line_segs;
                        lines[0] = short;
                        lines[0].v_pos = kept;
                        let options = hwp5::WriteOptions {
                            preserve_linesegs: true,
                            ..Default::default()
                        };
                        let path = dir.join("original.hwp");
                        hwp5::write_document(&original, &path, &options).unwrap();
                    }
                    let mut args = vec!["edit", "original.hwp", "--replace", "Last=>End"];
                    if spaced {
                        args.extend(["--set-para", "First=>bottom:12.7"]);
                    }
                    args.extend(["-o", "edited.hwp"]);
                    success(run(&dir, &args));
                    let edited = hwp5::read_document(&dir.join("edited.hwp")).unwrap();
                    let (got, want) = (saved_lines(&edited.document), saved_lines(&want));
                    if got != want {
                        let tops = |lines: &[Vec<(i32, i32, i32)>]| {
                            let lines = &lines[lines.len() - 3..];
                            lines.iter().map(|p| p[0].0).collect::<Vec<_>>()
                        };
                        wrong.push(format!(
                            "margin {margin}, {letters} lines, spaced {spaced}, old {old}: {:?}, not {:?}",
                            tops(&got),
                            tops(&want)
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
