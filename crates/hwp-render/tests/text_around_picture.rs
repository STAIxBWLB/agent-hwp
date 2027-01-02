//! Body text around a floating picture anchored to its paragraph (#989).
//!
//! Hangul keeps a line whose box overlaps a SQUARE picture beside it, and moves a line that
//! overlaps a TOP_AND_BOTTOM picture to its bottom edge. The expected line positions are the ones
//! Hangul saved, in HWPUNIT: `gt880-paragraph-square.hwpx` and `gt880-paragraph-top_and_bottom.hwpx`
//! (an 18000 x 9000 picture at the paragraph's corner, 300 between paragraphs) and the resaved
//! probe `issue-633-round4/wrap2` (a 5670 x 5670 picture 3000 below its paragraph's top, 300
//! before and 150 after each paragraph). Those files stay local.
//!
//! The only face loaded has one letter, so no line break depends on a host font.

use hwp_model::{
    BinRef, BinStream, BorderFill, BorderFillId, CharShapeId, Control, Document, GenericControl,
    GsoPlacement, HwpChar, HwpUnit, LineSeg, ParaShapeId, Paragraph, Picture, TabDef, TabItem,
    TextWrap,
    control::{ShapeGeom, ShapeKind},
};
use hwp_render::display::Item;
use hwp_render::{FontStore, RenderIssueAccumulator};

#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

/// The body width of the genuine files.
const WIDTH: i32 = 42520;
const LINE: i32 = 1600;

/// Space before and after a paragraph, as the two kinds of genuine files have it.
const CORNER: (i32, i32) = (0, 300);
const PROBE: (i32, i32) = (300, 150);

/// One body line: page, distance of its top from the body top, first letter's distance from the
/// body's left edge and last letter's end, in HWPUNIT.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Line {
    page: usize,
    top: i32,
    start: i32,
    end: i32,
}

struct Drawn {
    lines: Vec<Line>,
    /// Page, left, top, right and bottom of each picture from the body's corner.
    pictures: Vec<(usize, i32, i32, i32, i32)>,
    /// Item indexes: each picture and each filled rectangle.
    picture_items: Vec<usize>,
    fill_items: Vec<usize>,
}

/// A cacheless document with one paragraph per entry of `words`, each of that many four-letter
/// words. Sixteen words fill a line of the body; beside an 18000 wide picture a line holds nine words
/// and a letter, since a line may break inside a word.
fn document(words: &[usize], (before, after): (i32, i32)) -> Document {
    let text: Vec<String> = words.iter().map(|_| "AAAA\n".to_string()).collect();
    let mut doc = hwp_convert::from_markdown(&text.join("\n"));
    doc.bin_streams.push(BinStream {
        name: "picture".to_string(),
        data: vec![0; 16],
    });
    assert_eq!(doc.sections[0].paragraphs.len(), words.len());
    for control in &mut doc.sections[0].paragraphs[0].controls {
        if let Control::SectionDef(section) = control {
            let page = section.page.as_mut().expect("page definition");
            page.margin_right = HwpUnit(page.width.0 - page.margin_left.0 - WIDTH);
        }
    }
    for (index, count) in words.iter().enumerate() {
        let para = &mut doc.sections[0].paragraphs[index];
        para.line_segs.clear();
        para.chars
            .retain(|c| !matches!(c, HwpChar::Text(_) | HwpChar::CharCtrl(_)));
        let text = vec!["AAAA"; *count].join(" ");
        para.chars.extend(text.chars().map(HwpChar::Text));
        let shape = &mut doc.header.para_shapes[para.para_shape.0 as usize];
        // Stored in half HWPUNITs.
        shape.spacing_top = before * 2;
        shape.spacing_bottom = after * 2;
        shape.line_spacing_type = 0;
        shape.line_spacing = 160;
        // Left-aligned, so a line starts and ends where its letters do.
        shape.attr1 = (shape.attr1 & !(0b111 << 2)) | (1 << 2);
    }
    doc
}

/// `size` in HWPUNIT, `at` the horizontal and vertical offsets from the paragraph's corner.
fn picture(wrap: TextWrap, size: (i32, i32), at: (i32, i32)) -> Picture {
    Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: HwpUnit(size.0),
        height: HwpUnit(size.1),
        treat_as_char: false,
        z_order: 0,
        vert_offset: at.1,
        horz_offset: at.0,
        description: None,
        crop: None,
        flip: 0,
        rotation: None,
        brightness: 0,
        contrast: 0,
        effect_flags: 0,
        effects_raw: Vec::new(),
        placement: Some(GsoPlacement {
            vert_rel_to: 2,
            horz_rel_to: 2,
            horz_offset: at.0,
            vert_offset: at.1,
            width: size.0,
            height: size.1,
            text_wrap: wrap,
            ..Default::default()
        }),
        caption: None,
        bin_ref: BinRef::ItemRef("picture".to_string()),
        extras: Vec::new(),
    }
}

/// Anchors `pic` in paragraph `index`, before its text.
fn anchor(doc: &mut Document, index: usize, pic: Picture) {
    let para = &mut doc.sections[0].paragraphs[index];
    let at = para
        .chars
        .iter()
        .position(|c| matches!(c, HwpChar::Text(_)))
        .unwrap_or(para.chars.len());
    para.chars.insert(at, object_char(para));
    para.controls.push(Control::Picture(pic));
}

/// A rectangle in the place of `pic`.
fn rectangle(pic: &Picture) -> Control {
    Control::Generic(GenericControl {
        gso_shapes: vec![ShapeGeom {
            placement: pic.placement.clone(),
            kind: ShapeKind::Rect,
            x: pic.horz_offset,
            y: pic.vert_offset,
            w: pic.width.0,
            h: pic.height.0,
            points: Vec::new(),
            fill: 0x0000_00FF,
            fill_gradient: None,
            border_color: 0xFFFF_FFFF,
            border_width: 0,
            round_ratio: 0,
            border_style: 0,
            arrow_start: 0,
            arrow_end: 0,
            anchored: false,
            description: None,
            image_fill_dropped: false,
            text_margins: None,
            text_vert_align: None,
        }],
        ..generic(*b"rect")
    })
}

fn object_char(para: &Paragraph) -> HwpChar {
    HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::OBJECT,
        ctrl_id: *b"gso ",
        payload: [0; 12].into(),
        ctrl_index: Some(para.controls.len() as u32),
    }
}

/// The one-letter face, and every font of `doc` named after it. The store reads the file when it
/// first needs the face, so keep the path as long as the store.
fn fixture_fonts(doc: &mut Document) -> (FontStore, temp_path::TempPath) {
    let family = "HWP Layout Fixture";
    let file = temp_path::TempPath::new(
        "around-picture",
        &format!("{:?}.ttf", std::thread::current().id()),
    );
    std::fs::write(&file, font::weight_font(family, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    for slot in &mut doc.header.fonts {
        for face in slot {
            face.name = family.into();
        }
    }
    (fonts, file)
}

fn draw(doc: &Document) -> Drawn {
    let mut doc = doc.clone();
    let (mut fonts, _file) = fixture_fonts(&mut doc);
    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    let left = page.margin_left.0;
    let top = page.margin_top.0 + page.margin_header.0;
    let unit = |pt: f32| (pt * 100.0).round() as i32;
    // A saved line keeps its baseline 850 below its top; without one the preview puts it at 1.2
    // of the letter size.
    let saved = doc.sections[0]
        .paragraphs
        .iter()
        .any(|para| !para.line_segs.is_empty());
    let baseline = if saved { 850 } else { 1200 };
    let mut issues = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut fonts, &mut issues);
    let mut out = Drawn {
        lines: Vec::new(),
        pictures: Vec::new(),
        picture_items: Vec::new(),
        fill_items: Vec::new(),
    };
    for (page, p) in list.pages.iter().enumerate() {
        for (index, item) in p.items.iter().enumerate() {
            match item {
                Item::Glyphs { x, y, run } if run.text.contains('A') => {
                    let start = unit(*x) - left;
                    let end = start
                        + run
                            .text
                            .trim_end()
                            .chars()
                            .map(|c| if c == 'A' { 540 } else { 500 })
                            .sum::<i32>();
                    let top = unit(*y) - top - baseline;
                    match out.lines.last_mut() {
                        Some(line) if line.page == page && (line.top - top).abs() < 3 => {
                            line.start = line.start.min(start);
                            line.end = line.end.max(end);
                        }
                        _ => out.lines.push(Line {
                            page,
                            top,
                            start,
                            end,
                        }),
                    }
                }
                Item::Image { x, y, w, h, .. } => {
                    out.pictures.push((
                        page,
                        unit(*x) - left,
                        unit(*y) - top,
                        unit(x + w) - left,
                        unit(y + h) - top,
                    ));
                    out.picture_items.push(index);
                }
                Item::Rect { .. } => out.fill_items.push(index),
                _ => {}
            }
        }
    }
    out
}

fn tops(drawn: &Drawn) -> Vec<i32> {
    drawn.lines.iter().map(|line| line.top).collect()
}

fn starts(drawn: &Drawn) -> Vec<i32> {
    drawn.lines.iter().map(|line| line.start).collect()
}

/// Rounding between points and HWPUNIT is under 3.
fn assert_near(got: &[i32], want: &[i32], what: &str) {
    assert!(
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 3),
        "{what}: got {got:?}, expected {want:?}"
    );
}

