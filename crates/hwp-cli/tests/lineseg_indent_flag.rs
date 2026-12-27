//! #910: read back the HWP5 cache for both CLI conversion and native text-box synthesis.
#[path = "common/temp_path.rs"]
mod temp_path;

use hwp_model::{
    Caption, CaptionDirection, CaptionSide, CharShapeId, Control, Document, GenericControl,
    HwpChar, ParaShapeId, Paragraph, ParagraphList, ctrl_char,
};
use std::process::Command;
use temp_path::TempPath;

const INDENTS: [i32; 3] = [0, 4800, -4800];
const LEFT: i32 = 1400;

/// Each shape has the same nonzero left margin. Supply enough text to wrap without
/// depending on the location of a break, then a one-letter paragraph with the same shape.
fn samples(doc: &mut Document) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    for indent in INDENTS {
        let mut shape = doc.header.para_shapes[0].clone();
        shape.indent = indent;
        shape.margin_left = 2 * LEFT;
        let id = ParaShapeId(doc.header.para_shapes.len() as u16);
        doc.header.para_shapes.push(shape);
        for text in ["Line wrap sample. ".repeat(22), "X".to_owned()] {
            paragraphs.push(Paragraph {
                para_shape: id,
                chars: text.chars().map(HwpChar::Text).collect(),
                char_shape_runs: vec![(0, CharShapeId(0))],
                ..Default::default()
            });
        }
    }
    paragraphs
}

fn input() -> Document {
    let mut doc = hwp_convert::from_markdown("Anchor\n\n| Header |\n| --- |\n| Value |");
    let cases = samples(&mut doc);
    let body = &mut doc.sections[0].paragraphs;
    let table = body
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    table.cells[0].paragraphs = cases.clone();
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 200,
        width: Some(36_000),
        last_width: 36_000,
        paragraphs: cases.clone(),
    });

    let anchor = &mut body[0];
    for (ctrl_id, code) in [
        (*b"head", ctrl_char::HEADER_FOOTER),
        (*b"foot", ctrl_char::HEADER_FOOTER),
        (*b"fn  ", ctrl_char::FOOTNOTE_ENDNOTE),
        (*b"gso ", ctrl_char::OBJECT),
    ] {
        let mut data = vec![0; 12];
        if code == ctrl_char::OBJECT {
            // An inline text box with a 36000 x 32000 HWPUNIT frame.
            data.resize(40, 0);
            data[0] = 1;
            data[12..16].copy_from_slice(&36_000i32.to_le_bytes());
            data[16..20].copy_from_slice(&32_000i32.to_le_bytes());
        }
        anchor.chars.push(HwpChar::ExtCtrl {
            code,
            ctrl_id,
            payload: hwp_convert::field::rev_payload(&ctrl_id),
            ctrl_index: Some(anchor.controls.len() as u32),
        });
        anchor.controls.push(Control::Generic(GenericControl {
            ctrl_id,
            data,
            paragraph_lists: vec![ParagraphList {
                header_data: vec![],
                paragraphs: cases.clone(),
            }],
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
    body.extend(cases);
    doc
}

#[test]
fn converted_text_lines_mark_only_the_lines_with_an_indent() {
    let source = TempPath::new("indent-flag", "input.hwpx");
    let target = TempPath::new("indent-flag", "output.hwp");
    let mut doc = input();
    hwpx::write_document(&doc, &source).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("convert")
        .arg(&*source)
        .arg("-o")
        .arg(&*target)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );

    let saved = hwp5::read_document(&target).unwrap().document;
    let body = &saved.sections[0].paragraphs;
    let mut lists = vec![("body", &body[body.len() - INDENTS.len() * 2..])];
    for control in body.iter().flat_map(|p| &p.controls) {
        match control {
            Control::Table(t) => {
                lists.push(("cell", &t.cells[0].paragraphs));
                lists.push(("caption", &t.caption.as_ref().unwrap().paragraphs));
            }
            Control::Generic(g) => {
                let name = match &g.ctrl_id {
                    b"head" => "header",
                    b"foot" => "footer",
                    b"fn  " => "footnote",
                    _ => continue,
                };
                lists.push((name, &g.paragraph_lists[0].paragraphs));
            }
            _ => {}
        }
    }
    // HWPX conversion hoists drawing text into the body. Also write the authored
    // document directly so the check reads a real nested gso list, not hoisted text.
    let native = TempPath::new("indent-flag", "native.hwp");
    hwp_render::lineseg::synthesize_linesegs(
        &mut doc,
        &mut hwp_render::FontStore::new(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    hwp5::write_document(&doc, &native, &Default::default()).unwrap();
    let native = hwp5::read_document(&native).unwrap().document;
    for c in &native.sections[0].paragraphs[0].controls {
        if let Control::Generic(g) = c
            && g.ctrl_id == *b"gso "
        {
            lists.push(("text box", &g.paragraph_lists[0].paragraphs));
        }
    }

    let mut seen: Vec<_> = lists.iter().map(|(name, _)| *name).collect();
    seen.sort_unstable();
    assert_eq!(
        seen,
        [
            "body", "caption", "cell", "footer", "footnote", "header", "text box"
        ]
    );

    // Collect flag differences across all lists so the regression demonstrates every path.
    let mut wrong = Vec::new();
    for (name, paragraphs) in lists {
        assert_eq!(paragraphs.len(), INDENTS.len() * 2, "{name}");
        let width = paragraphs[0].line_segs[0].seg_width;
        assert!(width > 0, "{name}");
        for (n, p) in paragraphs.iter().enumerate() {
            let indent = INDENTS[n / 2];
            let lines = &p.line_segs;
            if n % 2 == 0 {
                assert!(lines.len() >= 3, "{name}: need a wrapped sample");
            } else {
                assert_eq!(lines.len(), 1, "{name}: single line");
            }
            for (i, line) in lines.iter().enumerate() {
                assert_eq!((line.col_start, line.seg_width), (LEFT, width), "{name}");
                let expected = match (indent, i) {
                    (4800, 0) | (-4800, 1..) => 0x0016_0000,
                    _ => 0x0006_0000,
                };
                if line.flags != expected {
                    wrong.push(format!(
                        "{name} paragraph {n} line {i}: {:#x} expected {expected:#x}",
                        line.flags
                    ));
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "PARA_LINE_SEG flag mismatch:\n{}",
        wrong.join("\n")
    );
}
