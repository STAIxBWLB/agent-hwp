//! Rule B20 (#633): floating-picture text wrap across HWP5 and HWPX.
//!
//! Hancom writes the wrap in HWP5 object-common attribute bits 21-23 as 0 SQUARE,
//! 1 TOP_AND_BOTTOM, 2 BEHIND_TEXT, 3 IN_FRONT_OF_TEXT. Each code was read from a Hancom-saved
//! `.hwp` and paired with the HWPX `textWrap` of the same object in its `.hwpx` save
//! (TOP_AND_BOTTOM also from a genuine pair). TIGHT, THROUGH and HWP5 codes 4-7 have no measured
//! counterpart: crossing formats they become a measured mode and a `text_wrap_unrepresentable`
//! loss, never a silent change, except the HWP5 writer's own placement-less default.
//! The documents here are synthetic; nothing depends on fonts or local fixtures.

use std::path::PathBuf;
use std::process::Command;

use hwp_model::{
    BinRef, BinStream, BorderFillId, Caption, CaptionDirection, CaptionSide, Cell, Control,
    Document, GenericControl, GsoPlacement, HwpChar, HwpUnit, Paragraph, ParagraphList, Picture,
    PreservationCode, ShapeGeom, ShapeKind, Table, TextWrap,
};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hwp-cli-text-wrap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// A real 1x1 PNG so both writers keep the picture.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 13, 0x49, 0x44, 0x41, 0x54,
    0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x0B, 0x7C, 0x45, 0x8F, 0, 0,
    0, 0, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn picture(wrap: Option<TextWrap>) -> Picture {
    Picture {
        common_data: Vec::new(),
        width: HwpUnit(2000),
        height: HwpUnit(2000),
        treat_as_char: false,
        z_order: 0,
        vert_offset: 1000,
        horz_offset: 1500,
        description: None,
        crop: None,
        flip: 0,
        rotation: None,
        brightness: 0,
        contrast: 0,
        effect_flags: 0,
        effects_raw: Vec::new(),
        placement: wrap.map(|text_wrap| GsoPlacement {
            vert_rel_to: 1,
            horz_rel_to: 1,
            vert_align: 0,
            horz_align: 0,
            text_wrap,
            ..Default::default()
        }),
        caption: None,
        bin_ref: BinRef::ItemRef("wrap-image".to_string()),
        extras: Vec::new(),
    }
}

fn push_control(para: &mut Paragraph, code: u16, ctrl_id: [u8; 4], control: Control) {
    let mut payload = vec![0u8; 12];
    let mut reversed = ctrl_id;
    reversed.reverse();
    payload[..4].copy_from_slice(&reversed);
    para.chars.push(HwpChar::ExtCtrl {
        code,
        ctrl_id,
        payload,
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(control);
}

fn picture_paragraph(wrap: Option<TextWrap>) -> Paragraph {
    let mut para = Paragraph::default();
    push_control(&mut para, 11, *b"gso ", Control::Picture(picture(wrap)));
    para
}

fn cell(paragraphs: Vec<Paragraph>) -> Cell {
    Cell {
        list_attr: 0,
        col: 0,
        row: 0,
        col_span: 1,
        row_span: 1,
        width: HwpUnit(20000),
        height: HwpUnit(10000),
        margins: [141; 4],
        border_fill: BorderFillId(1),
        header_tail: Vec::new(),
        paragraphs,
    }
}

fn table(paragraphs: Vec<Paragraph>, caption: Option<Caption>) -> Table {
    Table {
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: true,
            vert_rel_to: 2,
            horz_rel_to: 3,
            ..Default::default()
        }),
        attr: 1,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [141; 4],
        row_cell_counts: vec![1],
        border_fill: BorderFillId(1),
        table_tail: Vec::new(),
        cells: vec![cell(paragraphs)],
        caption,
        extras: Vec::new(),
    }
}