fn assert_picture(drawn: &Drawn, want: (usize, i32, i32, i32, i32), what: &str) {
    let [got] = drawn.pictures[..] else {
        panic!("{what}: one picture expected, got {:?}", drawn.pictures);
    };
    assert_eq!(got.0, want.0, "{what}: page");
    assert_near(
        &[got.1, got.2, got.3, got.4],
        &[want.1, want.2, want.3, want.4],
        what,
    );
}

fn generic(ctrl_id: [u8; 4]) -> GenericControl {
    GenericControl {
        ctrl_id,
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

/// Puts a tall equation on the line of the first paragraph, which grows past its saved height and
/// moves everything below it.
fn grow_line(doc: &mut Document, index: usize) {
    let mut equation = generic(*b"eqed");
    equation.equation = Some(Box::new(hwp_model::Equation {
        script: "matrix{Q & Q # Q & Q # Q & Q}".into(),
        inline: true,
        ..hwp_model::Equation::authored()
    }));
    let para = &mut doc.sections[0].paragraphs[index];
    let mut object = object_char(para);
    if let HwpChar::ExtCtrl { ctrl_id, .. } = &mut object {
        *ctrl_id = *b"eqed";
    }
    para.chars.push(object);
    para.controls.push(Control::Generic(equation));
}

/// How far the lines after [`grow_line`] moved: the picture's host is saved at 1600.
fn moved_by(drawn: &Drawn) -> i32 {
    let moved = drawn.lines[1].top - 1600;
    assert!(moved > 600, "the first line did not grow: {moved}");
    moved
}

fn line_seg(v_pos: i32, col_start: i32, seg_width: i32, text_start: u32) -> LineSeg {
    LineSeg {
        text_start,
        v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start,
        seg_width,
        flags: 0x0006_0000,
    }
}

/// The saved lines of `drawn`, with the text starts taken from the letters each line holds.
fn save_lines(doc: &mut Document, lines: &[&[(i32, i32, i32, usize)]]) {
    for (para, lines) in doc.sections[0].paragraphs.iter_mut().zip(lines) {
        // Everything before the text takes eight units a control.
        let lead = 8 * para
            .chars
            .iter()
            .take_while(|c| !matches!(c, HwpChar::Text(_)))
            .count() as u32;
        para.line_segs = lines
            .iter()
            .enumerate()
            .map(|(i, &(v, x, w, word))| {
                let start = if i == 0 { 0 } else { lead + 5 * word as u32 };
                line_seg(v, x, w, start)
            })
            .collect();
    }
}

#[test]
fn lines_beside_a_square_picture_are_narrowed_as_hangul_saves_them() {
    let mut doc = document(&[36, 24, 24], CORNER);
    anchor(
        &mut doc,
        0,
        picture(TextWrap::Square, (18000, 9000), (0, 0)),
    );
    let drawn = draw(&doc);
    assert_picture(&drawn, (0, 0, 0, 18000, 9000), "picture");
    assert_near(
        &tops(&drawn),
        &[0, 1600, 3200, 4800, 6700, 8300, 9900, 11800, 13400],
        "line tops",
    );
    assert_near(
        &starts(&drawn),
        &[18000, 18000, 18000, 18000, 18000, 18000, 0, 0, 0],
        "line starts",
    );
    assert!(
        drawn.lines.iter().all(|l| l.end <= WIDTH),
        "{:?}",
        drawn.lines
    );
}

#[test]
fn lines_start_below_a_top_and_bottom_picture_as_hangul_saves_them() {
    let mut doc = document(&[36, 24, 24], CORNER);
    let pic = picture(TextWrap::TopAndBottom, (18000, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_picture(&drawn, (0, 0, 0, 18000, 9000), "picture");
    assert_near(
        &tops(&drawn),
        &[9000, 10600, 12200, 14100, 15700, 17600, 19200],
        "line tops",
    );
    assert_near(&starts(&drawn), &[0; 7], "line starts");
}

#[test]
fn a_picture_at_the_right_edge_ends_the_lines_beside_it() {
    let mut doc = document(&[36, 24, 24], CORNER);
    let pic = picture(TextWrap::Square, (18000, 9000), (WIDTH - 18000, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_picture(&drawn, (0, 24520, 0, WIDTH, 9000), "picture");
    assert_near(
        &tops(&drawn),
        &[0, 1600, 3200, 4800, 6700, 8300, 9900, 11800, 13400],
        "line tops",
    );
    assert_near(&starts(&drawn), &[0; 9], "line starts");
    for (index, line) in drawn.lines.iter().enumerate() {
        let limit = if index < 6 { 24520 } else { WIDTH };
        assert!(line.end <= limit, "line {index} crosses {limit}: {line:?}");
    }
}

/// The probe's lines: the anchor's own line stays above the picture, and the lines of the next
/// paragraphs whose boxes overlap it (2050, 3650, 5700 and 7300 below the anchor's line) go
/// beside it.
#[test]
fn an_offset_square_picture_narrows_only_the_lines_it_overlaps() {
    let mut doc = document(&[3, 3, 20, 20, 3], PROBE);
    anchor(
        &mut doc,
        1,
        picture(TextWrap::Square, (5670, 5670), (0, 3000)),
    );
    let drawn = draw(&doc);
    let host = drawn.lines[1].top;
    let below: Vec<i32> = tops(&drawn)[1..].iter().map(|top| top - host).collect();
    assert_near(&below, &[0, 2050, 3650, 5700, 7300, 9350], "line tops");
    assert_near(
        &starts(&drawn),
        &[0, 0, 5670, 5670, 5670, 5670, 0],
        "line starts",
    );
    let top = host - 300 + 3000;
    assert_picture(&drawn, (0, 0, top, 5670, top + 5670), "picture");
}

/// The probe's second picture: the next paragraph's first line starts exactly at the picture's
/// bottom edge, without the paragraph's space before.
#[test]
fn an_offset_top_and_bottom_picture_moves_the_first_line_it_overlaps() {
    let mut doc = document(&[3, 3, 20, 3], PROBE);
    let pic = picture(TextWrap::TopAndBottom, (5670, 5670), (2000, 3000));
    anchor(&mut doc, 1, pic);
    let drawn = draw(&doc);
    let host = drawn.lines[1].top;
    let top = host - 300 + 3000;
    assert_picture(&drawn, (0, 2000, top, 7670, top + 5670), "picture");
    let below: Vec<i32> = tops(&drawn)[1..].iter().map(|top| top - host).collect();
    assert_near(&below, &[0, 8370, 9970, 12020], "line tops");
}

/// A picture that ends exactly on the bottom of the body fits there, whatever the rounding of the
/// sum of its offset and its height.
#[test]
fn an_offset_picture_that_ends_on_the_body_bottom_keeps_its_offset() {
    for height in (5003..9000).step_by(101) {
        let mut doc = document(&[3], CORNER);
        let page = doc.sections[0]
            .section_def()
            .and_then(|def| def.page.as_ref());
        let page = page.expect("page definition");
        let margins =
            page.margin_top.0 + page.margin_header.0 + page.margin_bottom.0 + page.margin_footer.0;
        let down = page.height.0 - margins - height;
        let pic = picture(TextWrap::TopAndBottom, (18000, height), (0, down));
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0], "line top");
        let want = (0, 0, down, 18000, down + height);
        assert_picture(&drawn, want, &format!("height {height}"));
    }
}

/// The margins of a picture are room that no text takes. They may reach past the body bottom when the
/// picture itself ends above it.
#[test]
fn a_picture_whose_margin_passes_the_body_bottom_keeps_its_offset() {
    for wrap in [TextWrap::Square, TextWrap::TopAndBottom] {
        for spare in (0..3000).step_by(283) {
            let mut doc = document(&[3], CORNER);
            let down = body_height(&doc) - 5669 - spare;
            let mut pic = picture(wrap, (11339, 5669), (0, down));
            pic.placement.as_mut().expect("placement").out_margins = [1417; 4];
            anchor(&mut doc, 0, pic);
            let drawn = draw(&doc);
            assert_near(&tops(&drawn), &[0], "line top");
            let want = (0, 0, down, 11339, down + 5669);
            assert_picture(&drawn, want, &format!("{wrap:?}, {spare} below it"));
        }
    }
}

#[test]
fn an_empty_paragraph_over_a_top_and_bottom_picture_moves_below_it() {
    let mut doc = document(&[3, 3, 0, 3], PROBE);
    let pic = picture(TextWrap::TopAndBottom, (5670, 5670), (0, 3000));
    anchor(&mut doc, 1, pic);
    let drawn = draw(&doc);
    let host = drawn.lines[1].top;
    let below: Vec<i32> = tops(&drawn)[1..].iter().map(|top| top - host).collect();
    // The preview gives an empty paragraph no space after it.
    assert_near(&below, &[0, 8370 + LINE + 300], "line tops");
}

/// A paragraph with nothing but its picture is as tall as the empty paragraph it was: the next one
/// starts one line of its style further down, beside the picture or below it.
#[test]
fn a_picture_keeps_the_height_of_its_empty_paragraph() {
    let size = (18000, 9000);
    for (font, percent) in [(3600, 200), (500, 160), (2000, 100), (1000, 160)] {
        for spacing in [(0, 0), CORNER, PROBE] {
            let mut doc = document(&[1, 0, 2], spacing);
            let para = &mut doc.sections[0].paragraphs[1];
            let mut shape = doc.header.para_shapes[usize::from(para.para_shape.0)].clone();
            shape.line_spacing = percent;
            para.para_shape = ParaShapeId(doc.header.para_shapes.len() as u16);
            doc.header.para_shapes.push(shape);
            let mut shape = doc.header.char_shapes[0].clone();
            shape.base_size = font;
            para.char_shape_runs = vec![(0, CharShapeId(doc.header.char_shapes.len() as u16))];
            doc.header.char_shapes.push(shape);
            let plain = tops(&draw(&doc));
            for (wrap, offset) in [
                (TextWrap::Square, 0),
                (TextWrap::TopAndBottom, 0),
                (TextWrap::TopAndBottom, 1200),
                (TextWrap::TopAndBottom, 2000),
                (TextWrap::TopAndBottom, 4500),
            ] {
                // The picture starts above the space before its paragraph. A line that ends above
                // it stays there, and the next paragraph moves by itself.
                let down = match wrap {
                    TextWrap::Square => 0,
                    _ if spacing.0 + font <= offset => continue,
                    _ => offset + size.1 - spacing.0,
                };
                let mut doc = doc.clone();
                anchor(&mut doc, 1, picture(wrap, size, (0, offset)));
                let drawn = draw(&doc);
                let what = format!("{wrap:?} {font} {percent}% {spacing:?} {offset}");
                assert_near(&tops(&drawn), &[plain[0], plain[1] + down], &what);
            }
        }
    }
}

#[test]
fn saved_lines_put_a_top_and_bottom_picture_above_its_paragraphs_text() {
    let mut doc = document(&[36, 24, 24], CORNER);
    let pic = picture(TextWrap::TopAndBottom, (18000, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    save_lines(
        &mut doc,
        &[
            &[
                (9000, 0, WIDTH, 0),
                (10600, 0, WIDTH, 17),
                (12200, 0, WIDTH, 34),
            ],
            &[(14100, 0, WIDTH, 0), (15700, 0, WIDTH, 17)],
            &[(17600, 0, WIDTH, 0), (19200, 0, WIDTH, 17)],
        ],
    );
    let drawn = draw(&doc);
    assert_near(
        &tops(&drawn),
        &[9000, 10600, 12200, 14100, 15700, 17600, 19200],
        "line tops",
    );
    assert_picture(&drawn, (0, 0, 0, 18000, 9000), "picture");
}

#[test]
fn saved_lines_put_a_picture_at_its_offsets_from_the_paragraph() {
    for wrap in [TextWrap::Square, TextWrap::TopAndBottom] {
        let what = format!("{wrap:?}");
        let mut doc = document(&[3, 3, 3], PROBE);
        anchor(&mut doc, 1, picture(wrap, (5670, 5670), (2000, 3000)));
        save_lines(
            &mut doc,
            &[
                &[(300, 0, WIDTH, 0)],
                &[(2350, 0, WIDTH, 0)],
                &[(11000, 0, WIDTH, 0)],
            ],
        );
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[300, 2350, 11000], &what);
        assert_picture(&drawn, (0, 2000, 5050, 7670, 10720), &what);
    }
}

/// Hangul saved the lines of the next paragraphs beside the picture, on one or both sides of it, or
/// below it (`issue-633-round4/wrap2`).
#[test]
fn saved_lines_beside_a_picture_stay_beside_it() {
    let mut doc = document(&[3, 36, 3], (0, 0));
    anchor(
        &mut doc,
        0,
        picture(TextWrap::Square, (5670, 5670), (2000, 2000)),
    );
    save_lines(
        &mut doc,
        &[
            &[(0, 0, WIDTH, 0)],
            &[
                (1600, 0, 2000, 0),
                (1600, 7670, 34850, 1),
                (3200, 7670, 34850, 14),
            ],
            &[(8000, 0, WIDTH, 0)],
        ],
    );
    let drawn = draw(&doc);
    // Both parts of the second line are drawn at one height.
    assert_near(&tops(&drawn), &[0, 1600, 3200, 8000], "line tops");
    assert_near(&starts(&drawn), &[0, 0, 7670, 0], "line starts");
    assert!(drawn.lines[1].end > 7670 + 30000, "{}", drawn.lines[1].end);
    assert_picture(&drawn, (0, 2000, 2000, 7670, 7670), "picture");
}

/// A picture is above its saved line only when the gap to the line before shows that it moved the
/// line. Hangul also leaves a line of width 0 at the top of a picture, and a gap too wide for the
/// picture has another cause.
#[test]
fn a_picture_that_moved_no_saved_line_starts_at_its_line() {
    for (what, above, line) in [
        ("no gap", 0, (1600, WIDTH)),
        ("another cause", 0, (30000, WIDTH)),
        ("width 0", 20000, (9000, 0)),
    ] {
        let mut doc = document(&[3, 3], (0, 0));
        let pic = picture(TextWrap::TopAndBottom, (18000, 9000), (0, 0));
        anchor(&mut doc, 1, pic);
        // A line saved above the one before it is on the next page.
        let page = usize::from(above > line.0);
        save_lines(
            &mut doc,
            &[&[(above, 0, WIDTH, 0)], &[(line.0, 0, line.1, 0)]],
        );
        let drawn = draw(&doc);
        assert_eq!(drawn.lines[1].page, page, "{what}: page of the line");
        assert_picture(&drawn, (page, 0, line.0, 18000, line.0 + 9000), what);
    }
}

/// The saved lines of these paragraphs ignore the pictures, which do not fit on one page: the
/// paragraph after them starts the next page although its saved position still rises.
#[test]
fn a_saved_paragraph_after_pictures_that_fill_the_page_is_on_the_next_page() {
    let mut doc = document(&[3, 3, 3], (0, 0));
    let pic = |height, down| picture(TextWrap::TopAndBottom, (18000, height), (0, down));
    // The first picture starts below its own line, so it moves no line of its paragraph.
    anchor(&mut doc, 0, pic(28000, 2500));
    anchor(&mut doc, 1, pic(30000, 0));
    anchor(&mut doc, 1, pic(10000, 0));
    save_lines(
        &mut doc,
        &[
            &[(0, 0, WIDTH, 0)],
            &[(1600, 0, WIDTH, 0)],
            &[(10000, 0, WIDTH, 0)],
        ],
    );
    let drawn = draw(&doc);
    let pages: Vec<usize> = drawn.lines.iter().map(|line| line.page).collect();
    assert_eq!(pages, [0, 0, 1]);
}

/// A page break leaves the picture behind: the paragraph after it starts at the page's corner.
#[test]
fn a_page_break_ends_the_lines_beside_a_picture() {
    let mut doc = document(&[3, 3], CORNER);
    let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    let drawn = draw(&doc);
    let lines: Vec<(usize, i32)> = drawn.lines.iter().map(|l| (l.page, l.top)).collect();
    assert_eq!(lines, [(0, 0), (1, 0)]);
    assert_near(&starts(&drawn), &[18000, 0], "line starts");
}

/// The preview sets the letters of a line lower than Hangul does, so a picture between the two
/// positions of their lower ends still clears the line.
#[test]
fn a_picture_just_below_a_line_box_does_not_cover_its_letters() {
    for (wrap, top, start) in [
        (TextWrap::Square, 0, 18000),
        (TextWrap::TopAndBottom, 1134 + 9000, 0),
    ] {
        let what = format!("{wrap:?}");
        let mut doc = document(&[3], CORNER);
        anchor(&mut doc, 0, picture(wrap, (18000, 9000), (0, 1134)));
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[top], &what);
        assert_near(&starts(&drawn), &[start], &what);
        assert_picture(&drawn, (0, 0, 1134, 18000, 1134 + 9000), &what);
    }
}

/// Saved positions start over on each page, so the lines a paragraph has on the next page are not
/// at the picture.
#[test]
fn saved_lines_of_the_next_page_are_not_beside_the_picture() {
    let mut doc = document(&[3, 20], CORNER);
    let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    save_lines(
        &mut doc,
        &[&[], &[(1900, 18000, 24520, 0), (0, 0, WIDTH, 10)]],
    );
    doc.sections[0].paragraphs[1].line_segs[1].flags |= 1;
    let drawn = draw(&doc);
    // The first paragraph has no saved lines, which puts its baseline 350 lower.
    let lines: Vec<(usize, i32)> = drawn.lines.iter().map(|l| (l.page, l.top)).collect();
    assert_eq!(lines, [(0, 350), (0, 1900), (1, 0)]);
    assert_near(&starts(&drawn), &[18000, 18000, 0], "line starts");
}

/// The first line of a page is measured from the top of the page, not from the paragraph before.
#[test]
fn saved_lines_put_a_picture_at_the_top_of_a_new_page() {
    let mut doc = document(&[3, 3], CORNER);
    let pic = picture(TextWrap::TopAndBottom, (18000, 9000), (0, 0));
    anchor(&mut doc, 1, pic);
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    save_lines(&mut doc, &[&[(0, 0, WIDTH, 0)], &[(9000, 0, WIDTH, 0)]]);
    let drawn = draw(&doc);
    let lines: Vec<(usize, i32)> = drawn.lines.iter().map(|l| (l.page, l.top)).collect();
    assert_eq!(lines, [(0, 0), (1, 9000)]);
    assert_picture(&drawn, (1, 0, 0, 18000, 9000), "picture");
}

/// A picture over or behind the text takes no room, so the paragraph that holds one still runs
/// beside the picture above it.
#[test]
fn a_paragraph_with_a_picture_over_or_behind_it_stays_beside_the_picture() {
    for wrap in [TextWrap::InFrontOfText, TextWrap::BehindText] {
        for drawn_shape in [false, true] {
            let what = format!("{wrap:?}, drawn shape: {drawn_shape}");
            let mut doc = document(&[3, 18], CORNER);
            let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
            anchor(&mut doc, 0, pic);
            let pic = picture(wrap, (5670, 5670), (30000, 0));
            let shape = rectangle(&pic);
            anchor(&mut doc, 1, pic);
            if drawn_shape {
                *doc.sections[0].paragraphs[1].controls.last_mut().unwrap() = shape;
            }
            let drawn = draw(&doc);
            assert_near(&tops(&drawn), &[0, 1900, 3500], &what);
            assert_near(&starts(&drawn), &[18000; 3], &what);
            assert_eq!(drawn.pictures.len(), 2 - usize::from(drawn_shape), "{what}");
        }
    }
}

/// A picture over or behind the text keeps its place in its paragraph when the picture above moves
/// the whole paragraph down, and stays where it is when only later lines move.
#[test]
fn a_picture_over_or_behind_a_paragraph_goes_with_its_first_line() {
    for (spacing, wrap, down) in [CORNER, PROBE].into_iter().flat_map(|spacing| {
        [TextWrap::InFrontOfText, TextWrap::BehindText]
            .into_iter()
            .flat_map(move |wrap| [0, 700].map(|down| (spacing, wrap, down)))
    }) {
        let mut plain = document(&[3, 40, 3], spacing);
        anchor(&mut plain, 1, picture(wrap, (5670, 5670), (30000, down)));
        let before = draw(&plain);
        let second = before.lines[1].top;
        // Below the first paragraph, and below the first line of the second one.
        for (at, moves) in [(second + 200, true), (second + 2000, false)] {
            let what = format!("{spacing:?}, {wrap:?}, offset {down}, picture at {at}");
            let mut doc = plain.clone();
            anchor(
                &mut doc,
                0,
                picture(TextWrap::TopAndBottom, (18000, 9000), (0, at)),
            );
            let drawn = draw(&doc);
            let moved = drawn.lines[1].top - second;
            assert_eq!(moved > 0, moves, "{what}: line moved by {moved}");
            assert_ne!(tops(&drawn)[2], tops(&before)[2], "{what}: second line");
            let stamp = |drawn: &Drawn| {
                let wide = 5670;
                let found = drawn.pictures.iter().find(|p| (p.3 - p.1 - wide).abs() < 3);
                found
                    .unwrap_or_else(|| panic!("{what}: no small picture"))
                    .2
            };
            assert_near(&[stamp(&drawn)], &[stamp(&before) + moved], &what);
        }
    }
}

/// A tab stop keeps its distance from the edge of the column when the line starts beside a picture.
#[test]
fn a_tab_stop_beside_a_picture_is_measured_from_the_column() {
    for saved in [false, true] {
        let what = if saved { "saved" } else { "unsaved" };
        let mut doc = document(&[3], CORNER);
        doc.header.tab_stops.push(TabDef {
            attr: 0,
            items: vec![TabItem {
                pos: 20000,
                kind: 0,
                fill: 0,
            }],
        });
        let tab_def = doc.header.tab_stops.len() - 1;
        let shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
        doc.header.para_shapes[shape].tab_def_id = tab_def as u16;
        let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
        anchor(&mut doc, 0, pic);
        let chars = &mut doc.sections[0].paragraphs[0].chars;
        let text = chars.iter().position(|c| matches!(c, HwpChar::Text(_)));
        let tab = HwpChar::InlineCtrl {
            code: hwp_model::ctrl_char::TAB,
            payload: [0; 12].into(),
        };
        chars.insert(text.expect("text"), tab);
        if saved {
            save_lines(&mut doc, &[&[(0, 18000, 24520, 0)]]);
        }
        let drawn = draw(&doc);
        assert_near(&starts(&drawn), &[20000], what);
    }
}

/// A gap that the text size fits but a widened letter does not holds no text.
#[test]
fn a_gap_narrower_than_a_widened_letter_holds_no_line() {
    for (ratio, top, start) in [(100, 0, 41500), (200, 9000, 0)] {
        let mut doc = document(&[3], CORNER);
        for shape in &mut doc.header.char_shapes {
            shape.ratios = [ratio; 7];
        }
        let pic = picture(TextWrap::Square, (WIDTH - 1020, 9000), (0, 0));
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn)[..1], &[top], &format!("{ratio}% top"));
        assert_near(&starts(&drawn)[..1], &[start], &format!("{ratio}% start"));
    }
}

/// The first line of `doc` is below a picture that leaves a gap of one letter and a bit.
fn assert_gap_holds_no_line(mut doc: Document) {
    let pic = picture(TextWrap::Square, (WIDTH - 1020, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn)[..1], &[9000], "top");
    assert_near(&starts(&drawn)[..1], &[0], "start");
}

/// A gap that one letter fits is too narrow for the list marker and the letter after it.
#[test]
fn a_gap_narrower_than_a_marker_and_a_letter_holds_no_line() {
    let mut doc = document(&[3], CORNER);
    doc.header.bullet_chars.push('A');
    let shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
    let shape = &mut doc.header.para_shapes[shape];
    shape.attr1 |= 3 << 23;
    shape.numbering_id = doc.header.bullet_chars.len() as u16 - 1;
    assert_gap_holds_no_line(doc);
}

/// Only the first line has the first-line indent, or the marker: with that line above the picture,
/// a gap narrower than the indent still holds the lines that follow.
#[test]
fn an_indent_above_the_picture_takes_no_room_beside_it() {
    let mut doc = document(&[40], CORNER);
    let shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
    // Stored doubled: the first line starts at 2000.
    doc.header.para_shapes[shape].indent = 4000;
    let x = WIDTH - 1700;
    let pic = picture(TextWrap::Square, (x, 9000), (0, 3400));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn)[..4], &[0, 1600, 3200, 4800], "line tops");
    assert_near(&starts(&drawn)[..4], &[2000, 0, x, x], "line starts");
}

