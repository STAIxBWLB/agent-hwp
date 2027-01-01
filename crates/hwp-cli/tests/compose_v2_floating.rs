//! Floating DocumentSpec 2.1 visuals through the real `compose` command (#880). Render checks read
//! boxes only, never glyphs.
#[path = "common/fixture_skip.rs"]
mod fixture_skip;
#[path = "../../hwp-render/tests/support/font.rs"]
mod font;
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{
    BorderFill, Control, Document, HwpChar, ParaShapeId, Paragraph, Picture, TextWrap,
};
use hwp_render::display::Item;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use temp_path::TempPath;

const FORMATS: [&str; 2] = ["out.hwpx", "out.hwp"];

const PHOTO: &[u8] = include_bytes!("../../../examples/document-spec-v2/photo.png");

/// The supported anchor and wrap pairs, with the attribute word Hangul stored for the same picture
/// in the `.hwp` files it saved (gt880 set, picture at the top left of its anchor).
const MEASURED: [(&str, &str, u32); 6] = [
    ("paper", "behind_text", 0x044a_2000),
    ("paper", "in_front_of_text", 0x046a_2000),
    ("page", "behind_text", 0x044a_2108),
    ("page", "in_front_of_text", 0x046a_2108),
    ("paragraph", "square", 0x040a_2310),
    ("paragraph", "top_and_bottom", 0x042a_2310),
];

/// HWPUNIT of a length in millimetres.
fn hu(mm: f64) -> i32 {
    (mm * 7200.0 / 25.4).round() as i32
}

fn workspace(name: &str) -> TempPath {
    let dir = TempPath::new("compose-floating", name);
    // Not `create_dir_all`: `TempPath` removes the directory, so it must be this test's own.
    fs::create_dir(&*dir).unwrap();
    fs::write(dir.join("photo.png"), PHOTO).unwrap();
    dir
}

fn text(value: &str) -> Value {
    json!({"type": "paragraph", "runs": [{"type": "text", "text": value}]})
}

fn placement(anchor: &str, wrap: &str, x: f64, y: f64) -> Value {
    json!({
        "mode": "floating", "anchor": anchor, "wrap": wrap,
        "horizontal": {"offset_mm": x}, "vertical": {"offset_mm": y}
    })
}

/// A 40 x 20 mm image at body paragraph 1.
fn image(id: &str, placement: Value) -> Value {
    json!({
        "id": id, "alt": id, "width_mm": 40, "height_mm": 20,
        "location": {"section": 0, "paragraph": 1},
        "placement": placement,
        "content": {"type": "image", "path": "photo.png"}
    })
}

