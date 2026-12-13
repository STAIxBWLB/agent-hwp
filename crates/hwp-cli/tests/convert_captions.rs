//! Figure, table and equation captions survive export to docx, odt, md and html, and show in
//! `ahwp cat --format markdown` (#829).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use hwp_model::{Caption, CaptionSide, Control, Document, HwpChar, Paragraph};

const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

const MANUSCRIPT: &str = r#"---
title: 캡션 시험
authors:
  - name: 가상저자
---

# 개요

그림은 @fig:flow 에, 표는 @tbl:result 에 있다.

![처리 흐름](flow.png){#fig:flow caption_en="Processing flow"}

| 관측 | 값 |
| --- | --- |
| 첫째 | 2 |

Table: 실험 결과 {#tbl:result}
"#;

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ahwp-convert-captions-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(command: &mut Command) -> std::process::Output {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Builds the issue's manuscript against the committed journal template.
fn built_paper(dir: &Path) -> PathBuf {
    let template =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/journal-template.hwp");
    std::fs::write(dir.join("flow.png"), PNG_1X1).unwrap();
    let manuscript = dir.join("manuscript.md");
    std::fs::write(&manuscript, MANUSCRIPT).unwrap();
    let map = dir.join("map.json");
    run(ahwp()
        .args(["paper", "inspect"])
        .arg(&template)
        .arg("--json")
        .arg("-o")
        .arg(&map));
    let built = dir.join("paper.hwp");
    run(ahwp()
        .args(["paper", "build", "--template"])
        .arg(&template)
        .arg("--map")
        .arg(&map)
        .arg("--from")
        .arg(&manuscript)
        .arg("-o")
        .arg(&built));
    built
}

fn convert(input: &Path, dir: &Path, ext: &str) -> PathBuf {
    let out = dir.join(format!("out.{ext}"));
    run(ahwp().arg("convert").arg(input).arg("-o").arg(&out));
    out
}

fn zip_entry(path: &Path, name: &str) -> String {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

/// Every exported text: (format, text, marker that stands for the picture).
fn exports(input: &Path, dir: &Path) -> Vec<(&'static str, String, &'static str)> {
    let cat = run(ahwp().arg("cat").arg(input).args(["--format", "markdown"]));
    vec![
        (
            "docx",
            zip_entry(&convert(input, dir, "docx"), "word/document.xml"),
            "<w:drawing>",
        ),
        (
            "odt",
            zip_entry(&convert(input, dir, "odt"), "content.xml"),
            "<draw:frame",
        ),
        (
            "md",
            std::fs::read_to_string(convert(input, dir, "md")).unwrap(),
            "![",
        ),
        (
            "html",
            std::fs::read_to_string(convert(input, dir, "html")).unwrap(),
            "<img",
        ),
        ("cat", String::from_utf8(cat.stdout).unwrap(), "!["),
    ]
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn position(format: &str, haystack: &str, needle: &str) -> usize {
    haystack
        .find(needle)
        .unwrap_or_else(|| panic!("{format}: {needle:?} missing in\n{haystack}"))
}

/// AC1, AC2: the figure caption, its English second line and the table caption are written
/// once each, with their numbers, on the side the document stores.
#[test]
fn paper_captions_survive_every_export() {
    let dir = scratch("paper");
    let built = built_paper(&dir);
    let doc = hwp5::read_document(&built).unwrap().document;
    let (picture_side, table_side) = caption_sides(&doc);
    for (format, text, picture_marker) in exports(&built, &dir) {
        for caption in ["처리 흐름", "Processing flow", "실험 결과"] {
            assert_eq!(
                count(&text, caption),
                1,
                "{format}: {caption:?} once in\n{text}"
            );
        }
        assert!(
            text.contains("그림 1"),
            "{format}: figure number in\n{text}"
        );
        assert!(text.contains("표 1"), "{format}: table number in\n{text}");
        let picture = position(format, &text, picture_marker);
        let figure = position(format, &text, "처리 흐름");
        let english = position(format, &text, "Processing flow");
        assert!(
            figure < english,
            "{format}: the English line is the second line"
        );
        assert_eq!(
            figure < picture,
            hwp_model::text::caption_precedes_object(picture_side),
            "{format}: figure caption on the stored side ({picture_side:?})"
        );
        let table = position(format, &text, "첫째");
        let table_caption = position(format, &text, "실험 결과");
        assert_eq!(
            table_caption < table,
            hwp_model::text::caption_precedes_object(table_side),
            "{format}: table caption on the stored side ({table_side:?})"
        );
    }
}

fn caption_sides(doc: &Document) -> (CaptionSide, CaptionSide) {
    let mut picture = None;
    let mut table = None;
    for para in doc.sections.iter().flat_map(|s| &s.paragraphs) {
        for control in &para.controls {
            match control {
                Control::Picture(p) => picture = picture.or(p.caption.as_ref().map(|c| c.side)),
                Control::Table(t) => table = table.or(t.caption.as_ref().map(|c| c.side)),
                _ => {}
            }
        }
    }
    (
        picture.expect("picture caption"),
        table.expect("table caption"),
    )
}

// ---- variants of the built paper: other sides, inline placement, a cell, native numbers ----

fn text(s: &str) -> Vec<HwpChar> {
    s.chars().map(HwpChar::Text).collect()
}

fn flip(side: CaptionSide) -> CaptionSide {
    if hwp_model::text::caption_precedes_object(side) {
        CaptionSide::Bottom
    } else {
        CaptionSide::Top
    }
}

/// Appends ` NATIVE` and a native table number control (atno kind 4) storing 7 to the first
/// caption paragraph: the exporters print no text for the control, so the number comes from
/// the shared caption text rule.
fn add_native_number(caption: &mut Caption) {
    let para = &mut caption.paragraphs[0];
    let index = para.controls.len() as u32;
    para.chars.extend(text(" NATIVE "));
    para.chars.push(HwpChar::ExtCtrl {
        code: 18,
        ctrl_id: *b"atno",
        payload: vec![0; 12],
        ctrl_index: Some(index),
    });
    para.controls
        .push(Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"atno",
            data: vec![4, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0],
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
        }));
    para.line_segs.clear();
}

/// The built paper with both caption sides flipped and text runs around the picture; with
/// `cell_picture`, also a copy of the captioned picture (caption `CELL_PICTURE`) inside the
/// table's first cell, which turns a Markdown pipe table into an HTML one.
fn variant(doc: &mut Document, cell_picture: bool) {
    let mut picture_copy = None;
    for para in doc.sections.iter_mut().flat_map(|s| &mut s.paragraphs) {
        let Some(index) = para
            .controls
            .iter()
            .position(|c| matches!(c, Control::Picture(p) if p.caption.is_some()))
        else {
            continue;
        };
        if let Control::Picture(p) = &mut para.controls[index] {
            let caption = p.caption.as_mut().unwrap();
            caption.side = flip(caption.side);
            let mut copy = p.clone();
            let copy_caption = copy.caption.as_mut().unwrap();
            copy_caption.side = CaptionSide::Bottom;
            copy_caption.paragraphs = vec![Paragraph {
                chars: text("CELL_PICTURE"),
                controls: Vec::new(),
                line_segs: Vec::new(),
                ..copy_caption.paragraphs[0].clone()
            }];

            picture_copy = Some(copy);
        }
        let at = para
            .chars
            .iter()
            .position(|c| matches!(c, HwpChar::ExtCtrl { ctrl_index: Some(i), .. } if *i as usize == index))
            .expect("picture anchor");
        para.chars.splice(at..at, text("RUN_BEFORE "));
        let after = at + "RUN_BEFORE ".chars().count() + 1;
        para.chars.splice(after..after, text(" RUN_AFTER"));
        para.char_shape_runs.truncate(1);
        para.line_segs.clear();
    }
    let picture_copy = picture_copy.expect("captioned picture");
    let anchor = doc
        .sections
        .iter()
        .flat_map(|s| &s.paragraphs)
        .find_map(|p| {
            p.chars.iter().find_map(|c| match c {
                HwpChar::ExtCtrl {
                    ctrl_index: Some(i),
                    ..
                } if matches!(p.controls.get(*i as usize), Some(Control::Picture(_))) => {
                    Some(c.clone())
                }
                _ => None,
            })
        })
        .unwrap();
    for para in doc.sections.iter_mut().flat_map(|s| &mut s.paragraphs) {
        for control in &mut para.controls {
            if let Control::Table(t) = control
                && let Some(caption) = t.caption.as_mut()
            {
                add_native_number(caption);
                caption.side = flip(caption.side);
                if !cell_picture {
                    continue;
                }
                let cell = &mut t.cells[0].paragraphs[0];
                let index = cell.controls.len() as u32;
                let HwpChar::ExtCtrl {
                    code,
                    ctrl_id,
                    payload,
                    ..
                } = anchor.clone()
                else {
                    unreachable!()
                };
                cell.chars.push(HwpChar::ExtCtrl {
                    code,
                    ctrl_id,
                    payload,
                    ctrl_index: Some(index),
                });
                cell.controls.push(Control::Picture(picture_copy.clone()));
                cell.line_segs.clear();
            }
        }
    }
}

/// Sides flipped from the built paper (so GFM gets a caption below its table when the paper
/// stores it above, and the reverse), a picture between text runs, a captioned picture inside
/// a table cell, and native caption numbers: every caption once, on its side, numbered.
#[test]
fn caption_sides_inline_pictures_and_cells_survive_every_export() {
    for cell_picture in [false, true] {
        check_variant(cell_picture);
    }
}

fn check_variant(cell_picture: bool) {
    let dir = scratch(&format!("variant-{cell_picture}"));
    let built = built_paper(&dir);
    let mut doc = hwp5::read_document(&built).unwrap().document;
    variant(&mut doc, cell_picture);
    let (picture_side, table_side) = caption_sides(&doc);
    let input = dir.join("variant.hwpx");
    hwpx::write_document(&doc, &input).unwrap();
    for (format, text, picture_marker) in exports(&input, &dir) {
        let format = format!("{format} (cell picture: {cell_picture})");
        let format = format.as_str();
        let cell_count = usize::from(cell_picture);
        for caption in ["처리 흐름", "Processing flow", "실험 결과"] {
            assert_eq!(
                count(&text, caption),
                1,
                "{format}: {caption:?} once in\n{text}"
            );
        }
        assert_eq!(count(&text, "CELL_PICTURE"), cell_count, "{format}\n{text}");
        assert_eq!(
            count(&text, "NATIVE 7"),
            1,
            "{format}: native number\n{text}"
        );
        assert!(
            text.contains("그림 1"),
            "{format}: figure number in\n{text}"
        );
        assert!(text.contains("표 1"), "{format}: table number in\n{text}");
        let figure = position(format, &text, "처리 흐름");
        let (run_before, run_after) = (
            position(format, &text, "RUN_BEFORE"),
            position(format, &text, "RUN_AFTER"),
        );
        assert!(run_before < run_after, "{format}: text runs stay in order");
        if hwp_model::text::caption_precedes_object(picture_side) {
            assert!(
                figure < run_before,
                "{format}: a Top caption precedes the paragraph"
            );
        } else {
            assert!(
                run_after < figure,
                "{format}: a Bottom caption follows the paragraph"
            );
        }
        assert!(
            position(format, &text, picture_marker) < position(format, &text, "RUN_AFTER"),
            "{format}: the picture stays between the runs"
        );
        let table = position(format, &text, "첫째");
        let table_caption = position(format, &text, "실험 결과");
        assert_eq!(
            table_caption < table,
            hwp_model::text::caption_precedes_object(table_side),
            "{format}: table caption on the stored side ({table_side:?})"
        );
        if cell_picture {
            let cell_caption = position(format, &text, "CELL_PICTURE");
            let table_start = table.min(position(format, &text, "관측"));
            assert!(
                table_start < cell_caption && cell_caption < table,
                "{format}: the cell picture's caption stays in its cell, before the next row"
            );
        } else if (format.starts_with("md") || format.starts_with("cat"))
            && !hwp_model::text::caption_precedes_object(table_side)
        {
            // GFM: a caption below is its own paragraph after a blank line, not a table row.
            let line_start = text[..table_caption].rfind('\n').map_or(0, |i| i + 1);
            assert!(
                text[..line_start].ends_with("\n\n"),
                "{format}: blank line before the caption\n{text}"
            );
            let line = text[line_start..].lines().next().unwrap();
            assert!(!line.contains('|'), "{format}: not a table row: {line}");
        }
    }
}