/// A gap that one letter fits is too narrow for two letters that a no-break space holds together.
#[test]
fn a_gap_narrower_than_letters_held_together_holds_no_line() {
    let mut doc = document(&[3], CORNER);
    let chars = &mut doc.sections[0].paragraphs[0].chars;
    let text = chars.iter().position(|c| matches!(c, HwpChar::Text(_)));
    chars.truncate(text.expect("text"));
    chars.extend([
        HwpChar::Text('A'),
        HwpChar::CharCtrl(hwp_model::ctrl_char::NB_SPACE),
        HwpChar::Text('A'),
    ]);
    assert_gap_holds_no_line(doc);
}

/// Negative letter spacing takes the advance of a letter below its outline, so the last letter
/// before a picture at the right edge needs more room than its advance.
#[test]
fn a_letter_wider_than_its_advance_stays_clear_of_the_picture() {
    let mut doc = document(&[3], CORNER);
    for shape in &mut doc.header.char_shapes {
        shape.ratios = [200; 7];
        shape.spacings = [-20; 7];
    }
    // Three advances of 864 fit in 2600, but the third outline is 1080 wide.
    let at = WIDTH - 2600;
    let pic = picture(TextWrap::Square, (at, 9000), (2600, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn)[..1], &[0], "top");
    // `Line::end` counts 540 a letter.
    assert_near(
        &[drawn.lines[0].end],
        &[2 * 540],
        "letters on the first line",
    );
}