fn generic(ctrl_id: [u8; 4], data: Vec<u8>, paragraphs: Vec<Paragraph>) -> GenericControl {
    GenericControl {
        ctrl_id,
        data,
        paragraph_lists: vec![ParagraphList {
            header_data: Vec::new(),
            paragraphs,
        }],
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

/// Where the picture sits: in the body, a table cell, a text box, a header, or a table caption.
#[derive(Clone, Copy, Debug)]
enum Site {
    Body,
    Cell,
    TextBox,
    Header,
    Caption,
}

const SITES: [Site; 5] = [
    Site::Body,
    Site::Cell,
    Site::TextBox,
    Site::Header,
    Site::Caption,
];

fn document(site: Site, wrap: Option<TextWrap>) -> Document {
    let mut doc = hwp_convert::from_markdown("anchor\n");
    doc.bin_streams.push(BinStream {
        name: "wrap-image".to_string(),
        data: PNG.to_vec(),
    });
    let para = &mut doc.sections[0].paragraphs[0];
    match site {
        Site::Body => push_control(para, 11, *b"gso ", Control::Picture(picture(wrap))),
        Site::Cell => push_control(
            para,
            11,
            *b"tbl ",
            Control::Table(table(vec![picture_paragraph(wrap)], None)),
        ),
        Site::TextBox => {
            // The HWPX reader names a text box by its element (`hp:rect`).
            let mut g = generic(*b"rect", Vec::new(), vec![picture_paragraph(wrap)]);
            g.gso_shapes.push(ShapeGeom {
                kind: ShapeKind::Rect,
                x: 0,
                y: 0,
                w: 30_000,
                h: 15_000,
                points: Vec::new(),
                fill: 0xFFFF_FFFF,
                fill_gradient: None,
                border_color: 0,
                border_width: 0,
                round_ratio: 0,
                border_style: 0,
                arrow_start: 0,
                arrow_end: 0,
                anchored: true,
                description: None,
                image_fill_dropped: false,
                text_margins: Some([283; 4]),
            });
            push_control(para, 11, *b"gso ", Control::Generic(g));
        }
        Site::Header => {
            let mut data = 0u32.to_le_bytes().to_vec();
            data.extend_from_slice(&0u32.to_le_bytes());
            push_control(
                para,
                16,
                *b"head",
                Control::Generic(generic(*b"head", data, vec![picture_paragraph(wrap)])),
            );
        }
        Site::Caption => push_control(
            para,
            11,
            *b"tbl ",
            Control::Table(table(
                vec![Paragraph::default()],
                Some(Caption {
                    side: CaptionSide::Bottom,
                    direction: CaptionDirection::Horizontal,
                    gap: 850,
                    width: None,
                    last_width: 0,
                    paragraphs: vec![picture_paragraph(wrap)],
                }),
            )),
        ),
    }
    doc
}

/// Every picture in a document, depth first through cells, lists and captions.
fn pictures(doc: &Document) -> Vec<Picture> {
    fn walk(paragraphs: &[Paragraph], out: &mut Vec<Picture>) {
        for control in paragraphs.iter().flat_map(|p| &p.controls) {
            match control {
                Control::Picture(p) => out.push(p.clone()),
                Control::Table(t) => {
                    for c in &t.cells {
                        walk(&c.paragraphs, out);
                    }
                    if let Some(c) = &t.caption {
                        walk(&c.paragraphs, out);
                    }
                }
                Control::Generic(g) => {
                    for l in &g.paragraph_lists {
                        walk(&l.paragraphs, out);
                    }
                    if let Some(c) = &g.caption {
                        walk(&c.paragraphs, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for s in &doc.sections {
        walk(&s.paragraphs, &mut out);
    }
    out
}

fn the_picture(doc: &Document, site: Site) -> Picture {
    let found = pictures(doc);
    assert_eq!(found.len(), 1, "{site:?}: exactly one picture must survive");
    found.into_iter().next().unwrap()
}

fn wrap_losses(report: &hwp_model::WriteReport) -> usize {
    report
        .preservation
        .events
        .iter()
        .filter(|e| e.code == PreservationCode::TextWrapUnrepresentable)
        .map(|e| e.count)
        .sum()
}

fn attr(pic: &Picture) -> u32 {
    let b = &pic.common_data;
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn to_hwp(doc: &Document, name: &str) -> (Document, hwp_model::WriteReport) {
    let out = temp(name);
    let report =
        hwp5::write::write_document_with_report(doc, &out, &hwp5::WriteOptions::default()).unwrap();
    (hwp5::read_document(&out).unwrap().document, report)
}

fn to_hwpx(doc: &Document, name: &str) -> (Document, hwp_model::WriteReport) {
    let out = temp(name);
    let report = hwpx::write::write_document_with_report(doc, &out).unwrap();
    (hwpx::read_document(&out).unwrap().document, report)
}

/// The four measured modes cross HWPX -> HWP5 -> HWPX unchanged and losslessly, in Hancom's
/// codes, wherever the picture sits.
#[test]
fn the_four_measured_wraps_cross_formats_in_hancom_codes() {
    for site in SITES {
        for (wrap, code, name) in [
            (TextWrap::Square, 0u32, "SQUARE"),
            (TextWrap::TopAndBottom, 1, "TOP_AND_BOTTOM"),
            (TextWrap::BehindText, 2, "BEHIND_TEXT"),
            (TextWrap::InFrontOfText, 3, "IN_FRONT_OF_TEXT"),
        ] {
            let tag = format!("{site:?}-{name}");
            let (from_hwpx, r1) = to_hwpx(&document(site, Some(wrap)), &format!("{tag}-a.hwpx"));
            assert_eq!(wrap_losses(&r1), 0, "{tag}: HWPX write");
            let (hwp, r2) = to_hwp(&from_hwpx, &format!("{tag}.hwp"));
            assert_eq!(wrap_losses(&r2), 0, "{tag}: HWPX -> HWP5");
            let pic = the_picture(&hwp, site);
            assert_eq!(
                (attr(&pic) >> 21) & 0x7,
                code,
                "{tag}: HWP5 code (attr {:#010x})",
                attr(&pic)
            );
            assert_eq!(
                pic.placement.as_ref().map(|p| p.text_wrap),
                Some(wrap),
                "{tag}"
            );
            let (back, r3) = to_hwpx(&hwp, &format!("{tag}-b.hwpx"));
            assert_eq!(wrap_losses(&r3), 0, "{tag}: HWP5 -> HWPX");
            assert_eq!(
                the_picture(&back, site).placement.map(|p| p.text_wrap),
                Some(wrap),
                "{tag}: back in HWPX"
            );
        }
    }
}

/// HWPX TIGHT and THROUGH have no measured HWP5 code. Written to HWP5 they become SQUARE (what
/// Hancom stored for both on save), keep their relations and offsets, and are reported.
#[test]
fn tight_and_through_become_square_in_hwp5_and_are_reported() {
    for site in SITES {
        for wrap in [TextWrap::Tight, TextWrap::Through] {
            let tag = format!("{site:?}-{wrap:?}");
            let (from_hwpx, r1) = to_hwpx(&document(site, Some(wrap)), &format!("{tag}-a.hwpx"));
            assert_eq!(
                wrap_losses(&r1),
                0,
                "{tag}: same-format HWPX keeps the name"
            );
            assert_eq!(
                the_picture(&from_hwpx, site).placement.map(|p| p.text_wrap),
                Some(wrap),
                "{tag}: HWPX keeps it"
            );
            let (hwp, report) = to_hwp(&from_hwpx, &format!("{tag}.hwp"));
            assert_eq!(wrap_losses(&report), 1, "{tag}: reported once");
            let pic = the_picture(&hwp, site);
            assert_eq!((attr(&pic) >> 21) & 0x7, 0, "{tag}: written as SQUARE");
            let p = pic.placement.expect("placement");
            assert_eq!(
                (
                    p.vert_rel_to,
                    p.horz_rel_to,
                    pic.vert_offset,
                    pic.horz_offset
                ),
                (1, 1, 1000, 1500),
                "{tag}: relations and offsets kept"
            );
        }
    }
}

/// An HWP5 wrap code 4-7 has no measured meaning. Written to HWPX it becomes IN_FRONT_OF_TEXT
/// (main's stamp), keeps its relations and offsets, and is reported. The HWP5 writer's own
/// placement-less default word is not reported: main wrote it the same way.
#[test]
fn unmeasured_hwp5_codes_become_in_front_of_text_in_hwpx_and_are_reported() {
    for site in SITES {
        // Our own default (code 5): no placement in, exactly 0x04aa4310 out, no loss.
        let (hwp, _) = to_hwp(&document(site, None), &format!("{site:?}-default.hwp"));
        let pic = the_picture(&hwp, site);
        assert_eq!(attr(&pic), hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR);
        assert_eq!(
            pic.placement.as_ref().map(|p| p.text_wrap),
            Some(TextWrap::Hwp5Code(5))
        );
        let (x, report) = to_hwpx(&hwp, &format!("{site:?}-default.hwpx"));
        assert_eq!(
            wrap_losses(&report),
            0,
            "{site:?}: our default is not a loss"
        );
        assert_eq!(
            the_picture(&x, site).placement.map(|p| p.text_wrap),
            Some(TextWrap::InFrontOfText)
        );
        // A foreign code 4-7 (here the same word with PAGE relations, so it is not our default).
        for code in [4u32, 5, 6, 7] {
            let tag = format!("{site:?}-code{code}");
            let mut doc = hwp.clone();
            set_picture_attr(&mut doc, |a| {
                (a & !(0x7 << 21) & !0x318) | (code << 21) | (1 << 3) | (1 << 8)
            });
            let (x, report) = to_hwpx(&doc, &format!("{tag}.hwpx"));
            assert_eq!(wrap_losses(&report), 1, "{tag}: reported once");
            let p = the_picture(&x, site).placement.expect("placement");
            assert_eq!(p.text_wrap, TextWrap::InFrontOfText, "{tag}");
            assert_eq!(
                (p.vert_rel_to, p.horz_rel_to),
                (1, 1),
                "{tag}: relations kept"
            );
        }
    }
}

/// Rewrites the single picture's object-common attribute word and its read placement as an
/// HWP5 reader would see that word.
fn set_picture_attr(doc: &mut Document, f: impl Fn(u32) -> u32) {
    fn walk(paragraphs: &mut [Paragraph], f: &dyn Fn(u32) -> u32) {
        for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
            match control {
                Control::Picture(p) => {
                    let a = f(u32::from_le_bytes([
                        p.common_data[0],
                        p.common_data[1],
                        p.common_data[2],
                        p.common_data[3],
                    ]));
                    p.common_data[..4].copy_from_slice(&a.to_le_bytes());
                    let pl = p.placement.get_or_insert_with(Default::default);
                    pl.vert_rel_to = ((a >> 3) & 0x3) as u8;
                    pl.horz_rel_to = ((a >> 8) & 0x3) as u8;
                    pl.vert_align = ((a >> 5) & 0x7) as u8;
                    pl.horz_align = ((a >> 10) & 0x7) as u8;
                    pl.text_wrap = hwp5::body_text::text_wrap_from_attr(a);
                }
                Control::Table(t) => {
                    for c in &mut t.cells {
                        walk(&mut c.paragraphs, f);
                    }
                    if let Some(c) = &mut t.caption {
                        walk(&mut c.paragraphs, f);
                    }
                }
                Control::Generic(g) => {
                    for l in &mut g.paragraph_lists {
                        walk(&mut l.paragraphs, f);
                    }
                }
                _ => {}
            }
        }
    }
    for s in &mut doc.sections {
        walk(&mut s.paragraphs, &f);
    }
}

fn ahwp() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ahwp"))
}

/// The CLI: a non-strict cross-format convert publishes and names the loss in its output and its
/// loss report; `--strict` refuses before publishing anything.
#[test]
fn convert_reports_an_unmeasured_wrap_and_strict_refuses() {
    let input = temp("cli-tight.hwpx");
    hwpx::write_document(&document(Site::Body, Some(TextWrap::Tight)), &input).unwrap();
    let output = temp("cli-tight.hwp");
    let report_path = temp("cli-tight-loss.json");
    let run = ahwp()
        .args(["convert"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .arg("--loss-report")
        .arg(&report_path)
        .output()
        .unwrap();
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        run.status.success(),
        "non-strict convert must publish: {all}"
    );
    assert!(output.exists(), "non-strict convert must publish");
    assert!(
        all.contains("text_wrap_unrepresentable"),
        "the normal output must name the loss: {all}"
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
    assert!(
        report["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "text_wrap_unrepresentable" && e["count"] == 1),
        "{report}"
    );

    let strict_output = temp("cli-tight-strict.hwp");
    let strict = ahwp()
        .args(["convert"])
        .arg(&input)
        .arg("-o")
        .arg(&strict_output)
        .arg("--strict")
        .output()
        .unwrap();
    assert!(!strict.status.success(), "--strict must refuse");
    assert!(
        String::from_utf8_lossy(&strict.stderr).contains("text_wrap_unrepresentable"),
        "{}",
        String::from_utf8_lossy(&strict.stderr)
    );
    assert!(!strict_output.exists(), "--strict must publish nothing");
}
