//! #1038: a bookmark at the end of a paragraph draws nothing and moves nothing, in every committed
//! sample, with the saved lines of the file, without any, with blank cells and with empty last lines.
#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

use hwp_model::{Control, Document, HwpChar, Paragraph, ctrl_char};
use hwp_render::{FontStore, RenderIssueAccumulator};

/// Calls `change` with every paragraph: those of the body, of cells, boxes and captions.
fn each(paragraphs: &mut [Paragraph], change: &mut dyn FnMut(&mut Paragraph)) {
    for para in paragraphs {
        for control in &mut para.controls {
            for list in hwp_model::memo::nested_paragraph_lists_mut(control) {
                each(list, change);
            }
        }
        change(para);
    }
}

fn mark(para: &mut Paragraph) {
    let ended = matches!(
        para.chars.last(),
        Some(HwpChar::CharCtrl(ctrl_char::PARA_BREAK))
    );
    let end = para.chars.len() - usize::from(ended);
    let bookmark = HwpChar::ExtCtrl {
        code: ctrl_char::BOOKMARK,
        ctrl_id: *b"bokm",
        payload: vec![0; 12],
        ctrl_index: Some(para.controls.len() as u32),
    };
    para.chars.insert(end, bookmark);
    para.controls
        .push(Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"bokm",
            data: vec![],
            paragraph_lists: vec![],
            extras: vec![],
            raw_children: vec![],
            gso_shapes: vec![],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
}

/// Every page as SVG, set in the one letter of the fixture face.
fn drawn(doc: &Document) -> Vec<String> {
    let file = temp_path::TempPath::new("bookmark-sweep", "letter.ttf");
    std::fs::write(&file, font::weight_font(FACE, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    let mut warnings = RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut fonts, &mut warnings);
    hwp_render::svg::render_svg(&list)
}

const FACE: &str = "HWP Layout Fixture";

/// The document in the fixture face, every letter replaced by the one it has.
fn in_one_letter(mut doc: Document) -> Document {
    for face in doc.header.fonts.iter_mut().flatten() {
        face.name = FACE.into();
    }
    for section in &mut doc.sections {
        each(&mut section.paragraphs, &mut |para| {
            for ch in &mut para.chars {
                if matches!(ch, HwpChar::Text(c) if *c != ' ' && c.len_utf16() == 1) {
                    *ch = HwpChar::Text('A');
                }
            }
        });
    }
    doc
}

#[test]
fn a_bookmark_in_any_paragraph_of_a_sample_moves_nothing() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/samples");
    let mut wrong = Vec::new();
    let (mut compared, mut letters) = (0, 0);
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let doc = match path.extension().and_then(|e| e.to_str()) {
            Some("hwp") => hwp5::read_document(&path).map(|d| d.document).ok(),
            Some("hwpx") => hwpx::read_document(&path).map(|d| d.document).ok(),
            _ => None,
        };
        let Some(saved) = doc.map(in_one_letter) else {
            continue;
        };
        let mut bare = saved.clone();
        for section in &mut bare.sections {
            each(&mut section.paragraphs, &mut |para| para.line_segs.clear());
        }
        // Blank cells, and text that ends in a line break with its empty last line saved.
        let mut blank = saved.clone();
        let mut broken = saved.clone();
        for section in &mut blank.sections {
            let mut at = 0;
            each(&mut section.paragraphs, &mut |para| {
                at += 1;
                if at % 3 == 0 && para.controls.is_empty() {
                    para.chars.clear();
                    para.line_segs.truncate(1);
                }
            });
        }
        for section in &mut broken.sections {
            each(&mut section.paragraphs, &mut |para| {
                let Some(&last) = para.line_segs.last() else {
                    return;
                };
                if para.controls.is_empty() && !para.chars.contains(&HwpChar::CharCtrl(13)) {
                    para.chars.push(HwpChar::CharCtrl(ctrl_char::LINE_BREAK));
                    para.line_segs.push(hwp_model::LineSeg {
                        text_start: para.wchar_len(),
                        v_pos: last.v_pos + last.line_height + last.line_spacing,
                        ..last
                    });
                }
            });
        }
        for (lines, doc) in [
            ("saved", saved),
            ("none", bare),
            ("blank", blank),
            ("broken", broken),
        ] {
            let before = drawn(&doc);
            letters += before.iter().filter(|page| page.contains("<path")).count();
            let sections = doc.sections.iter().enumerate();
            let all: Vec<(usize, usize)> = sections
                .flat_map(|(s, section)| (0..section.paragraphs.len()).map(move |p| (s, p)))
                .collect();
            let mut marked = doc.clone();
            for section in &mut marked.sections {
                each(&mut section.paragraphs, &mut mark);
            }
            compared += 1;
            if drawn(&marked) == before {
                continue;
            }
            // Name the paragraphs that make the difference.
            let at: Vec<_> = all
                .into_iter()
                .filter(|&(s, p)| {
                    let mut one = doc.clone();
                    each(&mut one.sections[s].paragraphs[p..=p], &mut mark);
                    drawn(&one) != before
                })
                .collect();
            wrong.push((path.file_name().unwrap().to_owned(), lines, at));
        }
    }
    assert!(compared >= 8 && letters > compared, "{compared} {letters}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}