/// A slanted letter leans past its advance, toward a picture at the right edge.
#[test]
fn a_slanted_letter_stays_clear_of_the_picture() {
    for (italic, letters) in [(false, 3), (true, 2)] {
        let mut doc = document(&[3], CORNER);
        for shape in &mut doc.header.char_shapes {
            shape.attr |= u32::from(italic);
        }
        // Three advances end at 1620; the slanted top of the third letter is at 1760.
        let pic = picture(TextWrap::Square, (WIDTH - 1650, 9000), (1650, 0));
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        let what = format!("letters on the first line, italic: {italic}");
        assert_near(&[drawn.lines[0].end], &[letters * 540], &what);
    }
}

/// A shadow cast to the left starts right of a picture at the left edge.
#[test]
fn a_shadow_cast_toward_the_picture_stays_clear_of_it() {
    let mut doc = document(&[3], CORNER);
    for shape in &mut doc.header.char_shapes {
        shape.attr |= 1 << 11;
        shape.shadow_gap = (-50, 0);
    }
    let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    // The letter's outline starts 6 right of its pen position.
    assert_near(&starts(&drawn), &[18000 + 500 - 6], "line start");
}

/// The text of the first paragraph: letters, no-break spaces (`~`) and line breaks.
fn set_text(doc: &mut Document, text: &str) {
    let chars = &mut doc.sections[0].paragraphs[0].chars;
    let at = chars.iter().position(|c| matches!(c, HwpChar::Text(_)));
    chars.truncate(at.expect("text"));
    chars.extend(text.chars().map(|c| match c {
        '~' => HwpChar::CharCtrl(hwp_model::ctrl_char::NB_SPACE),
        '\n' => HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK),
        c => HwpChar::Text(c),
    }));
}