/// A4 with 20 mm side margins, a 25 mm top margin and a 10 mm header area: the body starts at
/// (20, 35) mm.
fn spec(visuals: Vec<Value>) -> Value {
    json!({
        "version": "2.1",
        "document": {"version": "1.0", "sections": [{
            "page": {
                "width_mm": 210, "height_mm": 297,
                "margin_left_mm": 20, "margin_right_mm": 20,
                "margin_top_mm": 25, "margin_bottom_mm": 15,
                "margin_header_mm": 10, "margin_footer_mm": 10
            },
            "blocks": [text("Before"), text("Title"), text("After")]
        }]},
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
fn composed(dir: &Path, spec: &Value, target: &str) -> Document {
    let output = compose(dir, spec, target, false);
    assert!(
        output.status.success(),
        "{target}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = dir.join(target);
    if target.ends_with(".hwp") {
        hwp5::read_document(&path).unwrap().document
    } else {
        hwpx::read_document(&path).unwrap().document
    }
}

fn pictures(document: &Document) -> Vec<&Picture> {
    document.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect()
}

/// The box of every picture on the first page, in points.
fn drawn(document: Document) -> Vec<[f32; 4]> {
    drawn_pages(document).swap_remove(0)
}

/// As [`drawn`], with the lines the file holds: `ahwp render` lays out a composed HWPX without any.
fn drawn_as_stored(document: &Document) -> Vec<[f32; 4]> {
    picture_boxes(&laid_out_as_stored(document)).swap_remove(0)
}

fn laid_out(mut document: Document) -> hwp_render::display::DisplayList {
    relayout(&mut document);
    laid_out_as_stored(&document)
}

fn laid_out_as_stored(document: &Document) -> hwp_render::display::DisplayList {
    laid_out_with(document, hwp_render::FontStore::new_isolated())
}

fn laid_out_with(
    document: &Document,
    mut fonts: hwp_render::FontStore,
) -> hwp_render::display::DisplayList {
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    hwp_render::layout::layout_document(document, &mut fonts, &mut issues)
}

/// The box of every picture on every page, in drawing order, in points.
fn drawn_pages(document: Document) -> Vec<Vec<[f32; 4]>> {
    picture_boxes(&laid_out(document))
}

fn picture_boxes(list: &hwp_render::display::DisplayList) -> Vec<Vec<[f32; 4]>> {
    list.pages
        .iter()
        .map(|page| {
            page.items
                .iter()
                .filter_map(|item| match item {
                    Item::Image { x, y, w, h, .. } => Some([*x, *y, *w, *h]),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

/// `drawn` holds a box at each expected (left, top) in millimetres, in that order, within the
/// 0.5 mm the issue allows.
#[track_caller]
fn assert_places(drawn: &[[f32; 4]], expected: &[(f32, f32)], context: &str) {
    let mm = |pt: f32| pt * 25.4 / 72.0;
    assert!(
        drawn.len() == expected.len()
            && drawn.iter().zip(expected).all(|(found, (x, y))| {
                (mm(found[0]) - x).abs() <= 0.5 && (mm(found[1]) - y).abs() <= 0.5
            }),
        "{context}: {:?} mm, expected {expected:?}",
        drawn
            .iter()
            .map(|found| (mm(found[0]), mm(found[1])))
            .collect::<Vec<_>>()
    );
}

/// The floating pictures of a section's headers (`head`) or footers (`foot`).
fn furniture_pictures<'a>(
    document: &'a Document,
    section: usize,
    ctrl_id: &'a [u8; 4],
) -> Vec<&'a Picture> {
    document.sections[section]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(move |control| match control {
            Control::Generic(generic) if generic.ctrl_id == *ctrl_id => Some(generic),
            _ => None,
        })
        .flat_map(|generic| &generic.paragraph_lists)
        .flat_map(|list| &list.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect()
}

/// [`spec`] on two pages, with one-paragraph headers and footers in the named variants.
fn furniture_spec(variants: &[&str], visuals: Vec<Value>) -> Value {
    let mut spec = spec(visuals);
    let section = &mut spec["document"]["sections"][0];
    section["blocks"] = json!([
        text("Before"),
        text("Title"),
        {"type": "break", "kind": "page"},
        text("After")
    ]);
    for variant in variants {
        section["header"][variant] = json!([text("Running head")]);
        section["footer"][variant] = json!([text("Running foot")]);
    }
    spec
}

/// A 40 x 20 mm image at paragraph 0 of the section's header or footer (`field`) for `pages`.
fn furniture_image(id: &str, field: &str, pages: &str, placement: Value) -> Value {
    let mut visual = image(id, placement);
    visual["location"] = json!({"section": 0, field: {"pages": pages, "paragraph": 0}});
    visual
}

#[track_caller]
fn refused(dir: &Path, spec: &Value, code: &str, path: &str) -> String {
    let mut message = String::new();
    for target in FORMATS {
        let _ = fs::remove_file(dir.join(target));
        let result = compose(dir, spec, target, false);
        message = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(
            result.status.code() == Some(1) && message.contains(code) && message.contains(path),
            "expected {code} at {path} ({target}), got {:?} {message}",
            result.status.code()
        );
        assert!(!dir.join(target).exists(), "{target} was written");
    }
    message
}

/// The stored attribute word is the one Hangul writes, and both formats read back the same
/// anchor, offsets, wrap, order and settings.
#[test]
fn every_supported_placement_is_stored_as_hangul_stores_it() {
    let dir = workspace("measured");
    for (anchor, wrap, word) in MEASURED {
        let mut floating = placement(anchor, wrap, 30.0, 50.0);
        floating["z_order"] = json!(7);
        let spec = spec(vec![image("photo", floating)]);
        let read = FORMATS.map(|target| {
            let document = composed(&dir, &spec, target);
            let [picture] = pictures(&document)[..] else {
                panic!("{anchor}/{wrap} {target}: one picture expected");
            };
            if target.ends_with(".hwp") {
                let stored = u32::from_le_bytes(picture.common_data[..4].try_into().unwrap());
                assert_eq!(stored, word, "{anchor}/{wrap}: {stored:#010x}");
            }
            assert!(!picture.treat_as_char, "{anchor}/{wrap} {target}");
            assert_eq!(
                (picture.horz_offset, picture.vert_offset, picture.z_order),
                (hu(30.0), hu(50.0), 7),
                "{anchor}/{wrap} {target}"
            );
            picture.placement.clone().expect("a floating placement")
        });
        assert_eq!(read[0], read[1], "{anchor}/{wrap}");
        let settings = read[0].picture_settings.expect("measured settings");
        assert!(settings.flow_with_text && !settings.allow_overlap);
        let expected = match wrap {
            "behind_text" => TextWrap::BehindText,
            "in_front_of_text" => TextWrap::InFrontOfText,
            "square" => TextWrap::Square,
            _ => TextWrap::TopAndBottom,
        };
        assert_eq!(read[0].text_wrap, expected);
    }
}

/// Hangul measures a paragraph-anchored picture from the line that holds its control, so the
/// control comes before the text, as in Hangul's own files. Section definitions stay in front of
/// it, pictures keep their order, and the text keeps its character shapes. Paragraph 0 holds only
/// the section definitions; paragraph 1 is the first block.
#[test]
fn a_floating_picture_is_anchored_before_the_text() {
    let dir = workspace("anchor-first");
    for paragraph in [0, 1] {
        let picture = |id: &str, z: i32| {
            let mut floating = placement("paper", "in_front_of_text", 30.0, 100.0 * f64::from(z));
            floating["z_order"] = json!(z);
            let mut image = image(id, floating);
            image["location"]["paragraph"] = json!(paragraph);
            image
        };
        let styled = |visuals: Vec<Value>| {
            let mut spec = spec(visuals);
            spec["document"]["sections"][0]["blocks"][0] = json!({
                "type": "paragraph", "runs": [
                    {"type": "text", "text": "Plain "},
                    {"type": "text", "text": "bold", "bold": true}
                ]
            });
            spec
        };
        for target in FORMATS {
            let plain = composed(&dir, &styled(vec![]), target);
            fs::remove_file(dir.join(target)).unwrap();
            let document = composed(
                &dir,
                &styled(vec![picture("first", 1), picture("second", 2)]),
                target,
            );
            fs::remove_file(dir.join(target)).unwrap();
            let order: Vec<u32> = pictures(&document).iter().map(|p| p.z_order).collect();
            assert_eq!(order, [1, 2], "{paragraph} {target}");

            let host = &document.sections[0].paragraphs[paragraph];
            let leading = host
                .chars
                .iter()
                .take_while(|char| matches!(char, HwpChar::ExtCtrl { .. }))
                .count();
            assert_eq!(leading, host.controls.len(), "{paragraph} {target}");
            assert!(
                host.controls[leading - 2..]
                    .iter()
                    .all(|control| matches!(control, Control::Picture(_))),
                "{paragraph} {target}"
            );
            let shapes = text_shapes(host);
            assert_eq!(
                shapes,
                text_shapes(&plain.sections[0].paragraphs[paragraph]),
                "{paragraph} {target}"
            );
            if paragraph == 1 {
                assert_eq!(shapes.len(), "Plain bold".len(), "{target}");
                assert_ne!(shapes[0].1, shapes[9].1, "{target}");
            }
        }
    }
}

/// Each text character with the character shape active at it.
fn text_shapes(paragraph: &Paragraph) -> Vec<(char, u16)> {
    let mut at = 0;
    let mut shapes = Vec::new();
    for char in &paragraph.chars {
        if let HwpChar::Text(value) = char {
            let active = paragraph
                .char_shape_runs
                .iter()
                .rfind(|(start, _)| *start <= at)
                .unwrap();
            shapes.push((*value, active.1.0));
        }
        at += char.wchar_width();
    }
    shapes
}

/// Alignment is resolved against the anchor, and the picture is drawn there within 0.5 mm.
#[test]
fn paper_and_page_pictures_are_drawn_where_the_spec_puts_them() {
    let dir = workspace("drawn");
    // Paper 210 x 297; body from (20, 35) to (190, 272).
    let cases = [
        (
            "paper",
            json!({"offset_mm": 0}),
            json!({"offset_mm": 0}),
            (0.0, 0.0),
        ),
        (
            "paper",
            json!({"align": "center"}),
            json!({"align": "center"}),
            (85.0, 138.5),
        ),
        (
            "paper",
            json!({"align": "right"}),
            json!({"align": "bottom"}),
            (170.0, 277.0),
        ),
        (
            "page",
            json!({"align": "left"}),
            json!({"align": "top"}),
            (20.0, 35.0),
        ),
        (
            "page",
            json!({"align": "right"}),
            json!({"align": "bottom"}),
            (150.0, 252.0),
        ),
        (
            "page",
            json!({"offset_mm": -10}),
            json!({"offset_mm": -5}),
            (10.0, 30.0),
        ),
    ];
    for wrap in ["behind_text", "in_front_of_text"] {
        for (anchor, horizontal, vertical, (x, y)) in &cases {
            let floating = json!({
                "mode": "floating", "anchor": anchor, "wrap": wrap,
                "horizontal": horizontal, "vertical": vertical
            });
            let spec = spec(vec![image("photo", floating)]);
            for target in FORMATS {
                let boxes = drawn(composed(&dir, &spec, target));
                let [found] = boxes[..] else {
                    panic!("{anchor} {horizontal} {vertical} {target}: {boxes:?}");
                };
                for (got, mm) in found.iter().zip([*x, *y, 40.0, 20.0]) {
                    assert!(
                        (got * 25.4 / 72.0 - mm).abs() <= 0.5,
                        "{anchor} {horizontal} {vertical} {wrap} {target}: {found:?} pt, expected {mm} mm"
                    );
                }
            }
        }
    }
}

/// Text lines are where they are without the picture.
#[test]
fn a_picture_behind_or_in_front_of_text_does_not_move_the_text() {
    let dir = workspace("flow");
    let lines = |document: &Document| -> Vec<(i32, i32, i32)> {
        document.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.line_segs)
            .map(|line| (line.v_pos, line.col_start, line.seg_width))
            .collect()
    };
    for target in FORMATS {
        let mut plain = composed(&dir, &spec(Vec::new()), target);
        relayout(&mut plain);
        assert!(!lines(&plain).is_empty());
        for (anchor, wrap, _) in &MEASURED[..4] {
            let spec = spec(vec![image("photo", placement(anchor, wrap, 0.0, 0.0))]);
            let mut document = composed(&dir, &spec, target);
            relayout(&mut document);
            assert_eq!(lines(&document), lines(&plain), "{anchor}/{wrap} {target}");
        }
    }
}

/// A paragraph with nothing but the picture is as tall as the empty paragraph it was, in a file
/// with saved lines and in one without.
#[test]
fn a_picture_at_an_empty_paragraph_does_not_move_what_follows() {
    let dir = workspace("empty-flow");
    let styles = [
        json!({"font_size_pt": 30, "line_height_percent": 160}),
        json!({"font_size_pt": 20, "line_height_percent": 200, "spacing_before_pt": 15}),
        json!({"font_size_pt": 20, "spacing_after_pt": 25, "keep_with_next": true}),
    ];
    for style in styles {
        let page = |visuals: Vec<Value>| {
            let mut spec = spec(visuals);
            spec["document"]["styles"] = json!({"tall": style.clone()});
            spec["document"]["sections"][0]["blocks"][1] = json!({
                "type": "paragraph", "style": "tall", "runs": [{"type": "text", "text": ""}]
            });
            spec
        };
        // Drawn in the line of the paragraph after the empty one.
        let mut follower = image("follower", json!("inline"));
        follower["location"]["paragraph"] = json!(3);
        for target in FORMATS {
            let plain = composed(&dir, &page(vec![follower.clone()]), target);
            for (anchor, wrap, _) in &MEASURED[..4] {
                let mut floating = image("photo", placement(anchor, wrap, 100.0, 200.0));
                floating["location"]["paragraph"] = json!(2);
                let both = composed(&dir, &page(vec![floating, follower.clone()]), target);
                for (alone, boxes) in [
                    (drawn_as_stored(&plain), drawn_as_stored(&both)),
                    (drawn(plain.clone()), drawn(both.clone())),
                ] {
                    assert_eq!(
                        (alone.len(), boxes.len()),
                        (1, 2),
                        "{anchor}/{wrap} {target}"
                    );
                    assert!(
                        boxes.contains(&alone[0]),
                        "{anchor}/{wrap} {target} {style}: {boxes:?} moved {alone:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_shaded_paragraph_keeps_its_fill_around_a_floating_picture() {
    const FILL: u32 = 0x0012_3456;
    let dir = workspace("shaded");
    let fills = |document: &Document| -> Vec<[f32; 4]> {
        let mut fonts = hwp_render::FontStore::new_isolated();
        let mut issues = hwp_render::RenderIssueAccumulator::new();
        hwp_render::layout::layout_document(document, &mut fonts, &mut issues).pages[0]
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Rect { x, y, w, h, fill } if *fill == FILL => Some([*x, *y, *w, *h]),
                _ => None,
            })
            .collect()
    };
    for (anchor, wrap, _) in &MEASURED[..4] {
        let mut page = spec(vec![image("photo", placement(anchor, wrap, 100.0, 200.0))]);
        page["document"]["sections"][0]["blocks"][1] = text("");
        page["visuals"][0]["location"]["paragraph"] = json!(2);
        let mut document = composed(&dir, &page, "out.hwpx");
        document.header.border_fills.push(BorderFill {
            bg_color: Some(FILL),
            ..Default::default()
        });
        let paragraph = &mut document.sections[0].paragraphs[2];
        assert!(paragraph.line_segs.is_empty());
        let mut shape = document.header.para_shapes[usize::from(paragraph.para_shape.0)].clone();
        shape.border_fill_id = document.header.border_fills.len() as u16;
        paragraph.para_shape = ParaShapeId(document.header.para_shapes.len() as u16);
        document.header.para_shapes.push(shape);

        let without_lines = fills(&document);
        relayout(&mut document);
        let with_lines = fills(&document);
        let ([lined], [bare]) = (with_lines.as_slice(), without_lines.as_slice()) else {
            panic!("{anchor}/{wrap}: {with_lines:?} {without_lines:?}");
        };
        // Without saved lines a fill also covers the line spacing, for text as well.
        assert_eq!(bare[..3], lined[..3], "{anchor}/{wrap}");
        assert!(bare[3] >= lined[3], "{anchor}/{wrap}: {bare:?} {lined:?}");
    }
}

fn relayout(document: &mut Document) {
    let mut fonts = hwp_render::FontStore::new_isolated();
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(document, &mut fonts, &mut issues);
}

#[test]
fn an_unsupported_pair_names_the_supported_set() {
    let dir = workspace("unsupported");
    for (anchor, wrap) in [
        ("paper", "square"),
        ("page", "top_and_bottom"),
        ("column", "square"),
        ("column", "behind_text"),
        ("paragraph", "behind_text"),
        ("paragraph", "in_front_of_text"),
    ] {
        let spec = spec(vec![image("photo", placement(anchor, wrap, 0.0, 0.0))]);
        let message = refused(
            &dir,
            &spec,
            "unsupported_placement",
            "$.visuals[0].placement",
        );
        for word in [
            "paper",
            "page",
            "behind_text",
            "in_front_of_text",
            "paragraph",
            "square",
            "top_and_bottom",
        ] {
            assert!(
                message.contains(word),
                "{anchor}/{wrap}: {word} missing in {message}"
            );
        }
    }
}

/// A section with several columns takes inline visuals only, also where a `columns` block has
/// returned to the full width. The other section keeps its floating picture.
#[test]
fn a_section_with_several_columns_refuses_a_floating_picture() {
    let dir = workspace("columns");
    for (anchor, wrap, _) in MEASURED {
        for full_width in [false, true] {
            let mut spec = spec(vec![image("photo", placement(anchor, wrap, 0.0, 0.0))]);
            let section = &mut spec["document"]["sections"][0];
            section["columns"] = json!({"count": 2, "gap_mm": 8});
            section["blocks"][1] = text("");
            if full_width {
                let one = json!({"type": "columns", "count": 1, "gap_mm": 0});
                section["blocks"].as_array_mut().unwrap().insert(0, one);
            }
            let message = refused(&dir, &spec, "compile_error", "$.visuals[0]");
            for word in ["standalone inline visual", "single-column section"] {
                assert!(
                    message.contains(word),
                    "{anchor}/{wrap}: {word} missing in {message}"
                );
            }
            let single = spec["document"]["sections"][0].clone();
            let sections = spec["document"]["sections"].as_array_mut().unwrap();
            sections.push(single);
            sections[0].as_object_mut().unwrap().remove("columns");
            sections[0]["blocks"] = json!([text("Before"), text(""), text("After")]);
            for target in FORMATS {
                let document = composed(&dir, &spec, target);
                assert_eq!(pictures(&document).len(), 1, "{anchor}/{wrap} {target}");
                fs::remove_file(dir.join(target)).unwrap();
            }
        }
    }
}

#[test]
fn a_box_that_leaves_its_area_is_refused() {
    let dir = workspace("outside");
    for (anchor, wrap, x, y, name) in [
        ("paper", "behind_text", 170.5, 0.0, "horizontal"),
        ("paper", "behind_text", 0.0, 277.5, "vertical"),
        ("paper", "in_front_of_text", -0.5, 0.0, "horizontal"),
        ("page", "behind_text", -20.5, 0.0, "horizontal"),
        ("page", "behind_text", 0.0, 242.5, "vertical"),
        ("paragraph", "square", 130.5, 0.0, "horizontal"),
        ("paragraph", "top_and_bottom", 0.0, -0.5, "vertical"),
        // Past the range of a stored length: refused, not a panic.
        ("page", "behind_text", 1e12, 0.0, "horizontal"),
        ("page", "behind_text", 0.0, 1e12, "vertical"),
        ("page", "behind_text", -1e12, 0.0, "horizontal"),
    ] {
        let spec = spec(vec![image("photo", placement(anchor, wrap, x, y))]);
        let path = format!("$.visuals[0].placement.{name}");
        refused(&dir, &spec, "layout_overflow", &path);
    }
    // The column is stored a little wider than 170 mm. With two decimals the message gave 170.01
    // and 170.00 mm, which hides how close the two are.
    let mut wide = image("photo", placement("paragraph", "square", 0.0, 0.0));
    wide["width_mm"] = json!(170.014);
    refused(
        &dir,
        &spec(vec![wide]),
        "runs from 0.000 to 170.014 mm",
        "the column of its paragraph, which is 170.004 mm",
    );
    // The last position that fits.
    for (anchor, x, y) in [("paper", 170.0, 277.0), ("page", -20.0, 242.0)] {
        let spec = spec(vec![image("photo", placement(anchor, "behind_text", x, y))]);
        for target in FORMATS {
            composed(&dir, &spec, target);
        }
    }
}

#[test]
fn overlap_needs_consent_and_an_order() {
    let dir = workspace("overlap");
    let pair = |allow: [bool; 2], order: [u32; 2], x: f64| {
        let visual = |index: usize, x: f64| {
            let mut floating = placement("paper", "in_front_of_text", x, 100.0);
            floating["allow_overlap"] = json!(allow[index]);
            floating["z_order"] = json!(order[index]);
            image(["first", "second"][index], floating)
        };
        spec(vec![visual(0, 20.0), visual(1, x)])
    };
    let path = "$.visuals[1].placement";
    refused(
        &dir,
        &pair([false, false], [0, 1], 30.0),
        "visual_overlap",
        path,
    );
    refused(
        &dir,
        &pair([true, false], [0, 1], 30.0),
        "visual_overlap",
        path,
    );
    refused(
        &dir,
        &pair([true, true], [3, 3], 30.0),
        "ambiguous_z_order",
        path,
    );
    for target in FORMATS {
        // Boxes that only touch do not overlap.
        assert_eq!(
            pictures(&composed(&dir, &pair([false; 2], [0, 0], 60.0), target)).len(),
            2
        );
        let document = composed(&dir, &pair([true, true], [4, 2], 30.0), target);
        let found = pictures(&document);
        assert_eq!(
            found.iter().map(|p| p.z_order).collect::<Vec<_>>(),
            [2, 4],
            "{target}"
        );
        for picture in found {
            let settings = picture
                .placement
                .as_ref()
                .unwrap()
                .picture_settings
                .unwrap();
            assert!(
                settings.allow_overlap && !settings.flow_with_text,
                "{target}"
            );
        }
    }
}

/// One box over three others is one problem, and an overlong list is refused before the boxes are
/// compared.
#[test]
fn the_report_stays_short_on_a_long_list() {
    let dir = workspace("long");
    let stacked = |count: usize| {
        let boxes = (0..count).map(|index| {
            image(
                &format!("v{index}"),
                placement("paper", "behind_text", 20.0, 20.0),
            )
        });
        spec(boxes.collect())
    };
    let message = refused(
        &dir,
        &stacked(4),
        "visual_overlap",
        "$.visuals[3].placement",
    );
    assert_eq!(message.matches("visual_overlap").count(), 3, "{message}");
    // The largest list that `MAX_VISUALS` lets through still names each box once.
    let message = refused(
        &dir,
        &stacked(1000),
        "visual_overlap",
        "$.visuals[999].placement",
    );
    assert_eq!(message.matches("visual_overlap").count(), 999);
    let message = refused(&dir, &stacked(1001), "limit_exceeded", "$.visuals");
    assert!(!message.contains("visual_overlap"), "{message}");
}

/// The preview paints the pictures of a paragraph in document order, so the spec order must not
/// decide which one is on top.
#[test]
fn the_picture_with_the_higher_order_is_on_top_in_the_preview() {
    let dir = workspace("stack");
    let visual = |id: &str, x: f64, order: u32| {
        let mut floating = placement("paper", "in_front_of_text", x, 100.0);
        floating["allow_overlap"] = json!(true);
        floating["z_order"] = json!(order);
        image(id, floating)
    };
    let sorted = [
        visual("a", 20.0, 0),
        visual("b", 30.0, 3),
        visual("c", 40.0, 7),
    ];
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let spec = spec(order.map(|index| sorted[index].clone()).to_vec());
        for target in FORMATS {
            let left: Vec<_> = drawn(composed(&dir, &spec, target))
                .iter()
                .map(|[x, ..]| (f64::from(*x) / 72.0 * 25.4).round())
                .collect();
            assert_eq!(left, [20.0, 30.0, 40.0], "{order:?} {target}");
        }
    }
}

/// `ahwp render` moves a paper or page picture into the text flow when a laid object follows it in
/// the same paragraph, and the overlap with an object anchored to the paragraph is not known
/// before layout.
#[test]
fn a_paper_or_page_visual_does_not_share_its_paragraph_with_a_laid_object() {
    let dir = workspace("companions");
    let table = json!({"type": "table", "columns": [{"width_mm": 40}], "rows": [
        {"cells": [{"blocks": [text("cell")]}]}
    ]});
    for (anchor, wrap) in [("paper", "behind_text"), ("page", "in_front_of_text")] {
        let floating = image("floating", placement(anchor, wrap, 100.0, 200.0));
        let companions = [
            image("inline", json!("inline")),
            image("square", placement("paragraph", "square", 0.0, 0.0)),
            image("band", placement("paragraph", "top_and_bottom", 0.0, 0.0)),
        ];
        for companion in companions {
            for (index, visuals) in [
                (0, vec![floating.clone(), companion.clone()]),
                (1, vec![companion.clone(), floating.clone()]),
            ] {
                let message = refused(
                    &dir,
                    &spec(visuals),
                    "unsupported_placement",
                    &format!("$.visuals[{index}].placement.anchor"),
                );
                assert!(message.contains("Name another paragraph"), "{message}");
            }
            // At its own paragraph the companion is accepted, and the picture keeps its place.
            let mut other = companion.clone();
            other["location"]["paragraph"] = json!(2);
            for target in FORMATS {
                let spec = spec(vec![floating.clone(), other.clone()]);
                let boxes = drawn(composed(&dir, &spec, target));
                let alone = drawn(composed(&dir, &self::spec(vec![floating.clone()]), target));
                assert_eq!(boxes.len(), 2, "{anchor} {target}");
                assert!(boxes.contains(&alone[0]), "{anchor} {target}: {boxes:?}");
            }
        }
        let mut with_table = spec(vec![floating.clone()]);
        with_table["document"]["sections"][0]["blocks"][1] = table.clone();
        let mut at_table = with_table.clone();
        at_table["visuals"][0]["location"]["paragraph"] = json!(2);
        refused(
            &dir,
            &at_table,
            "unsupported_placement",
            "$.visuals[0].placement.anchor",
        );
        for target in FORMATS {
            composed(&dir, &with_table, target);
        }
    }
    // Two visuals that both follow the text stay allowed.
    let square = image("square", placement("paragraph", "square", 0.0, 0.0));
    for target in FORMATS {
        let spec = spec(vec![square.clone(), image("inline", json!("inline"))]);
        assert_eq!(pictures(&composed(&dir, &spec, target)).len(), 2);
    }
}

/// The preview has no anchor past a column break, so the section takes no floating visual there.
#[test]
fn a_floating_picture_after_a_column_break_is_refused() {
    let dir = workspace("column-break");
    let broken = |kind: &str, paragraph: usize| {
        let mut picture = image("photo", placement("paper", "behind_text", 0.0, 0.0));
        picture["location"]["paragraph"] = json!(paragraph);
        let mut spec = spec(vec![picture]);
        spec["document"]["sections"][0]["blocks"] = json!([
            text("Before"), text("Title"), {"type": "break", "kind": kind}, text("After")
        ]);
        spec
    };
    for paragraph in [3, 4] {
        let spec = broken("column", paragraph);
        let path = "$.visuals[0].placement";
        let message = refused(&dir, &spec, "unsupported_placement", path);
        assert!(message.contains("use a page break"), "{message}");
    }
    // The first paragraph of the right column (there the break sits on the paragraph itself): a
    // page break leaves the section as it is.
    let mut columns = broken("column", 3);
    columns["document"]["sections"][0]["columns"] = json!({"count": 2, "gap_mm": 8});
    let path = "$.visuals[0].placement";
    let message = refused(&dir, &columns, "unsupported_placement", path);
    assert!(message.contains("inline visual"), "{message}");
    assert!(message.contains("single-column section"), "{message}");
    assert!(!message.contains("page break"), "{message}");
    for target in FORMATS {
        composed(&dir, &broken("column", 2), target);
        composed(&dir, &broken("page", 4), target);
    }
}

#[test]
fn an_order_past_the_largest_one_names_the_field_and_the_maximum() {
    let dir = workspace("order-range");
    for order in [2_147_483_648_u64, 4_294_967_296] {
        let mut floating = placement("paper", "behind_text", 0.0, 0.0);
        floating["z_order"] = json!(order);
        let message = refused(
            &dir,
            &spec(vec![image("photo", floating)]),
            "invalid_placement",
            "$.visuals[0].placement.z_order",
        );
        assert!(message.contains("2147483647"), "{order}: {message}");
    }
}

/// `toc` drops the empty first paragraph when the body has a listed heading, so a picture there would
/// move the start of the body. The paragraph is reserved whenever the option is on, heading or not.
#[test]
fn a_floating_picture_in_the_paragraph_a_toc_reserves_is_refused() {
    let dir = workspace("toc-first-paragraph");
    let at = |paragraph: usize, toc: bool, listed: bool| {
        let mut picture = image("photo", placement("paper", "behind_text", 0.0, 0.0));
        picture["location"]["paragraph"] = json!(paragraph);
        let mut spec = spec(vec![picture]);
        spec["document"]["styles"] = json!({"개요 2": {"bold": true}});
        let heading = &mut spec["document"]["sections"][0]["blocks"][0];
        *heading = text("Overview");
        if listed {
            heading["style"] = json!("개요 2");
        }
        spec["report_blocks"] = json!({"toc": toc});
        spec
    };
    for listed in [true, false] {
        let message = refused(
            &dir,
            &at(0, true, listed),
            "unsupported_placement",
            "$.visuals[0].placement",
        );
        assert!(
            message.contains("reserves the empty paragraph"),
            "{message}"
        );
        assert!(message.contains("turn toc off"), "{message}");
    }
    for (paragraph, toc) in [(0, false), (1, true)] {
        let document = composed(&dir, &at(paragraph, toc, true), "out.hwpx");
        assert_eq!(pictures(&document).len(), 1, "{paragraph} {toc}");
    }
}

/// `section_strips` puts a table in place of the heading, and the picture would go with it.
#[test]
fn a_floating_picture_at_a_replaced_heading_is_refused() {
    let dir = workspace("section-strip");
    let at = |paragraph: usize, strips: bool| {
        let mut picture = image("photo", placement("paper", "behind_text", 0.0, 0.0));
        picture["location"]["paragraph"] = json!(paragraph);
        let mut spec = spec(vec![picture]);
        spec["document"]["styles"] = json!({"개요 3": {"bold": true}});
        let heading = &mut spec["document"]["sections"][0]["blocks"][1];
        *heading = text("1. Overview");
        heading["style"] = json!("개요 3");
        spec["report_blocks"] = json!({"section_strips": strips});
        spec
    };
    let message = refused(
        &dir,
        &at(2, true),
        "unsupported_placement",
        "$.visuals[0].placement",
    );
    assert!(message.contains("turn section_strips off"), "{message}");
    for target in FORMATS {
        for (paragraph, strips) in [(2, false), (3, true)] {
            let document = composed(&dir, &at(paragraph, strips), target);
            assert_eq!(
                pictures(&document).len(),
                1,
                "{paragraph} {strips} {target}"
            );
        }
    }
}

/// The picture goes in front of a field, not into its value: a later edit of the value keeps it.
#[test]
fn a_picture_at_a_leading_field_is_not_part_of_its_value() {
    let dir = workspace("field");
    let leading = [
        json!({"type": "field", "name": "entry", "value": "old"}),
        json!({"type": "hyperlink", "text": "old", "url": "https://example.com/"}),
    ];
    for (run, editable) in leading.into_iter().zip([true, false]) {
        for (anchor, wrap, _) in MEASURED {
            let mut spec = spec(vec![image("photo", placement(anchor, wrap, 0.0, 0.0))]);
            spec["document"]["sections"][0]["blocks"][0]["runs"] = json!([run]);
            for target in FORMATS {
                let check = |document: &Document| {
                    let paragraph = &document.sections[0].paragraphs[1];
                    let picture = paragraph
                        .controls
                        .iter()
                        .position(|control| matches!(control, Control::Picture(_)));
                    let field = paragraph.chars.iter().position(|char| {
                        matches!(char, HwpChar::ExtCtrl { code, .. }
                            if *code == hwp_model::ctrl_char::FIELD_START)
                    });
                    assert!(
                        picture.is_some() && picture < field,
                        "{anchor}/{wrap} {target}: picture {picture:?}, field {field:?}"
                    );
                };
                check(&composed(&dir, &spec, target));
                if !editable {
                    continue;
                }
                let edited = format!("edited-{target}");
                let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
                    .current_dir(&*dir)
                    .args(["edit", target, "--set-field", "entry=new", "-o", &edited])
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{target}: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let path = dir.join(&edited);
                let document = if target.ends_with(".hwp") {
                    hwp5::read_document(&path).unwrap().document
                } else {
                    hwpx::read_document(&path).unwrap().document
                };
                check(&document);
                let written = document.sections[0].paragraphs[1].plain_text();
                assert!(
                    written.contains("new") && !written.contains("old"),
                    "{written}"
                );
                fs::remove_file(path).unwrap();
            }
        }
    }
}

/// A text box has no picture to fall back to. A rectangle with text does.
#[test]
fn a_floating_text_box_is_refused_and_a_rectangle_with_text_is_not() {
    let dir = workspace("text-box");
    let mut visual = image("note", placement("paper", "behind_text", 30.0, 40.0));
    visual["content"] = json!({"type": "text_box", "text": "Note"});
    for policy in ["required_native", "prefer_native", "force_visual_fallback"] {
        visual["policy"] = json!({"hwp": policy, "hwpx": policy});
        let message = refused(
            &dir,
            &spec(vec![visual.clone()]),
            "unsupported_placement",
            "$.visuals[0].placement",
        );
        assert!(
            message.contains("rectangle shape with text") && message.contains("prefer_native"),
            "{message}"
        );
    }
    visual["policy"] = json!({"hwp": "prefer_native", "hwpx": "prefer_native"});
    visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF",
        "text": {"blocks": [text("Note")]}});
    for target in FORMATS {
        assert_eq!(
            pictures(&composed(&dir, &spec(vec![visual.clone()]), target)).len(),
            1
        );
    }
}

/// The place and the paper check hold for the stated box. The outline of a shape is drawn around
/// it, so at the paper edge half of the outline is outside.
#[test]
fn an_outline_reaches_outside_the_stated_box() {
    let dir = workspace("bleed");
    let mut visual = image("edge", placement("paper", "behind_text", 0.0, 0.0));
    visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF",
        "border": {"style": "solid", "width_mm": 2.0, "color": "#112233"}});
    visual["policy"] = json!({"hwp": "prefer_native", "hwpx": "prefer_native"});
    for target in FORMATS {
        let document = composed(&dir, &spec(vec![visual.clone()]), target);
        let [picture] = pictures(&document)[..] else {
            panic!("{target}: one picture expected");
        };
        for offset in [picture.horz_offset, picture.vert_offset] {
            assert!(
                (offset + hu(1.0)).abs() <= 76,
                "{target}: {offset} is not half of the outline"
            );
        }
    }
}

/// Only pictures were measured, so a floating shape needs a picture fallback.
#[test]
fn a_floating_shape_is_a_picture_or_is_refused() {
    let dir = workspace("shape");
    let shape = |policy: Value| {
        let mut visual = image("tab", placement("paper", "behind_text", 30.0, 40.0));
        visual["content"] = json!({"type": "shape", "kind": "rect", "fill": "#DDEEFF", "border": {"style": "solid", "width_mm": 1.0, "color": "#112233"}});
        visual["policy"] = policy;
        spec(vec![visual])
    };
    for target in FORMATS {
        let native = compose(&dir, &shape(json!({})), target, false);
        let message = String::from_utf8_lossy(&native.stderr);
        assert_eq!(native.status.code(), Some(1), "{target}");
        assert!(
            message.contains("native_floating_object_unmeasured")
                && message.contains("force_visual_fallback"),
            "{target}: {message}"
        );
        let document = composed(
            &dir,
            &shape(json!({"hwp": "force_visual_fallback", "hwpx": "force_visual_fallback"})),
            target,
        );
        let [picture] = pictures(&document)[..] else {
            panic!("{target}: one picture expected");
        };
        // The outline reaches past the box, so the picture is larger and starts earlier.
        let grown = |size: i32, mm: f64| f64::from(size - hu(mm)) / 2.0;
        for (offset, size, at, length) in [
            (picture.horz_offset, picture.width.0, 30.0, 40.0),
            (picture.vert_offset, picture.height.0, 40.0, 20.0),
        ] {
            assert!(size > hu(length), "{target}: {size}");
            let start = f64::from(hu(at)) - grown(size, length);
            assert!(
                (f64::from(offset) - start).abs() <= 76.0,
                "{target}: {offset} against {start}"
            );
        }
    }
}

#[test]
fn the_schema_accepts_the_placements_the_compiler_takes() {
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
    let dir = workspace("schema");
    let mut located = Vec::new();
    let mut cases = vec![
        ("inline", json!("inline"), true),
        ("unknown word", json!("floating"), false),
    ];
    for (anchor, wrap) in ["paper", "page", "column", "paragraph"]
        .iter()
        .flat_map(|anchor| {
            [
                "behind_text",
                "in_front_of_text",
                "square",
                "top_and_bottom",
            ]
            .map(|wrap| (*anchor, wrap))
        })
    {
        let known = MEASURED.iter().any(|(a, w, _)| (*a, *w) == (anchor, wrap));
        cases.push(("pair", placement(anchor, wrap, 0.0, 0.0), known));
    }
    let base = placement("paragraph", "square", 0.0, 0.0);
    let with = |key: &str, value: Value| {
        let mut changed = base.clone();
        changed[key] = value;
        changed
    };
    cases.extend([
        ("margin", with("outer_margin_mm", json!(3)), true),
        (
            "margin too large",
            with("outer_margin_mm", json!(100.5)),
            false,
        ),
        ("negative margin", with("outer_margin_mm", json!(-1)), false),
        ("order", with("z_order", json!(2.0)), true),
        ("negative order", with("z_order", json!(-1)), false),
        (
            "order too large",
            with("z_order", json!(2_147_483_648_u32)),
            false,
        ),
        (
            "order past 32 bits",
            with("z_order", json!(4_294_967_296_u64)),
            false,
        ),
        (
            "two positions",
            with("horizontal", json!({"align": "left", "offset_mm": 0})),
            false,
        ),
        ("no position", with("vertical", json!({})), false),
        (
            "paragraph top",
            with("vertical", json!({"align": "top"})),
            true,
        ),
        (
            "paragraph bottom",
            with("vertical", json!({"align": "bottom"})),
            false,
        ),
        ("unknown field", with("rotation", json!(0)), false),
        ("null position", with("horizontal", Value::Null), false),
    ]);
    for (name, location) in [
        ("header", json!({"section": 0, "header": {"paragraph": 0}})),
        (
            "footer",
            json!({"section": 0, "footer": {"pages": "default", "paragraph": 0}}),
        ),
    ] {
        for (anchor, wrap, accepted) in [
            ("paper", "behind_text", true),
            ("page", "behind_text", true),
            ("paper", "in_front_of_text", false),
            ("paragraph", "square", false),
        ] {
            located.push((
                name,
                location.clone(),
                placement(anchor, wrap, 30.0, 30.0),
                accepted,
            ));
        }
        located.push((name, location, json!("inline"), false));
    }
    for (name, location) in [
        (
            "unknown pages",
            json!({"section": 0, "header": {"pages": "first", "paragraph": 0}}),
        ),
        ("no paragraph", json!({"section": 0, "header": {}})),
        ("null header", json!({"section": 0, "header": null})),
        (
            "header and paragraph",
            json!({"section": 0, "paragraph": 1, "header": {"paragraph": 0}}),
        ),
        (
            "header and footer",
            json!({"section": 0, "header": {"paragraph": 0}, "footer": {"paragraph": 0}}),
        ),
        ("no target", json!({"section": 0})),
    ] {
        let floating = placement("paper", "behind_text", 30.0, 30.0);
        located.push((name, location, floating, false));
    }
    for (name, location, value, accepted) in located {
        let mut visual = image("photo", value.clone());
        visual["location"] = location;
        let spec = furniture_spec(&["default"], vec![visual]);
        assert_eq!(schema.is_valid(&spec), accepted, "schema: {name} {value}");
        let output = compose(&dir, &spec, "out.hwpx", true);
        assert_eq!(
            output.status.success(),
            accepted,
            "compose: {name} {value} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut old = spec;
        old["version"] = json!("2.0");
        assert!(!schema.is_valid(&old), "2.0 schema: {name}");
    }
    let mut paper_margin = placement("paper", "behind_text", 0.0, 0.0);
    paper_margin["outer_margin_mm"] = json!(1);
    cases.push(("margin on paper", paper_margin, false));
    for (name, value, accepted) in cases {
        let spec = spec(vec![image("photo", value.clone())]);
        assert_eq!(schema.is_valid(&spec), accepted, "schema: {name} {value}");
        let output = compose(&dir, &spec, "out.hwpx", true);
        assert_eq!(
            output.status.success(),
            accepted,
            "compose: {name} {value} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // A text box has no picture fallback, so only its inline form is taken.
    let mut text_box = image("box", Value::Null);
    text_box["content"] = json!({
        "type": "text_box", "text": "text", "fill": "#FFFFFF", "border": "#000000"
    });
    for (value, accepted) in [
        (None, true),
        (Some(json!("inline")), true),
        (Some(placement("paper", "behind_text", 0.0, 0.0)), false),
        (Some(placement("paragraph", "square", 0.0, 0.0)), false),
    ] {
        let mut visual = text_box.clone();
        match &value {
            Some(value) => visual["placement"] = value.clone(),
            None => drop(visual.as_object_mut().unwrap().remove("placement")),
        }
        let spec = spec(vec![visual]);
        assert_eq!(schema.is_valid(&spec), accepted, "schema: {value:?}");
        let output = compose(&dir, &spec, "out.hwpx", true);
        let error = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), accepted, "{value:?} {error}");
    }
    let mut old = spec(vec![image(
        "photo",
        placement("paper", "behind_text", 0.0, 0.0),
    )]);
    old["version"] = json!("2.0");
    assert!(!schema.is_valid(&old));
    refused(
        &dir,
        &old,
        "floating_requires_v2_1",
        "$.visuals[0].placement",
    );
}

/// A tagged YAML placement is the same placement.
#[test]
fn a_tagged_yaml_placement_is_read() {
    let dir = workspace("tagged-yaml");
    let body = spec(vec![image(
        "photo",
        placement("paper", "behind_text", 10.0, 10.0),
    )]);
    let plain = serde_yaml::to_string(&body).unwrap();
    let tagged = plain.replacen("  placement:\n", "  placement: !at\n", 1);
    assert_ne!(tagged, plain);
    fs::write(dir.join("input.yaml"), &tagged).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*dir)
        .args(["compose", "input.yaml", "--report", "-o", "out.hwpx"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The published example composes in both formats, with the tab stacked above the background.
#[test]
fn the_cover_example_keeps_its_places_and_order() {
    let dir = workspace("example");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/document-spec-v2/cover.json");
    let spec: Value = serde_json::from_slice(&fs::read(example).unwrap()).unwrap();
    let mut reversed = spec.clone();
    reversed["visuals"].as_array_mut().unwrap().reverse();
    for (spec, target) in [&spec, &reversed]
        .into_iter()
        .flat_map(|spec| FORMATS.map(|target| (spec, target)))
    {
        let document = composed(&dir, spec, target);
        let found: Vec<_> = pictures(&document)
            .iter()
            .map(|picture| (picture.z_order, picture.horz_offset, picture.vert_offset))
            .collect();
        assert_eq!(found, [(0, 0, 0), (1, hu(198.0), hu(60.0))], "{target}");
    }
}

/// Hangul measures paper and page positions in a header or footer from the header or footer box
/// (gt880-header, gt880-footer), so the spec's positions are stored relative to it, negative ones
/// in the unsigned 32-bit spelling HWPX uses, and the pictures are drawn on both pages before
/// anything of the body.
#[test]
fn a_header_or_footer_picture_is_stored_from_its_box_and_drawn_on_every_page() {
    let dir = workspace("furniture");
    let spec = furniture_spec(
        &["default"],
        vec![
            furniture_image(
                "corner",
                "header",
                "default",
                placement("paper", "behind_text", 0.0, 0.0),
            ),
            furniture_image(
                "edge",
                "header",
                "default",
                placement("page", "behind_text", 130.0, 40.0),
            ),
            furniture_image("foot", "footer", "default", {
                let mut floating = placement("paper", "behind_text", 0.0, 0.0);
                floating["horizontal"] = json!({"align": "right"});
                floating["vertical"] = json!({"align": "bottom"});
                floating
            }),
            image("body", json!("inline")),
        ],
    );
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let stored = |ctrl_id: &[u8; 4]| -> Vec<(i32, i32)> {
            furniture_pictures(&document, 0, ctrl_id)
                .iter()
                .map(|picture| {
                    let placement = picture.placement.as_ref().unwrap();
                    assert_eq!(placement.text_wrap, TextWrap::BehindText, "{target}");
                    (picture.horz_offset, picture.vert_offset)
                })
                .collect()
        };
        // The header box starts at (20, 25) mm, the body at (20, 35), the footer box at (20, 272).
        for (found, expected) in [
            (stored(b"head"), vec![(-20.0, -25.0), (130.0, 50.0)]),
            (stored(b"foot"), vec![(150.0, 5.0)]),
        ] {
            assert!(
                found.len() == expected.len()
                    && found
                        .iter()
                        .zip(&expected)
                        .all(|(a, b)| { (a.0 - hu(b.0)).abs() <= 2 && (a.1 - hu(b.1)).abs() <= 2 }),
                "{target}: {found:?}, expected {expected:?} mm"
            );
        }
        let pages = drawn_pages(document);
        assert_eq!(pages.len(), 2, "{target}");
        let furniture = [(0.0, 0.0), (150.0, 75.0), (170.0, 277.0)];
        assert_places(&pages[0][..3], &furniture, target);
        assert_eq!(pages[0].len(), 4, "{target}: the body picture comes last");
        assert_places(&pages[1], &furniture, target);
    }
    let file = fs::File::open(dir.join("out.hwpx")).unwrap();
    let section = std::io::read_to_string(
        zip::ZipArchive::new(file)
            .unwrap()
            .by_name("Contents/section0.xml")
            .unwrap(),
    )
    .unwrap();
    let unsigned = u32::from_ne_bytes(hu(-20.0).to_ne_bytes());
    assert!(section.contains(&format!("horzOffset=\"{unsigned}\"")));
    assert!(!section.contains("Offset=\"-"), "Hangul reads -n as 0");
}

/// The columns of a section do not reach its header and footer: they keep the width of the body.
#[test]
fn a_section_with_several_columns_takes_header_and_footer_pictures() {
    let dir = workspace("furniture-columns");
    let mut spec = furniture_spec(
        &["default"],
        vec![
            furniture_image(
                "edge",
                "header",
                "default",
                placement("page", "behind_text", 130.0, 40.0),
            ),
            furniture_image(
                "foot",
                "footer",
                "default",
                placement("paper", "behind_text", 170.0, 277.0),
            ),
        ],
    );
    spec["document"]["sections"][0]["columns"] = json!({"count": 2, "gap_mm": 8});
    for target in FORMATS {
        let pages = drawn_pages(composed(&dir, &spec, target));
        assert_eq!(pages.len(), 2, "{target}");
        for page in &pages {
            assert_places(page, &[(150.0, 75.0), (170.0, 277.0)], target);
        }
    }
}

/// The files Hangul saved: three pictures in a header and in a footer, at offsets from its box.
/// The page has margins 15 + 8 (gutter), 25, 12, 10 mm and an 18 mm header and 22 mm footer, so the
/// boxes start at (23, 12) and (23, 265) mm.
#[test]
fn a_hangul_saved_header_and_footer_is_drawn_from_its_box() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let word = |picture: &Picture| u32::from_le_bytes(picture.common_data[..4].try_into().unwrap());
    for (name, ctrl_id, expected) in [
        (
            "header",
            b"head",
            [(23.0, 12.0), (73.0, 12.0), (10.0, 72.0)],
        ),
        (
            "footer",
            b"foot",
            [(23.0, 265.0), (73.0, 265.0), (10.0, 205.0)],
        ),
    ] {
        let native = root.join(format!("hwp5/gt880-{name}.hwp"));
        let package = root.join(format!("hwpx/gt880-{name}.hwpx"));
        if fixture_skip::fixture_missing(&native) || fixture_skip::fixture_missing(&package) {
            continue;
        }
        let native = hwp5::read_document(&native).unwrap().document;
        let words: Vec<u32> = furniture_pictures(&native, 0, ctrl_id)
            .into_iter()
            .map(word)
            .collect();
        assert_eq!(words, [0x044a_2000, 0x046a_2000, 0x044a_2108], "{name}");
        let package = hwpx::read_document(&package).unwrap().document;
        for (format, document) in [("hwp", native), ("hwpx", package)] {
            for (page, drawn) in drawn_pages(document).iter().enumerate() {
                assert_places(drawn, &expected, &format!("{name}.{format} page {page}"));
            }
        }
    }
}

/// A header for odd pages and one for even pages carry their own pictures.
#[test]
fn odd_and_even_headers_show_their_own_pictures() {
    let dir = workspace("odd-even");
    let spec = furniture_spec(
        &["odd", "even"],
        vec![
            furniture_image(
                "odd",
                "header",
                "odd",
                placement("paper", "behind_text", 160.0, 60.0),
            ),
            // The same place on the other pages is no overlap.
            furniture_image(
                "even",
                "header",
                "even",
                placement("paper", "behind_text", 150.0, 60.0),
            ),
        ],
    );
    for target in FORMATS {
        let pages = drawn_pages(composed(&dir, &spec, target));
        assert_eq!(pages.len(), 2, "{target}");
        assert_places(&pages[0], &[(160.0, 60.0)], target);
        assert_places(&pages[1], &[(150.0, 60.0)], target);
    }
}

#[test]
fn an_unsupported_header_or_footer_visual_says_what_is_supported() {
    let dir = workspace("furniture-refused");
    let behind = || placement("paper", "behind_text", 30.0, 30.0);
    for field in ["header", "footer"] {
        let one = |visual: Value| furniture_spec(&["default"], vec![visual]);
        for floating in [
            placement("paper", "in_front_of_text", 30.0, 30.0),
            placement("paragraph", "square", 0.0, 0.0),
        ] {
            let message = refused(
                &dir,
                &one(furniture_image("photo", field, "default", floating)),
                "unsupported_placement",
                "$.visuals[0].placement",
            );
            assert!(
                message.contains("paper or page with behind_text"),
                "{message}"
            );
        }
        let inline = furniture_image("photo", field, "default", json!("inline"));
        let mut omitted = inline.clone();
        omitted.as_object_mut().unwrap().remove("placement");
        for visual in [inline, omitted] {
            let message = refused(
                &dir,
                &one(visual),
                "unsupported_placement",
                "$.visuals[0].placement",
            );
            assert!(
                message.contains("paper or page with behind_text"),
                "{message}"
            );
        }
        let message = refused(
            &dir,
            &one(furniture_image("photo", field, "even", behind())),
            "invalid_location",
            &format!("$.visuals[0].location.{field}"),
        );
        assert!(message.contains(&format!("Add {field}.even")), "{message}");
        let mut outside = furniture_image("photo", field, "default", behind());
        outside["location"][field]["paragraph"] = json!(1);
        let mut outside = one(outside);
        let index_refusal = |spec: &Value| {
            refused(
                &dir,
                spec,
                "invalid_location",
                &format!("$.visuals[0].location.{field}.paragraph"),
            )
        };
        let message = index_refusal(&outside);
        assert!(message.contains("count from 0. Use 0, or"), "{message}");
        assert!(
            message.contains(&format!("add a paragraph to {field}.default")),
            "{message}"
        );
        let added = text("Second");
        outside["document"]["sections"][0][field]["default"]
            .as_array_mut()
            .unwrap()
            .push(added);
        outside["visuals"][0]["location"][field]["paragraph"] = json!(2);
        let message = index_refusal(&outside);
        assert!(message.contains("Use 0 to 1, or"), "{message}");
        // The last two are past the range of a stored length: refused, not a panic.
        for (anchor, x) in [("paper", 180.0), ("paper", 1e12), ("page", -1e12)] {
            let off_paper = placement(anchor, "behind_text", x, 30.0);
            refused(
                &dir,
                &one(furniture_image("photo", field, "default", off_paper)),
                "layout_overflow",
                "$.visuals[0].placement.horizontal",
            );
        }
        let mut margin = behind();
        margin["outer_margin_mm"] = json!(3.0);
        let message = refused(
            &dir,
            &one(furniture_image("photo", field, "default", margin)),
            "unsupported_placement",
            "$.visuals[0].placement.outer_margin_mm",
        );
        assert!(message.contains("Remove outer_margin_mm"), "{message}");
        assert!(!message.contains("square"), "{message}");
        let mut note = furniture_image("note", field, "default", behind());
        note["content"] = json!({"type": "text_box", "text": "Note"});
        note["policy"] = json!({"hwp": "prefer_native", "hwpx": "prefer_native"});
        refused(
            &dir,
            &one(note),
            "unsupported_placement",
            "$.visuals[0].placement",
        );
        let mut old = one(furniture_image("photo", field, "default", behind()));
        old["version"] = json!("2.0");
        refused(
            &dir,
            &old,
            "header_footer_location_requires_v2_1",
            &format!("$.visuals[0].location.{field}"),
        );
    }
}

/// Pictures of a header, a footer and the body meet on a page as soon as the header or footer is
/// shown on every page.
#[test]
fn a_header_picture_overlaps_what_shares_its_page() {
    let dir = workspace("furniture-overlap");
    let at = |order: i32, consent: bool| {
        let mut floating = placement("paper", "behind_text", 30.0, 60.0);
        floating["z_order"] = json!(order);
        floating["allow_overlap"] = json!(consent);
        floating
    };
    let path = "$.visuals[1].placement";
    let header = |order, consent| furniture_image("head", "header", "default", at(order, consent));
    let footer = |order, consent| furniture_image("foot", "footer", "default", at(order, consent));
    let pair = |first, second| furniture_spec(&["default"], vec![first, second]);
    refused(
        &dir,
        &pair(header(0, false), footer(1, false)),
        "visual_overlap",
        path,
    );
    refused(
        &dir,
        &pair(
            header(1, true),
            furniture_image("again", "header", "default", at(1, true)),
        ),
        "ambiguous_z_order",
        path,
    );
    refused(
        &dir,
        &pair(image("body", at(0, false)), header(1, false)),
        "visual_overlap",
        path,
    );
    for target in FORMATS {
        // Body, header and footer have a fixed order, so an equal `z_order` is no ambiguity.
        composed(&dir, &pair(header(1, true), footer(1, true)), target);
        let both = pair(image("body", at(1, true)), header(1, true));
        let document = composed(&dir, &both, target);
        assert_eq!(pictures(&document).len(), 1, "{target}");
        assert_eq!(furniture_pictures(&document, 0, b"head").len(), 1);
    }
}

/// The default header is shown on the pages without a header of their own, so its picture meets
/// only what is on those pages.
#[test]
fn a_header_picture_overlaps_nothing_on_the_pages_of_another_variant() {
    let dir = workspace("furniture-variants");
    let at = || placement("paper", "behind_text", 30.0, 60.0);
    let on = |id: &str, field: &str, pages: &str| furniture_image(id, field, pages, at());
    let path = "$.visuals[1].placement";
    let only_odd = |first, second| {
        let mut spec = furniture_spec(&["default"], vec![first, second]);
        spec["document"]["sections"][0]["header"]["odd"] = json!([text("Odd head")]);
        spec
    };
    let only_odd_in_both = |first, second| furniture_spec(&["default", "odd"], vec![first, second]);
    for target in FORMATS {
        // Both parities have their own header: the default one is on no page.
        let hidden = furniture_spec(
            &["default", "odd", "even"],
            vec![on("all", "header", "default"), on("odd", "header", "odd")],
        );
        let document = composed(&dir, &hidden, target);
        assert_eq!(furniture_pictures(&document, 0, b"head").len(), 2);
        // The default header is on the even pages alone.
        composed(
            &dir,
            &only_odd_in_both(on("all", "header", "default"), on("odd", "header", "odd")),
            target,
        );
        composed(
            &dir,
            &only_odd_in_both(on("all", "header", "default"), on("odd", "footer", "odd")),
            target,
        );
        // Whether the body picture is on such a page is not known before layout.
        composed(
            &dir,
            &only_odd(image("body", at()), on("all", "header", "default")),
            target,
        );
    }
    // The odd header does not take the default footer off the odd pages.
    refused(
        &dir,
        &only_odd(on("odd", "header", "odd"), on("all", "footer", "default")),
        "visual_overlap",
        path,
    );
    // Both defaults are left on the even pages.
    refused(
        &dir,
        &only_odd_in_both(
            on("all", "header", "default"),
            on("foot", "footer", "default"),
        ),
        "visual_overlap",
        path,
    );
}

/// A header or footer draws its pictures apart from its text, so the rule for a body paragraph with
/// a laid object does not apply there: the picture stays where it is without that object. An object
/// of the body paragraph that holds the header does not count either.
#[test]
fn a_header_or_footer_picture_may_share_its_paragraph_with_a_laid_object() {
    let dir = workspace("furniture-companions");
    let table = json!({"type": "table", "columns": [{"width_mm": 40}], "rows": [
        {"cells": [{"blocks": [text("cell")]}]}
    ]});
    let logo = json!({"type": "image", "path": "photo.png", "width_mm": 10, "height_mm": 5});
    for field in ["header", "footer"] {
        let visual = furniture_image(
            "tab",
            field,
            "default",
            placement("paper", "behind_text", 100.0, 200.0),
        );
        for companion in [&table, &logo] {
            let alone = furniture_spec(&["default"], vec![visual.clone()]);
            let mut shared = alone.clone();
            shared["document"]["sections"][0][field]["default"] =
                json!([companion, text("Running text")]);
            for target in FORMATS {
                let alone = drawn(composed(&dir, &alone, target));
                let boxes = drawn(composed(&dir, &shared, target));
                assert!(boxes.contains(&alone[0]), "{field} {target}: {boxes:?}");
            }
        }
        for body in [
            image("inline", json!("inline")),
            image("square", placement("paragraph", "square", 0.0, 0.0)),
        ] {
            for paragraph in [0, 1] {
                let mut body = body.clone();
                body["location"]["paragraph"] = json!(paragraph);
                let spec = furniture_spec(&["default"], vec![visual.clone(), body]);
                for target in FORMATS {
                    composed(&dir, &spec, target);
                }
            }
        }
    }
}

/// A header or footer paragraph that holds only its pictures is as tall as the blank paragraph
/// they were placed in, on both the measured and the unmeasured page setups, with and without
/// stored lines.
#[test]
fn a_header_or_footer_picture_leaves_the_height_of_its_blank_paragraph() {
    let dir = workspace("furniture-blank");
    let blank = |size: f32| json!({"type": "paragraph", "runs": [{"type": "text", "text": "", "font_size_pt": size}]});
    let logo = json!({"type": "image", "path": "photo.png", "width_mm": 10, "height_mm": 5});
    for orientation in ["portrait", "landscape"] {
        for field in ["header", "footer"] {
            let shown = |size: f32, tab: bool, target: &str| {
                let visual = furniture_image(
                    "tab",
                    field,
                    "default",
                    placement("paper", "behind_text", 100.0, 100.0),
                );
                let mut spec =
                    furniture_spec(&["default"], if tab { vec![visual] } else { vec![] });
                let section = &mut spec["document"]["sections"][0];
                if orientation == "landscape" {
                    section["page"]["width_mm"] = json!(297);
                    section["page"]["height_mm"] = json!(210);
                }
                section["page"]["orientation"] = json!(orientation);
                section[field]["default"] = json!([blank(size), logo]);
                let document = composed(&dir, &spec, target);
                let logo = |boxes: Vec<[f32; 4]>| {
                    assert_eq!(boxes.len(), 1 + usize::from(tab), "{boxes:?}");
                    *boxes.last().unwrap()
                };
                (logo(drawn_as_stored(&document)), logo(drawn(document)))
            };
            for target in FORMATS {
                let context = format!("{orientation} {field} {target}");
                let without = shown(30.0, false, target);
                assert_ne!(without, shown(10.0, false, target), "{context}");
                assert_eq!(shown(30.0, true, target), without, "{context}");
            }
        }
    }
}

/// Hangul 12.30.0 paints the body's behind-text pictures first, then the header's, then the
/// footer's, whatever their `z_order`; within one of them the higher `z_order` is on top (#880).
#[test]
fn header_and_footer_pictures_paint_above_the_body_background() {
    let dir = workspace("furniture-order");
    let at = |x: f64, order: i32| {
        let mut floating = placement("paper", "behind_text", x, 60.0);
        floating["z_order"] = json!(order);
        floating["allow_overlap"] = json!(true);
        floating
    };
    let mut body = image("body", at(50.0, 9));
    body["location"] = json!({"section": 0, "paragraph": 0});
    let spec = furniture_spec(
        &["default"],
        vec![
            furniture_image("foot", "footer", "default", at(30.0, 0)),
            furniture_image("head-top", "header", "default", at(35.0, 7)),
            furniture_image("head", "header", "default", at(40.0, 5)),
            body,
        ],
    );
    let order = |page: &[[f32; 4]]| -> Vec<i32> {
        page.iter()
            .map(|[x, ..]| (x * 25.4 / 72.0).round() as i32)
            .collect()
    };
    for target in FORMATS {
        let pages = drawn_pages(composed(&dir, &spec, target));
        assert_eq!(order(&pages[0]), [50, 40, 35, 30], "{target}: first page");
        assert_eq!(order(&pages[1]), [40, 35, 30], "{target}: no body picture");
    }
}

/// Hangul paints the shading of a paragraph above a header or footer picture that crosses it, and
/// above a body picture behind the text, which is below those two (#992).
#[test]
fn paragraph_shading_paints_above_header_footer_and_body_pictures() {
    const SHADE: u32 = 0x0012_3456;
    let dir = workspace("furniture-shading");
    let mut body = image("body", placement("paper", "behind_text", 100.0, 30.0));
    body["location"] = json!({"section": 0, "paragraph": 0});
    let spec = furniture_spec(
        &["default"],
        vec![
            furniture_image(
                "head",
                "header",
                "default",
                placement("paper", "behind_text", 40.0, 30.0),
            ),
            furniture_image(
                "foot",
                "footer",
                "default",
                placement("paper", "behind_text", 40.0, 200.0),
            ),
            body,
        ],
    );
    for target in FORMATS {
        let mut document = composed(&dir, &spec, target);
        document.header.border_fills.push(hwp_model::BorderFill {
            bg_color: Some(SHADE),
            ..Default::default()
        });
        let fill = document.header.border_fills.len() as u16;
        for paragraph in &mut document.sections[0].paragraphs {
            let mut shape = document.header.para_shapes[paragraph.para_shape.0 as usize].clone();
            shape.border_fill_id = fill;
            document.header.para_shapes.push(shape);
            paragraph.para_shape =
                hwp_model::ParaShapeId(document.header.para_shapes.len() as u16 - 1);
        }
        let list = laid_out(document);
        let mm = |pt: f32| (pt * 25.4 / 72.0).round() as i32;
        // The box of each picture as (x, y) in mm: the body's, the header's, then the footer's.
        let at: Vec<Vec<(i32, i32)>> = picture_boxes(&list)
            .iter()
            .map(|page| page.iter().map(|[x, y, ..]| (mm(*x), mm(*y))).collect())
            .collect();
        assert_eq!(
            at,
            [
                vec![(100, 30), (40, 30), (40, 200)],
                vec![(40, 30), (40, 200)]
            ],
            "{target}"
        );
        for page in &list.pages {
            let last_picture = page
                .items
                .iter()
                .rposition(|item| matches!(item, Item::Image { .. }));
            let first_shade = page
                .items
                .iter()
                .position(|item| matches!(item, Item::Rect { fill, .. } if *fill == SHADE));
            assert!(
                last_picture.is_some() && last_picture < first_shade,
                "{target}: picture {last_picture:?}, shading {first_shade:?}"
            );
        }
    }
}

/// The published example: a background on the cover only, and a tab for each chapter that shows on
/// the chapter's pages, however many there are, and nowhere else. Moving one chapter's tab leaves
/// the cover and the other chapter alone.
#[test]
fn the_chapter_example_keeps_each_tab_to_its_chapter() {
    let dir = workspace("chapters");
    let example = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/document-spec-v2/chapter-tabs.json");
    let spec: Value = serde_json::from_slice(&fs::read(example).unwrap()).unwrap();
    // An existing paragraph grows past the end of its page: 60 lines, where a page holds about 40.
    // The lines need a face to have a height, and the synthetic one draws "A".
    let family = "HWP Layout Fixture";
    let face = dir.join("fixture.ttf");
    fs::write(&face, font::weight_font(family, 400)).unwrap();
    let mut longer = spec.clone();
    longer["document"]["styles"]["longer"] = json!({"font_family": family, "font_size_pt": 10});
    let paragraph = &mut longer["document"]["sections"][1]["blocks"][1];
    paragraph["style"] = json!("longer");
    let runs = paragraph["runs"].as_array_mut().unwrap();
    for _ in 0..60 {
        runs.extend([
            json!({"type": "line_break"}),
            json!({"type": "text", "text": "A"}),
        ]);
    }
    let mut rebound = spec.clone();
    assert_eq!(rebound["visuals"][2]["location"]["section"], 2);
    rebound["visuals"][2]["placement"]["vertical"] = json!({"offset_mm": 140});
    let (cover, first, second) = ((0.0, 0.0), (198.0, 60.0), (198.0, 100.0));
    for target in FORMATS {
        let document = composed(&dir, &spec, target);
        let controls = |section: usize, ctrl_id: &[u8; 4]| -> Vec<Vec<u8>> {
            document.sections[section]
                .paragraphs
                .iter()
                .flat_map(|paragraph| &paragraph.controls)
                .filter_map(|control| match control {
                    Control::Generic(generic) if generic.ctrl_id == *ctrl_id => {
                        Some(generic.data.clone())
                    }
                    _ => None,
                })
                .collect()
        };
        for ctrl_id in [b"head", b"foot", b"pgnp", b"nwno"] {
            assert!(controls(0, ctrl_id).is_empty(), "{target}: cover furniture");
        }
        assert_eq!(controls(1, b"pgnp").len(), 1, "{target}");
        let restart = &controls(1, b"nwno")[0];
        assert_eq!(restart[4..6], [1, 0], "{target}: the body starts at page 1");
        for (section, expected) in [(1, first), (2, second)] {
            assert_eq!(
                furniture_pictures(&document, section, b"head").len(),
                1,
                "{target}: {expected:?}"
            );
        }
        for (document, expected) in [
            (document, vec![cover, first, first, second]),
            (
                composed(&dir, &longer, target),
                vec![cover, first, first, first, second],
            ),
            (
                composed(&dir, &rebound, target),
                vec![cover, first, first, (198.0, 140.0)],
            ),
        ] {
            // As each format stores it: composed HWPX holds no lines, and `ahwp render` adds none.
            let mut fonts = hwp_render::FontStore::new_isolated();
            fonts.load_file(&face).unwrap();
            let pages = picture_boxes(&laid_out_with(&document, fonts));
            assert_eq!(pages.len(), expected.len(), "{target}");
            for (page, expected) in pages.iter().zip(expected) {
                assert_places(page, &[expected], target);
            }
        }
    }
}

#[test]
fn a_later_section_restart_keeps_the_first_page_number_of_the_document() {
    let dir = workspace("later-restart");
    let number =
        |start: u32| json!({"position": "bottom_center", "format": "decimal", "start": start});
    let section = |start: Option<u32>| {
        let mut section = json!({"blocks": [text("body")]});
        if let Some(start) = start {
            section["page_number"] = number(start);
        }
        section
    };
    for (first, second, expected) in [
        (None, Some(8), 1),
        (Some(4), Some(8), 4),
        (Some(4), None, 4),
    ] {
        for target in FORMATS {
            let mut spec = spec(vec![]);
            spec["document"]["sections"] = json!([section(first), section(second)]);
            let document = composed(&dir, &spec, target);
            assert_eq!(
                document.header.properties.start_numbers[0], expected,
                "{target}: first section {first:?}, second section {second:?}"
            );
        }
    }
}