/// Letters held together move to the next line whole when the rest of the line is too short.
#[test]
fn letters_held_together_do_not_start_on_a_line_that_cannot_hold_them() {
    let mut doc = document(&[3], CORNER);
    set_text(&mut doc, "A A A~A");
    // `A A A` needs 2620 and `A~A` 1580.
    let pic = picture(TextWrap::Square, (WIDTH - 3000, 9000), (3000, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn), &[0, LINE], "tops");
    assert_near(&[drawn.lines[0].end], &[2 * 540 + 500], "first line");
    assert_near(&[drawn.lines[1].end], &[2 * 540 + 500], "second line");
}

/// Only the lines beside the picture have to fit in its gap, not the text below it.
#[test]
fn a_wide_piece_below_the_picture_leaves_the_line_beside_it() {
    for text in ["A A~A", "A\nA~A"] {
        let mut doc = document(&[3], CORNER);
        set_text(&mut doc, text);
        // One line high, with a gap of one letter and a bit.
        let pic = picture(TextWrap::Square, (WIDTH - 1020, 1500), (0, 0));
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0, LINE], &format!("{text:?} tops"));
        assert_near(
            &starts(&drawn),
            &[WIDTH - 1020, 0],
            &format!("{text:?} starts"),
        );
    }
}

/// A floating table behind the text takes no room, so its paragraph stays beside the picture.
#[test]
fn a_paragraph_with_a_table_behind_it_stays_beside_the_picture() {
    for saved in [false, true] {
        let what = if saved { "saved" } else { "unsaved" };
        let mut doc = document(&[3, 3], CORNER);
        let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
        anchor(&mut doc, 0, pic);
        // The object character and the placement of a picture, then the table in its place.
        let pic = picture(TextWrap::BehindText, (5670, 5670), (30000, 0));
        let mut placement = pic.placement.clone().expect("placement");
        placement.vert_rel_to = 1;
        placement.vert_offset = 30000;
        anchor(&mut doc, 1, pic);
        let source = hwp_convert::from_markdown("| A |\n|---|\n| A |\n");
        let mut table = source.sections[0]
            .paragraphs
            .iter()
            .flat_map(|para| &para.controls)
            .find_map(|control| match control {
                Control::Table(table) => Some(table.clone()),
                _ => None,
            })
            .expect("table");
        table.placement = Some(placement);
        table.attr &= !0b11;
        for cell in &mut table.cells {
            cell.border_fill = BorderFillId(0);
            for para in &mut cell.paragraphs {
                para.chars.clear();
            }
        }
        let para = &mut doc.sections[0].paragraphs[1];
        *para.controls.last_mut().unwrap() = Control::Table(table);
        for c in &mut para.chars {
            if let HwpChar::ExtCtrl { code, ctrl_id, .. } = c
                && *code == hwp_model::ctrl_char::OBJECT
            {
                *ctrl_id = *b"tbl ";
            }
        }
        if saved {
            save_lines(
                &mut doc,
                &[&[(0, 18000, 24520, 0)], &[(1900, 18000, 24520, 0)]],
            );
        }
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0, 1900], what);
        assert_near(&starts(&drawn), &[18000; 2], what);
    }
}

/// A saved line that an equation grows at the top of a new page starts at that page's top.
#[test]
fn a_saved_line_grown_at_the_top_of_a_new_page_stays_at_the_top() {
    let grown = |lines_before: i32| {
        let mut doc = document(&[1, 1], (0, 0));
        grow_line(&mut doc, 1);
        save_lines(
            &mut doc,
            &[&[(lines_before, 0, WIDTH, 0)], &[(0, 0, WIDTH, 0)]],
        );
        doc.sections[0].paragraphs[1].line_segs[0].flags |= 1;
        let drawn = draw(&doc);
        let last = drawn.lines.last().copied().expect("line");
        assert_eq!(last.page, 1);
        last.top
    };
    assert_near(&[grown(40000)], &[grown(0)], "top of the grown line");
}

/// Letters set below their baseline reach a picture that their line box ends above.
#[test]
fn lowered_letters_stay_clear_of_a_picture_below_their_line() {
    for (offset, start) in [(0, 0), (-40, 18000)] {
        let mut doc = document(&[3], CORNER);
        for shape in &mut doc.header.char_shapes {
            shape.offsets = [offset; 7];
        }
        let pic = picture(TextWrap::Square, (18000, 9000), (0, 1500));
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0], &format!("{offset}% top"));
        assert_near(&starts(&drawn), &[start], &format!("{offset}% start"));
    }
}

/// A narrowed letter is slanted after it is narrowed, so its top reaches further than its width.
#[test]
fn a_narrowed_and_slanted_letter_stays_clear_of_the_picture() {
    let mut doc = document(&[3], CORNER);
    set_text(&mut doc, "A");
    for shape in &mut doc.header.char_shapes {
        shape.ratios = [60; 7];
        shape.attr |= 1;
    }
    let shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
    let attr = &mut doc.header.para_shapes[shape].attr1;
    *attr = (*attr & !(0b111 << 2)) | (2 << 2);
    let pic = picture(TextWrap::Square, (WIDTH - 9000, 9000), (9000, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    // The outline is 541 wide and 656 high: 0.6 * 541 + 0.2126 * 656.
    assert_near(&starts(&drawn), &[9000 - 464], "right-aligned letter");
}

/// A shadow cast down reaches a picture that its line box ends above.
#[test]
fn a_shadow_cast_down_stays_clear_of_a_picture_below_its_line() {
    for (wrap, gap, top, start) in [
        (TextWrap::Square, 10, 0, 0),
        (TextWrap::Square, 50, 0, 18000),
        (TextWrap::TopAndBottom, 10, 0, 0),
        (TextWrap::TopAndBottom, 50, 10500, 0),
    ] {
        let mut doc = document(&[1], CORNER);
        for shape in &mut doc.header.char_shapes {
            shape.attr |= 1 << 11;
            shape.shadow_gap = (0, gap);
        }
        anchor(&mut doc, 0, picture(wrap, (18000, 9000), (0, 1500)));
        let drawn = draw(&doc);
        let what = format!("{wrap:?}, shadow {gap}%");
        assert_near(&tops(&drawn), &[top], &what);
        assert_near(&starts(&drawn), &[start], &what);
    }
}

/// A space before a no-break space is held with the letters after it, so they leave a full line
/// together.
#[test]
fn letters_held_together_after_a_space_move_to_the_next_line() {
    let mut doc = document(&[3], CORNER);
    set_text(&mut doc, "A A ~A");
    // `A A` needs 1580, and `~A` 1040 more even without the space before it.
    let pic = picture(TextWrap::Square, (WIDTH - 2400, 9000), (2400, 0));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn), &[0, LINE], "tops");
    assert_near(
        &drawn.lines.iter().map(|line| line.end).collect::<Vec<_>>(),
        &[2 * 540 + 500, 2 * 500 + 540],
        "ends",
    );
}

/// What a line below the picture paints does not count against the gap beside the picture.
#[test]
fn a_shadow_below_the_picture_leaves_the_line_beside_it() {
    let mut doc = document(&[3], CORNER);
    set_text(&mut doc, "A\nA");
    let pic = picture(TextWrap::Square, (WIDTH - 1020, 1500), (0, 0));
    anchor(&mut doc, 0, pic);
    let para = &mut doc.sections[0].paragraphs[0];
    let last: u32 = para.chars[..para.chars.len() - 1]
        .iter()
        .map(HwpChar::wchar_width)
        .sum();
    let shape = para.char_shape_runs.last().expect("letter shape").1.0 as usize;
    para.char_shape_runs.push((
        last,
        hwp_model::CharShapeId(doc.header.char_shapes.len() as u16),
    ));
    let mut shadowed = doc.header.char_shapes[shape].clone();
    shadowed.attr |= 1 << 11;
    shadowed.shadow_gap = (-50, 0);
    doc.header.char_shapes.push(shadowed);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn), &[0, LINE], "tops");
    assert_near(&starts(&drawn), &[WIDTH - 1020, 0], "starts");
}

/// When the gap cannot hold a line, that line and the ones after it go below the picture. A line
/// above the picture stays where it is.
#[test]
fn a_line_above_the_picture_stays_when_the_rest_goes_below() {
    let mut doc = document(&[3], CORNER);
    set_text(&mut doc, "A\nA~A\nA");
    let pic = picture(TextWrap::Square, (WIDTH - 1020, 9000), (0, 1600));
    anchor(&mut doc, 0, pic);
    let drawn = draw(&doc);
    assert_near(&tops(&drawn), &[0, 10600, 10600 + LINE], "tops");
    assert_near(&starts(&drawn), &[0; 3], "starts");
}

/// A picture behind the text takes no room, whether or not its data is there.
#[test]
fn a_paragraph_with_a_picture_behind_it_stays_beside_the_picture() {
    for data in ["picture", "missing"] {
        let mut doc = document(&[3, 3], CORNER);
        let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
        anchor(&mut doc, 0, pic);
        let mut behind = picture(TextWrap::BehindText, (5670, 5670), (30000, 0));
        behind.bin_ref = BinRef::ItemRef(data.to_string());
        anchor(&mut doc, 1, behind);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0, 1900], data);
        assert_near(&starts(&drawn), &[18000; 2], data);
    }
}

/// A picture without data is not drawn, so it takes no room from the text either.
#[test]
fn a_paragraph_with_a_picture_without_data_stays_beside_the_picture() {
    for wrap in [TextWrap::Square, TextWrap::TopAndBottom] {
        let mut doc = document(&[3, 3], CORNER);
        let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
        anchor(&mut doc, 0, pic);
        let mut missing = picture(wrap, (5670, 5670), (30000, 0));
        missing.bin_ref = BinRef::ItemRef("missing".to_string());
        anchor(&mut doc, 1, missing);
        let drawn = draw(&doc);
        assert_near(&tops(&drawn), &[0, 1900], "line tops");
        assert_near(&starts(&drawn), &[18000; 2], "line starts");
        // Nor does it keep the text band of a tight line above it (#1005), as a drawn one does.
        doc.sections[0].paragraphs[0].controls.truncate(1);
        doc.sections[0].paragraphs[0]
            .chars
            .retain(|c| !matches!(c, HwpChar::ExtCtrl { code: 11, .. }));
        for shape in &mut doc.header.para_shapes {
            shape.line_spacing = 100;
        }
        let mut shown = doc.clone();
        for control in &mut shown.sections[0].paragraphs[1].controls {
            if let Control::Picture(picture) = control {
                picture.bin_ref = BinRef::ItemRef("picture".to_string());
            }
        }
        for (doc, band) in [(doc, 1300), (shown, 1900)] {
            let first = draw(&doc).lines[1].top;
            let pushed = if wrap == TextWrap::TopAndBottom && band == 1900 {
                5670
            } else {
                0
            };
            assert_near(&[first], &[band + pushed], "second line");
        }
    }
}

/// Text that grew after the lines below it were saved pushes those lines down to the picture, which
/// they were saved above.
#[test]
fn saved_lines_pushed_onto_a_picture_go_below_it() {
    let mut doc = document(&[3, 48, 3], (0, 0));
    let pic = picture(TextWrap::Square, (18000, 9000), (0, 5000));
    anchor(&mut doc, 0, pic);
    save_lines(&mut doc, &[&[], &[], &[(3200, 0, WIDTH, 0)]]);
    let drawn = draw(&doc);
    let last = drawn.lines.last().expect("line");
    assert_eq!((last.page, last.start), (0, 0));
    assert_near(&[last.top], &[5000 + 9000], "line top");
}

/// The height of the body of `doc`.
fn body_height(doc: &Document) -> i32 {
    let page = doc.sections[0].section_def().and_then(|def| def.page);
    let page = page.expect("page definition");
    let margins =
        page.margin_top.0 + page.margin_header.0 + page.margin_bottom.0 + page.margin_footer.0;
    page.height.0 - margins
}

/// No line has letters inside the picture on its page.
fn assert_clear(drawn: &Drawn, what: i32) {
    for &(page, left, top, right, bottom) in &drawn.pictures {
        for line in drawn.lines.iter().filter(|line| line.page == page) {
            let beside = line.start + 2 >= right || line.end <= left + 2;
            let apart = line.top + 1000 <= top + 2 || line.top + 2 >= bottom;
            assert!(
                beside || apart,
                "{what}: a line at {} over the picture at {top}..{bottom}",
                line.top
            );
        }
    }
}

/// After a line that grew, the first saved line below text without saved lines also keeps the space
/// before its paragraph. The picture is tested against the line with that space.
#[test]
fn a_saved_line_pushed_down_by_its_space_before_clears_the_picture() {
    for offset in (1000..12_000).step_by(100) {
        let mut doc = document(&[1, 3, 3, 3], (1200, 0));
        grow_line(&mut doc, 0);
        let pic = picture(TextWrap::Square, (18000, 3000), (0, offset));
        anchor(&mut doc, 1, pic);
        save_lines(
            &mut doc,
            &[&[(0, 0, WIDTH, 0)], &[], &[(3200, 0, WIDTH, 0)], &[]],
        );
        assert_clear(&draw(&doc), offset);
    }
}

/// A single saved line that is too short for its text is wrapped again, and the picture is tested
/// against every line that makes.
#[test]
fn a_single_saved_line_that_wraps_again_clears_the_picture() {
    for offset in (1600..14_000).step_by(200) {
        let mut doc = document(&[3, 48], (0, 0));
        let pic = picture(TextWrap::Square, (18000, 3000), (0, offset));
        anchor(&mut doc, 0, pic);
        save_lines(&mut doc, &[&[], &[(1600, 0, WIDTH, 0)]]);
        let drawn = draw(&doc);
        assert_eq!(drawn.lines.len(), 4, "{offset}");
        assert_clear(&drawn, offset);
    }
}

/// A saved line that goes below a picture near the end of the body moves to the next page when it
/// does not fit under the picture.
#[test]
fn a_saved_line_below_a_picture_at_the_body_end_goes_to_the_next_page() {
    for (short, page) in [(1000, 0), (900, 1), (0, 1)] {
        let mut doc = document(&[3, 3], (0, 0));
        let height = body_height(&doc) - 5000 - short;
        let pic = picture(TextWrap::Square, (18000, height), (0, 5000));
        anchor(&mut doc, 0, pic);
        save_lines(&mut doc, &[&[], &[(6000, 0, WIDTH, 0)]]);
        let drawn = draw(&doc);
        let last = drawn.lines.last().expect("line");
        assert_eq!(last.page, page, "{short}");
        let top = if page == 0 { 5000 + height } else { 0 };
        assert_near(&[last.top], &[top], "line top");
    }
}

/// The last line of text beside a picture, or below one that leaves no room beside it, may end
/// exactly at the end of the body.
#[test]
fn text_around_a_picture_may_end_exactly_at_the_body_end() {
    for size in [(18000, 9000), (WIDTH - 500, 5000)] {
        for paragraph_top in 0..60 {
            let lines_of = |spare: Option<i32>| {
                let mut doc = document(&[3, 48], (0, 0));
                anchor(&mut doc, 0, picture(TextWrap::Square, size, (0, 0)));
                let last = draw(&doc).lines.last().expect("line").top;
                let cut = spare.map_or(0, |spare| body_height(&doc) - last - LINE - spare);
                for control in &mut doc.sections[0].paragraphs[0].controls {
                    if let Control::SectionDef(section) = control {
                        let page = section.page.as_mut().expect("page definition");
                        // Another sum of page top and line heights rounds differently.
                        page.margin_top.0 += 7 * paragraph_top;
                        page.height.0 += 7 * paragraph_top - cut;
                    }
                }
                draw(&doc)
            };
            let what = format!("{size:?} {paragraph_top}");
            let (roomy, exact, short) = (lines_of(None), lines_of(Some(0)), lines_of(Some(-3)));
            assert!(exact.lines.iter().all(|line| line.page == 0), "{what}");
            assert_near(&tops(&exact), &tops(&roomy), &what);
            assert_eq!(starts(&exact), starts(&roomy), "{what}");
            assert_eq!(short.lines.last().expect("line").page, 1, "{what}");
            assert_clear(&short, paragraph_top);
        }
    }
}

/// The last line of a page that ends exactly at the end of the body is narrowed beside a picture,
/// whatever the rounding of the sum of the lines above it.
#[test]
fn a_line_that_ends_exactly_at_the_body_end_is_narrowed_beside_a_picture() {
    let lines = 20;
    for page_top in 0..40 {
        let mut doc = document(&[16 * (lines - 1) + 3], (0, 0));
        let down = (lines as i32 - 1) * LINE;
        let pic = picture(TextWrap::Square, (18000, 1400), (0, down));
        anchor(&mut doc, 0, pic);
        let cut = body_height(&doc) - down - LINE;
        for control in &mut doc.sections[0].paragraphs[0].controls {
            if let Control::SectionDef(section) = control {
                let page = section.page.as_mut().expect("page definition");
                page.margin_top.0 += 7 * page_top;
                page.height.0 += 7 * page_top - cut;
            }
        }
        let drawn = draw(&doc);
        assert_eq!(drawn.lines.len(), lines, "{page_top}");
        let last = drawn.lines[lines - 1];
        assert_eq!(last.page, 0, "{page_top}");
        assert_near(&[last.top, last.start], &[down, 18000], "last line");
    }
}

/// An equation that grows its line moves the saved lines below it and the picture among them by the
/// same distance, so the lines beside the picture stay beside it.
#[test]
fn saved_lines_beside_a_picture_stay_beside_it_after_a_line_that_grew() {
    let mut doc = document(&[1, 3, 48], (0, 0));
    grow_line(&mut doc, 0);
    let pic = picture(TextWrap::Square, (18000, 9000), (0, 0));
    anchor(&mut doc, 1, pic);
    save_lines(
        &mut doc,
        &[
            &[(0, 0, WIDTH, 0)],
            &[(1600, 18000, 24520, 0)],
            &[
                (3200, 18000, 24520, 0),
                (4800, 18000, 24520, 9),
                (6400, 18000, 24520, 18),
                (8000, 18000, 24520, 27),
                (9600, 18000, 24520, 36),
                (11200, 0, WIDTH, 45),
            ],
        ],
    );
    let drawn = draw(&doc);
    let moved = moved_by(&drawn);
    let saved = [1600, 3200, 4800, 6400, 8000, 9600, 11200];
    assert_near(
        &tops(&drawn)[1..],
        &saved.map(|top| top + moved),
        "line tops",
    );
    let x = 18000;
    assert_near(&starts(&drawn)[1..], &[x, x, x, x, x, x, 0], "line starts");
    let top = 1600 + moved;
    assert_picture(&drawn, (0, 0, top, 18000, top + 9000), "picture");
}

/// The same for a line with a part on each side of the picture: both parts stay at one height.
#[test]
fn two_parts_of_a_saved_line_stay_at_one_height_after_a_line_that_grew() {
    let mut doc = document(&[1, 3, 36], (0, 0));
    grow_line(&mut doc, 0);
    let pic = picture(TextWrap::Square, (5670, 5670), (2000, 2000));
    anchor(&mut doc, 1, pic);
    save_lines(
        &mut doc,
        &[
            &[(0, 0, WIDTH, 0)],
            &[(1600, 0, WIDTH, 0)],
            &[
                (3200, 0, 2000, 0),
                (3200, 7670, 34850, 1),
                (4800, 7670, 34850, 14),
            ],
        ],
    );
    let drawn = draw(&doc);
    let moved = moved_by(&drawn);
    let saved = [1600, 3200, 4800];
    assert_near(
        &tops(&drawn)[1..],
        &saved.map(|top| top + moved),
        "two parts",
    );
    assert_near(&starts(&drawn)[1..], &[0, 0, 7670], "two parts: starts");
}

/// Text on both sides of a picture, a negative offset, a rotated picture and an anchor after the text have no
/// measured rule here, so the lines stay where they were: full lines, with the next paragraph
/// below the picture.
#[test]
fn unmeasured_pictures_leave_the_lines_alone() {
    for (what, at, rotation) in [
        ("both sides", (9000, 0), None),
        ("negative offset", (0, -1000), None),
        ("rotated", (0, 0), Some(45.0)),
    ] {
        let mut doc = document(&[36, 24], CORNER);
        let mut pic = picture(TextWrap::Square, (18000, 9000), at);
        pic.rotation = rotation;
        anchor(&mut doc, 0, pic);
        let drawn = draw(&doc);
        assert_near(&starts(&drawn), &[0; 5], what);
        assert_near(&tops(&drawn), &[0, 1600, 3200, 9000, 10600], what);
    }
    let mut doc = document(&[36, 24], CORNER);
    let para = &mut doc.sections[0].paragraphs[0];
    para.chars.push(object_char(para));
    para.controls.push(Control::Picture(picture(
        TextWrap::Square,
        (18000, 9000),
        (0, 0),
    )));
    assert_near(&starts(&draw(&doc)), &[0; 5], "anchor after the text");
}

/// A paragraph that does not fit on the page with its picture keeps full lines (#1027).
#[test]
fn a_paragraph_that_crosses_the_page_keeps_full_lines() {
    let mut doc = document(&[17 * 36, 17 * 20, 3], CORNER);
    anchor(
        &mut doc,
        1,
        picture(TextWrap::Square, (18000, 9000), (0, 0)),
    );
    let drawn = draw(&doc);
    assert!(drawn.lines.last().unwrap().page > 0, "the text must cross");
    assert_near(&starts(&drawn), &vec![0; drawn.lines.len()], "line starts");
}

/// Wherever the page ends below the picture, lines beside it are narrowed, no line is drawn over
/// it and text on another page has nothing beside it.
///
/// A paragraph that moves whole to the next page is a known limit, not covered here: where Hangul
/// draws its picture is not measured (#1027), so it keeps its old placement and its text can still
/// be drawn over the picture.
#[test]
fn a_picture_narrows_no_line_of_another_page() {
    let mut crossed = false;
    /// The paragraph above it ends one line before the end of the page, and the space between the
    /// two leaves too little room for that line. Longer ones fill the page themselves.
    const MOVES_WHOLE: usize = 37;
    for before in 28..46usize {
        let mut doc = document(&[17 * before, 3, 17 * 12], CORNER);
        anchor(
            &mut doc,
            1,
            picture(TextWrap::Square, (18000, 3000), (0, 0)),
        );
        let drawn = draw(&doc);
        let [(page, _, top, right, bottom)] = drawn.pictures[..] else {
            panic!("{before} lines: {:?}", drawn.pictures);
        };
        if before == MOVES_WHOLE {
            assert!(page == 1 && top.abs() < 3, "{:?}", drawn.pictures);
            continue;
        }
        for line in &drawn.lines {
            let beside = line.page == page && line.top + 1000 > top + 3 && line.top + 3 < bottom;
            let start = if beside { right } else { 0 };
            assert!(
                (line.start - start).abs() < 3,
                "{before} lines before: {line:?} beside {:?}",
                drawn.pictures
            );
        }
        crossed |= drawn.lines.last().unwrap().page == 1;
    }
    assert!(crossed, "no document had its text cross below the picture");
}

#[test]
fn endnotes_start_below_the_picture() {
    let mut doc = document(&[3], CORNER);
    anchor(
        &mut doc,
        0,
        picture(TextWrap::Square, (18000, 9000), (0, 0)),
    );
    let note = Paragraph {
        chars: "AAAA".chars().map(HwpChar::Text).collect(),
        ..Paragraph::default()
    };
    let para = &mut doc.sections[0].paragraphs[0];
    para.chars.push(HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        ctrl_id: *b"en  ",
        payload: vec![0; 12],
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(Control::Generic(GenericControl {
        paragraph_lists: vec![hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![note],
        }],
        ..generic(*b"en  ")
    }));
    let drawn = draw(&doc);
    assert_near(
        &starts(&drawn)[..1],
        &[18000],
        "the line beside the picture",
    );
    let note = drawn.lines.last().unwrap();
    assert!(
        drawn.lines.len() == 2 && note.top > 9000,
        "the endnote is drawn over the picture: {:?}",
        drawn.lines
    );
}

/// The shading of a paragraph beside the picture is painted before the picture.
#[test]
fn shading_beside_a_picture_does_not_hide_it() {
    let mut doc = document(&[3, 20], CORNER);
    anchor(
        &mut doc,
        0,
        picture(TextWrap::Square, (18000, 9000), (0, 0)),
    );
    doc.header.border_fills.push(BorderFill {
        fill_type: 1,
        bg_color: Some(0x00CC_CCCC),
        ..Default::default()
    });
    let fill = BorderFillId(doc.header.border_fills.len() as u16);
    let mut shape = doc.header.para_shapes[0].clone();
    shape.border_fill_id = fill.0;
    doc.header.para_shapes.push(shape);
    doc.sections[0].paragraphs[1].para_shape =
        hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16 - 1);
    let drawn = draw(&doc);
    assert!(!drawn.fill_items.is_empty(), "the shading must draw");
    assert!(
        drawn
            .fill_items
            .iter()
            .all(|&fill| fill < drawn.picture_items[0]),
        "shading {:?} covers the picture {:?}",
        drawn.fill_items,
        drawn.picture_items
    );
}

/// The lines that `ahwp` writes into a file stay as they were before text went around pictures,
/// both with the plain vertical flow and with the layout pass that a keep rule asks for. That pass
/// starts the next paragraph below the picture, whatever its wrapping.
#[test]
fn lines_synthesized_for_a_file_ignore_the_wrapping() {
    for wrap in [TextWrap::Square, TextWrap::TopAndBottom] {
        for (keep, second) in [(false, 1600), (true, 9000)] {
            let mut doc = document(&[8, 30], (0, 0));
            let shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
            doc.header.para_shapes[shape].attr1 |= u32::from(keep) << 17;
            anchor(&mut doc, 0, picture(wrap, (18000, 9000), (0, 0)));
            let (mut fonts, _file) = fixture_fonts(&mut doc);
            hwp_render::lineseg::synthesize_linesegs(
                &mut doc,
                &mut fonts,
                &mut RenderIssueAccumulator::new(),
            );
            let lines: Vec<_> = doc.sections[0]
                .paragraphs
                .iter()
                .flat_map(|para| &para.line_segs)
                .map(|seg| (seg.v_pos, seg.col_start, seg.seg_width))
                .collect();
            let full = |top| (top, 0, WIDTH);
            let expected = [full(0), full(second), full(second + 1600)];
            assert_eq!(lines, expected, "{wrap:?}, keep: {keep}");
        }
    }
}
