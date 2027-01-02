//! Rule B20 (#633): floating-picture text wrap across HWP5 and HWPX.
//!
//! Hancom writes the wrap in HWP5 object-common attribute bits 21-23 as 0 SQUARE,
//! 1 TOP_AND_BOTTOM, 2 BEHIND_TEXT, 3 IN_FRONT_OF_TEXT. Each code was read from a Hancom-saved
//! `.hwp` and paired with the HWPX `textWrap` of the same object in its `.hwpx` save
//! (TOP_AND_BOTTOM also from a genuine pair). TIGHT, THROUGH and HWP5 codes 4-7 have no measured
//! counterpart: crossing formats they become a measured mode and a `text_wrap_unrepresentable`
//! loss, never a silent change, except the HWP5 writer's own placement-less default.
//! The documents here are synthetic; nothing depends on fonts or local fixtures.

#[path = "common/fixture_skip.rs"]
mod fixture_skip;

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

const CAPTION_OBJECT_BIT: u32 = 0x2000_0000;

fn picture(wrap: Option<TextWrap>) -> Picture {
    Picture {
        instance_id: None,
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
        origin: Default::default(),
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
        instance_id: None,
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
                placement: None,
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
                text_vert_align: None,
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
        // Our own default since #696: no placement in, exactly 0x046a4310 (code 3, Hancom's
        // IN_FRONT_OF_TEXT) out; HWPX gets IN_FRONT_OF_TEXT with no loss.
        let (hwp, _) = to_hwp(&document(site, None), &format!("{site:?}-default.hwp"));
        let pic = the_picture(&hwp, site);
        assert_eq!(attr(&pic), 0x046a_4310, "{site:?}: the exact default word");
        assert_eq!(
            pic.placement.as_ref().map(|p| p.text_wrap),
            Some(TextWrap::InFrontOfText)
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
        // A file ahwp wrote before #696 (0x04aa4310, code 5): still our default, not a loss.
        // Raw-backed sites keep their records as read, so only the rewritable sites qualify.
        if matches!(site, Site::Body | Site::Cell) {
            let legacy = legacy_hwp(hwp.clone(), &format!("{site:?}-default.hwp"));
            let pic = the_picture(&legacy, site);
            assert_eq!(attr(&pic), 0x04aa_4310);
            assert_eq!(
                pic.placement.as_ref().map(|p| p.text_wrap),
                Some(TextWrap::Hwp5Code(5))
            );
            let (x, report) = to_hwpx(&legacy, &format!("{site:?}-legacy.hwpx"));
            assert_eq!(
                wrap_losses(&report),
                0,
                "{site:?}: the pre-#696 default is not a loss"
            );
            assert_eq!(
                the_picture(&x, site).placement.map(|p| p.text_wrap),
                Some(TextWrap::InFrontOfText)
            );
        }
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

/// The HWP5 writer's default floating picture as read back from `.hwp`, with or without a
/// description.
fn hwp5_default(name: &str, description: Option<&str>) -> Document {
    let mut doc = document(Site::Body, None);
    if let Some(Control::Picture(p)) = doc.sections[0].paragraphs[0].controls.last_mut() {
        p.description = description.map(str::to_string);
    }
    let (hwp, _) = to_hwp(&doc, name);
    assert_eq!(
        attr(&the_picture(&hwp, Site::Body)),
        hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR,
        "the writer's default since #696"
    );
    // The recognizer covers the word written before #696 (code 5): rewrite it as such a file.
    let hwp = legacy_hwp(hwp, name);
    let pic = the_picture(&hwp, Site::Body);
    assert_eq!(
        attr(&pic),
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    );
    assert!(
        hwp_model::is_hwp5_generated_floating_picture_header(&pic),
        "the HWP5 writer's own default must pass the shared header check"
    );
    hwp
}

#[test]
fn captioned_legacy_floating_header_stays_default_for_hwpx() {
    let mut doc = document(Site::Body, None);
    let picture = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("body picture");
    picture.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 850,
        width: None,
        last_width: 0,
        paragraphs: vec![Paragraph {
            chars: "Legacy caption".chars().map(HwpChar::Text).collect(),
            ..Paragraph::default()
        }],
    });

    let (generated, _) = to_hwp(&doc, "captioned-legacy-source.hwp");
    let mut legacy = generated;
    set_picture_attr(&mut legacy, |_| {
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    });
    let picture = the_picture(&legacy, Site::Body);
    assert_eq!(
        attr(&picture),
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    );
    assert!(picture.caption.is_some());
    assert_eq!(
        attr(&picture) & CAPTION_OBJECT_BIT,
        0,
        "legacy files have the default floating word without the later caption bit"
    );

    let (hwpx, report) = to_hwpx(&legacy, "captioned-legacy-output.hwpx");
    assert_eq!(
        wrap_losses(&report),
        0,
        "a captioned legacy default is still the writer's default, not an unrepresentable wrap"
    );
    assert_eq!(
        the_picture(&hwpx, Site::Body)
            .placement
            .map(|p| p.text_wrap),
        Some(TextWrap::InFrontOfText)
    );
}

/// `hwp` (read from the writer's own `.hwp`) rewritten with the pre-#696 default word, as a file
/// ahwp wrote before #696 reads.
fn legacy_hwp(mut hwp: Document, name: &str) -> Document {
    set_picture_attr(&mut hwp, |word| {
        if word == hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR {
            hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
        } else {
            word
        }
    });
    let path = temp(&format!("legacy-{name}"));
    write_hwp(&hwp, &path);
    let legacy = hwp5::read_document(&path).unwrap().document;
    // AC4 (#696): such a file re-serializes byte for byte.
    let again = temp(&format!("legacy-again-{name}"));
    write_hwp(&legacy, &again);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        std::fs::read(&again).unwrap(),
        "{name}: a pre-#696 file stays byte-identical when re-serialized"
    );
    legacy
}

fn edit_picture(doc: &mut Document, f: &dyn Fn(&mut Picture)) {
    if let Some(Control::Picture(p)) = doc.sections[0].paragraphs[0].controls.last_mut() {
        f(p);
    } else {
        panic!("no body picture");
    }
}

/// One header field to change on our default picture, named for the report.
type HeaderEdit = (&'static str, Box<dyn Fn(&mut Picture)>);

/// Header fields that differ from the HWP5 writer's generated header while the attribute word
/// stays 0x04aa4310. Each name says which field differs.
fn foreign_headers() -> Vec<HeaderEdit> {
    fn set_u32(p: &mut Picture, at: usize, v: u32) {
        p.common_data[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    vec![
        ("nonzero margin", Box::new(|p| p.common_data[24] = 1)),
        (
            "instance ID below the range",
            Box::new(|p| set_u32(p, 32, 0x2fff_ffff)),
        ),
        (
            "instance ID above the range",
            Box::new(|p| set_u32(p, 32, 0x3010_0000)),
        ),
        ("nonzero remaining u32", Box::new(|p| set_u32(p, 36, 1))),
        (
            "wrong description length",
            Box::new(|p| p.common_data[40] = 1),
        ),
        (
            "wrong description text",
            Box::new(|p| {
                let n = p.common_data.len();
                p.common_data[n - 2] ^= 1;
            }),
        ),
        (
            "trailing bytes",
            Box::new(|p| p.common_data.extend_from_slice(&[0, 0])),
        ),
        ("vertical offset differs", Box::new(|p| p.vert_offset += 1)),
        (
            "horizontal offset differs",
            Box::new(|p| p.horz_offset += 1),
        ),
        ("width differs", Box::new(|p| p.width.0 += 1)),
        ("height differs", Box::new(|p| p.height.0 += 1)),
        ("z-order differs", Box::new(|p| p.z_order += 1)),
        ("short header", Box::new(|p| p.common_data.truncate(20))),
        ("only the word", Box::new(|p| p.common_data.truncate(4))),
    ]
}

/// Rule B20 (#633): HWPX output exempts only the HWP5 writer's exact generated header from the
/// wrap loss. The same word with any other header field is reported once, and a short header
/// does not panic.
#[test]
fn only_the_exact_generated_header_is_exempt_from_the_wrap_loss() {
    for description in [None, Some("대체 설명")] {
        let hwp = hwp5_default(
            &format!("hdr-default-{}.hwp", description.is_some()),
            description,
        );
        let (x, report) = to_hwpx(&hwp, &format!("hdr-default-{}.hwpx", description.is_some()));
        assert_eq!(
            wrap_losses(&report),
            0,
            "exact default ({description:?}) is no loss"
        );
        assert_eq!(
            the_picture(&x, Site::Body).placement.map(|p| p.text_wrap),
            Some(TextWrap::InFrontOfText)
        );
        for (what, mutate) in foreign_headers() {
            let mut doc = hwp.clone();
            edit_picture(&mut doc, &*mutate);
            assert!(
                !hwp_model::is_hwp5_generated_floating_picture_header(&the_picture(
                    &doc,
                    Site::Body
                )),
                "{what}: must not pass the header check"
            );
            let (_, report) = to_hwpx(&doc, &format!("hdr-{what}-{}.hwpx", description.is_some()));
            assert_eq!(
                wrap_losses(&report),
                1,
                "{what} ({description:?}): same word, foreign header must be reported once"
            );
        }
    }
    // Changed extras keep the header: still the HWPX default (extras do not carry the wrap).
    let mut doc = hwp5_default("hdr-extras.hwp", None);
    edit_picture(&mut doc, &|p| {
        p.extras.push(hwp_model::OpaqueRecord {
            tag: 0x4c,
            data: vec![1, 2, 3],
            children: Vec::new(),
        })
    });
    let (_, report) = to_hwpx(&doc, "hdr-extras.hwpx");
    assert_eq!(
        wrap_losses(&report),
        0,
        "changed extras alone are not a wrap loss in HWPX"
    );
}

fn run(args: &[&std::ffi::OsStr]) -> (bool, String) {
    let out = ahwp().args(args).output().unwrap();
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

/// Rule B20 (#633), through the CLI from `.hwp` to `.hwpx`: our exact default converts with
/// and without `--strict`, and `edit --verify` accepts it; a same-word foreign header is
/// reported by convert, refused by `convert --strict`, and refused by `edit` before
/// publishing.
#[test]
fn cli_hwp_to_hwpx_accepts_the_exact_default_and_refuses_a_foreign_header() {
    for description in [None, Some("대체 설명")] {
        let tag = if description.is_some() {
            "desc"
        } else {
            "nodesc"
        };
        let input = temp(&format!("cli-default-{tag}.hwp"));
        hwp5::write::write_document_with_report(
            &hwp5_default(&format!("cli-default-src-{tag}.hwp"), description),
            &input,
            &hwp5::WriteOptions::default(),
        )
        .unwrap();
        for strict in [false, true] {
            let out = temp(&format!("cli-default-{tag}-{strict}.hwpx"));
            let mut args: Vec<&std::ffi::OsStr> = vec![
                "convert".as_ref(),
                input.as_ref(),
                "-o".as_ref(),
                out.as_ref(),
            ];
            if strict {
                args.push("--strict".as_ref());
            }
            let (ok, all) = run(&args);
            assert!(ok, "{tag} strict={strict}: default must convert: {all}");
            assert!(!all.contains("text_wrap_unrepresentable"), "{tag}: {all}");
        }
        let out = temp(&format!("cli-default-{tag}-edit.hwpx"));
        let (ok, all) = run(&[
            "edit".as_ref(),
            input.as_ref(),
            "-o".as_ref(),
            out.as_ref(),
            "--set-meta".as_ref(),
            "title=probe".as_ref(),
            "--verify".as_ref(),
        ]);
        assert!(
            ok,
            "{tag}: edit --verify .hwp -> .hwpx must accept our default: {all}"
        );
        assert!(out.exists());
    }

    // Same word, nonzero margin: not our default.
    let mut doc = hwp5_default("cli-foreign-src.hwp", None);
    edit_picture(&mut doc, &|p| p.common_data[24] = 1);
    let input = temp("cli-foreign.hwp");
    hwp5::write::write_document_with_report(&doc, &input, &hwp5::WriteOptions::default()).unwrap();
    let reread = the_picture(&hwp5::read_document(&input).unwrap().document, Site::Body);
    assert_eq!(
        attr(&reread),
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    );
    assert!(!hwp_model::is_hwp5_generated_floating_picture_header(
        &reread
    ));

    let out = temp("cli-foreign.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
    ]);
    assert!(ok, "non-strict convert publishes: {all}");
    assert!(
        all.contains("text_wrap_unrepresentable"),
        "the loss must be shown: {all}"
    );

    let out = temp("cli-foreign-strict.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(
        !ok && all.contains("text_wrap_unrepresentable"),
        "--strict refuses: {all}"
    );
    assert!(!out.exists(), "--strict publishes nothing");

    let out = temp("cli-foreign-edit.hwpx");
    let (ok, all) = run(&[
        "edit".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--set-meta".as_ref(),
        "title=probe".as_ref(),
    ]);
    assert!(
        !ok && all.contains("text_wrap_unrepresentable"),
        "edit refuses: {all}"
    );
    assert!(!out.exists(), "edit publishes nothing");
}

fn write_hwp(doc: &Document, path: &std::path::Path) {
    hwp5::write::write_document_with_report(doc, path, &hwp5::WriteOptions::default()).unwrap();
}

fn instance_id(pic: &Picture) -> u32 {
    let b = &pic.common_data;
    u32::from_le_bytes([b[32], b[33], b[34], b[35]])
}

/// A primary input whose only object is an IN_FRONT_OF_TEXT (code 3) picture with this instance
/// ID, so merge numbers the second input's objects from `id + 1` and the primary itself can
/// never cause a wrap loss. Written through the HWP5 writer, so the reader sees code 3 in both
/// the word and the placement.
fn primary_with_object_id(id: u32, name: &str) -> PathBuf {
    let (mut doc, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::InFrontOfText)),
        &format!("{name}-seed.hwp"),
    );
    edit_picture(&mut doc, &|p| {
        p.common_data[32..36].copy_from_slice(&id.to_le_bytes())
    });
    let path = temp(&format!("{name}.hwp"));
    write_hwp(&doc, &path);
    let reread = hwp5::read_document(&path).unwrap().document;
    let pic = the_picture(&reread, Site::Body);
    assert_eq!(instance_id(&pic), id);
    assert_eq!((attr(&pic) >> 21) & 0x7, 3, "primary picture is code 3");
    assert_eq!(
        pic.placement.map(|p| p.text_wrap),
        Some(TextWrap::InFrontOfText)
    );
    let (_, report) = to_hwpx(&reread, &format!("{name}-alone.hwpx"));
    assert_eq!(
        wrap_losses(&report),
        0,
        "the primary alone has no wrap loss"
    );
    path
}

fn loss_codes(report: &std::path::Path) -> Vec<(String, u64)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["code"].as_str().unwrap().to_string(),
                e["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn count_of(codes: &[(String, u64)], code: &str) -> u64 {
    codes
        .iter()
        .filter(|(c, _)| c == code)
        .map(|(_, n)| n)
        .sum()
}

/// Rule B20 (#633): merge renumbers the second input's objects from the primary's maximum
/// ID + 1. When that moves our default stamp's instance ID out of the generated range, its
/// header no longer proves it is our default, so HWPX output reports the wrap. This is a
/// deliberate behaviour change: a merge to .hwp followed by a convert to .hwpx used to report
/// nothing for this picture. An ID that stays in range is still exempt.
#[test]
fn merge_moving_the_default_id_out_of_range_reports_the_wrap_in_hwpx() {
    let second = temp("merge-second.hwp");
    write_hwp(&hwp5_default("merge-second-src.hwp", None), &second);
    let second_doc = hwp5::read_document(&second).unwrap().document;
    assert!(hwp_model::is_hwp5_generated_floating_picture_header(
        &the_picture(&second_doc, Site::Body)
    ));
    let (_, report) = to_hwpx(&second_doc, "merge-second-alone.hwpx");
    assert_eq!(
        wrap_losses(&report),
        0,
        "the second input alone has no wrap loss"
    );

    // Direct merge to .hwpx, primary max ID below the range.
    let low = primary_with_object_id(0x0000_0010, "merge-low");
    let out = temp("merge-direct.hwpx");
    let report = temp("merge-direct-loss.json");
    let (ok, all) = run(&[
        "merge".as_ref(),
        low.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "non-strict merge publishes: {all}");
    let codes = loss_codes(&report);
    assert!(
        count_of(&codes, "gso_object_id_renumbered") >= 1,
        "{codes:?}"
    );
    assert_eq!(
        count_of(&codes, "text_wrap_unrepresentable"),
        1,
        "only the renumbered stamp is reported: {codes:?}"
    );
    let merged = pictures(&hwpx::read_document(&out).unwrap().document);
    assert_eq!(merged.len(), 2, "both pictures are merged");
    assert!(
        merged
            .iter()
            .all(|p| p.placement.as_ref().map(|p| p.text_wrap) == Some(TextWrap::InFrontOfText))
    );
    let out = temp("merge-direct-strict.hwpx");
    let (ok, all) = run(&[
        "merge".as_ref(),
        low.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(!ok, "--strict merge refuses: {all}");
    assert!(!out.exists(), "--strict merge publishes nothing");

    // Merge to .hwp, then convert/edit to .hwpx.
    let m = temp("merge-two-step.hwp");
    let (ok, all) = run(&[
        "merge".as_ref(),
        low.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        m.as_ref(),
    ]);
    assert!(ok, "merge to .hwp publishes: {all}");
    let merged = pictures(&hwp5::read_document(&m).unwrap().document);
    assert_eq!(merged.len(), 2);
    let moved = merged
        .iter()
        .find(|p| instance_id(p) == 0x0000_0011)
        .expect("the second input's picture renumbered to primary max + 1");
    assert_eq!(
        attr(moved),
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    );
    assert!(!hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.contains(&instance_id(moved)));
    let out = temp("merge-two-step.hwpx");
    let report = temp("merge-two-step-loss.json");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "plain convert publishes: {all}");
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        1,
        "only the renumbered stamp is reported"
    );
    let out = temp("merge-two-step-strict.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(!ok && all.contains("text_wrap_unrepresentable"), "{all}");
    assert!(!out.exists());
    let out = temp("merge-two-step-edit.hwpx");
    let (ok, all) = run(&[
        "edit".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--set-meta".as_ref(),
        "title=probe".as_ref(),
    ]);
    assert!(!ok && all.contains("text_wrap_unrepresentable"), "{all}");
    assert!(!out.exists());

    // Primary max keeps the new ID inside the range: still our default, no wrap loss.
    let inside = primary_with_object_id(0x3000_0100, "merge-inside");
    let m = temp("merge-inside-merged.hwp");
    let (ok, all) = run(&[
        "merge".as_ref(),
        inside.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        m.as_ref(),
    ]);
    assert!(ok, "{all}");
    let merged = pictures(&hwp5::read_document(&m).unwrap().document);
    assert_eq!(merged.len(), 2);
    assert!(
        merged.iter().any(|p| instance_id(p) == 0x3000_0101
            && attr(p) == hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR),
        "the second picture is renumbered to primary max + 1, inside the range"
    );
    let out = temp("merge-inside-merged.hwpx");
    let report = temp("merge-inside-loss.json");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "{all}");
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        0,
        "an in-range renumbered ID is still our default"
    );
}

/// Rule B20 (#633): merge numbering never makes a foreign header pass the stamp check. A
/// second input whose picture is our default header except for an out-of-range instance ID
/// would get primary max + 1 = 0x3000_0101 on main and then pass as our own stamp, hiding its
/// code-5 wrap loss. Merge jumps past the generated range instead, so the loss is still
/// reported, directly and after a merge to `.hwp`. Each step is a separate command.
#[test]
fn merge_never_hides_a_foreign_header_in_the_generated_range() {
    let mut foreign = hwp5_default("foreign-merge-src.hwp", None);
    edit_picture(&mut foreign, &|p| {
        p.common_data[32..36].copy_from_slice(&0x10u32.to_le_bytes())
    });
    let second = temp("foreign-merge-second.hwp");
    write_hwp(&foreign, &second);
    let reread = hwp5::read_document(&second).unwrap().document;
    assert!(!hwp_model::is_hwp5_generated_floating_picture_header(
        &the_picture(&reread, Site::Body)
    ));
    let inside = primary_with_object_id(0x3000_0100, "foreign-merge-inside");

    // Direct merge to .hwpx (not --strict: that already refuses gso_object_id_renumbered).
    let out = temp("foreign-merge-direct.hwpx");
    let report = temp("foreign-merge-direct-loss.json");
    let (ok, all) = run(&[
        "merge".as_ref(),
        inside.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "{all}");
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        1,
        "the foreign header's wrap loss is reported"
    );

    // Merge to .hwp, then a plain convert reports it, strict convert and edit refuse.
    let m = temp("foreign-merge-merged.hwp");
    let (ok, all) = run(&[
        "merge".as_ref(),
        inside.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        m.as_ref(),
    ]);
    assert!(ok, "{all}");
    let merged = pictures(&hwp5::read_document(&m).unwrap().document);
    assert!(
        merged
            .iter()
            .all(
                |p| !hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.contains(&instance_id(p))
                    || instance_id(p) == 0x3000_0100
            ),
        "the foreign picture is not numbered into the range"
    );
    let out = temp("foreign-merge-plain.hwpx");
    let report = temp("foreign-merge-plain-loss.json");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "{all}");
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        1
    );
    let out = temp("foreign-merge-strict.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(!ok && all.contains("text_wrap_unrepresentable"), "{all}");
    assert!(!out.exists());
    let out = temp("foreign-merge-edit.hwpx");
    let (ok, all) = edit_to(&m, &out);
    assert!(!ok && all.contains("text_wrap_unrepresentable"), "{all}");
    assert!(!out.exists());
}

/// A primary with no image whose only object is a table holding this common instance ID, so
/// merge numbers a later input's objects from `id + 1` and the merged file needs no second
/// image.
fn primary_with_table_id(id: u32, name: &str) -> PathBuf {
    let mut doc = hwp_convert::from_markdown("primary\n");
    let para = &mut doc.sections[0].paragraphs[0];
    push_control(
        para,
        11,
        *b"tbl ",
        Control::Table(table(vec![Paragraph::default()], None)),
    );
    let seed = temp(&format!("{name}-seed.hwp"));
    write_hwp(&doc, &seed);
    let mut doc = hwp5::read_document(&seed).unwrap().document;
    for c in &mut doc.sections[0].paragraphs[0].controls {
        if let Control::Table(t) = c {
            t.common_data[32..36].copy_from_slice(&id.to_le_bytes());
        }
    }
    let path = temp(&format!("{name}.hwp"));
    write_hwp(&doc, &path);
    let reread = hwp5::read_document(&path).unwrap().document;
    assert!(reread.bin_streams.is_empty(), "the primary holds no image");
    path
}

/// Rule B20 (#633): our own stamp renumbered inside the range stays our default, directly and
/// after a merge to `.hwp`: no wrap loss, and strict convert and edit to `.hwpx` succeed and
/// publish.
#[test]
fn merge_keeps_our_stamp_recognized_while_it_stays_in_range() {
    let second = temp("stamp-merge-second.hwp");
    write_hwp(&hwp5_default("stamp-merge-second-src.hwp", None), &second);
    let inside = primary_with_table_id(0x3000_0100, "stamp-merge-inside");
    let out = temp("stamp-merge-direct.hwpx");
    let report = temp("stamp-merge-direct-loss.json");
    let (ok, all) = run(&[
        "merge".as_ref(),
        inside.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--loss-report".as_ref(),
        report.as_ref(),
    ]);
    assert!(ok, "{all}");
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        0
    );
    let m = temp("stamp-merge-merged.hwp");
    let (ok, all) = run(&[
        "merge".as_ref(),
        inside.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        m.as_ref(),
    ]);
    assert!(ok, "{all}");
    let merged = pictures(&hwp5::read_document(&m).unwrap().document);
    assert_eq!(merged.len(), 1);
    assert_eq!(
        instance_id(&merged[0]),
        0x3000_0101,
        "renumbered inside the range"
    );
    let out = temp("stamp-merge-strict.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        m.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(
        ok && out.exists(),
        "strict convert accepts our stamp: {all}"
    );
    let out = temp("stamp-merge-edit.hwpx");
    let (ok, all) = edit_to(&m, &out);
    assert!(ok && out.exists(), "edit accepts our stamp: {all}");
}

const WRAP_ADVICE: &str = "해결: 그림이나 표의 본문 배치 방식";
const CONVERT_HINT: &str = "ahwp convert를 --strict 없이 다시 실행";
const RERUN_HINT: &str = "변환된 파일로 원래 작업을 다시 실행";

fn convert_plain(input: &std::path::Path, output: &std::path::Path) {
    let (ok, all) = run(&[
        "convert".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        output.as_ref(),
    ]);
    assert!(ok, "the advised plain convert publishes: {all}");
}

fn edit_to(input: &std::path::Path, output: &std::path::Path) -> (bool, String) {
    run(&[
        "edit".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        output.as_ref(),
        "--set-meta".as_ref(),
        "title=probe".as_ref(),
    ])
}

/// Rule B20 (#633): a strict refusal for `text_wrap_unrepresentable` says what to do, in both
/// directions and for a merged `.hwp`, and the advised commands work. The message names no
/// file value, path or ID.
#[test]
fn a_wrap_refusal_says_how_to_keep_or_accept_the_change() {
    // HWPX TIGHT -> .hwp, and an HWP5 code 6 -> .hwpx.
    let tight = temp("advice-tight.hwpx");
    hwpx::write_document(&document(Site::Body, Some(TextWrap::Tight)), &tight).unwrap();
    let mut code6 = hwp5_default("advice-code6-src.hwp", None);
    set_picture_attr(&mut code6, |a| (a & !(0x7 << 21)) | (6 << 21));
    let code6_path = temp("advice-code6.hwp");
    write_hwp(&code6, &code6_path);
    // A merged .hwp whose default stamp was renumbered out of range.
    let merged = temp("advice-merged.hwp");
    let second = temp("advice-merge-second.hwp");
    write_hwp(&hwp5_default("advice-merge-second-src.hwp", None), &second);
    let low = primary_with_object_id(0x0000_0010, "advice-merge-low");
    let (ok, all) = run(&[
        "merge".as_ref(),
        low.as_ref(),
        second.as_ref(),
        "-o".as_ref(),
        merged.as_ref(),
    ]);
    assert!(ok, "{all}");

    for (tag, input, target, source) in [
        ("tight", &tight, "hwp", "hwpx"),
        ("code6", &code6_path, "hwpx", "hwp"),
        ("merged", &merged, "hwpx", "hwp"),
    ] {
        // convert --strict: refused with the convert advice.
        let out = temp(&format!("advice-{tag}-strict.{target}"));
        let (ok, all) = run(&[
            "convert".as_ref(),
            input.as_ref(),
            "-o".as_ref(),
            out.as_ref(),
            "--strict".as_ref(),
        ]);
        assert!(!ok && !out.exists(), "{tag}: refused");
        assert!(
            all.contains(WRAP_ADVICE) && all.contains(CONVERT_HINT),
            "{tag}: {all}"
        );
        assert!(
            !all.contains("0x") && !all.contains(input.to_str().unwrap()),
            "{tag}: {all}"
        );

        // Keeping the source format keeps the wrap: edit to the source format is lossless.
        let same = temp(&format!("advice-{tag}-same.{source}"));
        let (ok, all) = edit_to(input, &same);
        assert!(ok, "{tag}: the source format keeps the wrap: {all}");

        // edit to the other format: refused with the convert-then-rerun advice.
        let out = temp(&format!("advice-{tag}-edit.{target}"));
        let (ok, all) = edit_to(input, &out);
        assert!(!ok && !out.exists(), "{tag}: edit refused");
        assert!(
            all.contains(WRAP_ADVICE) && all.contains(RERUN_HINT),
            "{tag}: {all}"
        );

        // The advice: plain convert, then rerun edit on the converted file.
        let converted = temp(&format!("advice-{tag}-converted.{target}"));
        convert_plain(input, &converted);
        let out = temp(&format!("advice-{tag}-edit-after.{target}"));
        let (ok, all) = edit_to(&converted, &out);
        assert!(ok, "{tag}: edit on the converted file succeeds: {all}");
    }
}

/// A `.hwp` whose one floating picture has this object-common attribute word, written by
/// patching our default and reread through the real reader.
fn hwp_with_word(name: &str, word: u32) -> PathBuf {
    let mut doc = hwp5_default(&format!("{name}-src.hwp"), None);
    set_picture_attr(&mut doc, |_| word);
    let path = temp(&format!("{name}.hwp"));
    write_hwp(&doc, &path);
    let reread = hwp5::read_document(&path).unwrap().document;
    assert_eq!(
        attr(&the_picture(&reread, Site::Body)),
        word,
        "{name}: word kept"
    );
    path
}

/// Rule B20 (#633): an HWP5 wrap code 4-7 is reported on HWPX output whatever the picture's
/// relation and alignment codes, also when a code with no name (vertical relation 3, alignment
/// 3) leaves the read picture without a placement. Plain convert reports it; strict convert and
/// edit refuse and publish nothing.
#[test]
fn an_unnamed_wrap_code_is_reported_even_with_unnamed_relation_or_alignment() {
    let base = hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR & !(0x7 << 21);
    for code in 4..=7u32 {
        for (axis, word) in [
            ("vert-rel-3", (base & !(0x3 << 3)) | (3 << 3)),
            ("vert-align-3", (base & !(0x7 << 5)) | (3 << 5)),
            ("horz-align-3", (base & !(0x7 << 10)) | (3 << 10)),
        ] {
            let tag = format!("unnamed-{code}-{axis}");
            let input = hwp_with_word(&tag, word | (code << 21));
            let reread = hwp5::read_document(&input).unwrap().document;
            assert_eq!(the_picture(&reread, Site::Body).placement, None, "{tag}");
            let out = temp(&format!("{tag}.hwpx"));
            let report = temp(&format!("{tag}-loss.json"));
            let (ok, all) = run(&[
                "convert".as_ref(),
                input.as_ref(),
                "-o".as_ref(),
                out.as_ref(),
                "--loss-report".as_ref(),
                report.as_ref(),
            ]);
            assert!(ok, "{tag}: {all}");
            assert_eq!(
                count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
                1,
                "{tag}: the unnamed wrap code is reported"
            );
            let out = temp(&format!("{tag}-strict.hwpx"));
            let (ok, all) = run(&[
                "convert".as_ref(),
                input.as_ref(),
                "-o".as_ref(),
                out.as_ref(),
                "--strict".as_ref(),
            ]);
            assert!(
                !ok && all.contains("text_wrap_unrepresentable"),
                "{tag}: {all}"
            );
            assert!(!out.exists(), "{tag}");
            let out = temp(&format!("{tag}-edit.hwpx"));
            let (ok, all) = edit_to(&input, &out);
            assert!(
                !ok && all.contains("text_wrap_unrepresentable"),
                "{tag}: {all}"
            );
            assert!(!out.exists(), "{tag}");
        }
    }
}

/// Rule B20 (#633): an unnamed relation or alignment code with a named wrap reads with no
/// placement and keeps main's output: no wrap loss, `edit --verify` to `.hwpx` accepts it, and
/// HWP5 -> HWP5 is byte-identical. The exact generated header still reports nothing.
#[test]
fn an_unnamed_relation_with_a_named_wrap_keeps_mains_output() {
    let base = hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR & !(0x7 << 21);
    let input = hwp_with_word(
        "unnamed-rel-named-wrap",
        (base & !(0x7 << 10)) | (3 << 10) | (1 << 21),
    );
    let read = hwp5::read_document(&input).unwrap().document;
    assert_eq!(the_picture(&read, Site::Body).placement, None);
    let (_, report) = to_hwpx(&read, "unnamed-rel-named-wrap.hwpx");
    assert_eq!(wrap_losses(&report), 0, "main reported nothing here either");
    let out = temp("unnamed-rel-named-wrap-edit.hwpx");
    let (ok, all) = run(&[
        "edit".as_ref(),
        input.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--set-meta".as_ref(),
        "title=probe".as_ref(),
        "--verify".as_ref(),
    ]);
    assert!(ok, "edit --verify accepts it, as on main: {all}");
    let again = temp("unnamed-rel-named-wrap-again.hwp");
    hwp5::write_document(&read, &again, &hwp5::WriteOptions::default()).unwrap();
    assert_eq!(
        std::fs::read(&again).unwrap(),
        std::fs::read(&input).unwrap(),
        "HWP5 -> HWP5 is byte-identical"
    );
    let stamp = temp("unnamed-stamp.hwp");
    write_hwp(&hwp5_default("unnamed-stamp-src.hwp", None), &stamp);
    let (_, report) = to_hwpx(
        &hwp5::read_document(&stamp).unwrap().document,
        "unnamed-stamp.hwpx",
    );
    assert_eq!(
        wrap_losses(&report),
        0,
        "the exact generated header reports nothing"
    );
}

/// Rule B20 (#633): an HWPX picture whose `hp:pos` relation is not a name on its axis keeps no
/// placement, so `.hwp` output writes main's stamp and keeps the picture's signed offsets.
#[test]
fn an_unnamed_hwpx_relation_writes_mains_hwp_stamp_and_keeps_offsets() {
    let mut doc = document(Site::Body, Some(TextWrap::BehindText));
    edit_picture(&mut doc, &|p| {
        p.vert_offset = -1500;
        p.horz_offset = 2500;
    });
    let src = temp("unnamed-hwpx-src.hwpx");
    hwpx::write_document(&doc, &src).unwrap();
    let bytes = std::fs::read(&src).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone())).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(
        &mut archive.by_name("Contents/section0.xml").unwrap(),
        &mut xml,
    )
    .unwrap();
    let edited = xml.replacen(r#"vertRelTo="PAGE""#, r#"vertRelTo="COLUMN""#, 1);
    assert_ne!(edited, xml);
    let input = temp("unnamed-hwpx.hwpx");
    {
        let mut reader = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&input).unwrap());
        for i in 0..reader.len() {
            let mut entry = reader.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let options =
                zip::write::SimpleFileOptions::default().compression_method(entry.compression());
            writer.start_file(&name, options).unwrap();
            if name == "Contents/section0.xml" {
                std::io::Write::write_all(&mut writer, edited.as_bytes()).unwrap();
            } else {
                std::io::copy(&mut entry, &mut writer).unwrap();
            }
        }
        writer.finish().unwrap();
    }
    let read = hwpx::read_document(&input).unwrap().document;
    assert_eq!(the_picture(&read, Site::Body).placement, None);
    let (hwp, report) = to_hwp(&read, "unnamed-hwpx.hwp");
    assert_eq!(wrap_losses(&report), 0);
    let pic = the_picture(&hwp, Site::Body);
    assert_eq!(
        attr(&pic),
        hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR,
        "the writer's default stamp"
    );
    assert_eq!(
        (pic.vert_offset, pic.horz_offset),
        (-1500, 2500),
        "offsets survive"
    );
}

/// Rule B20 (#633): a table clone numbers the clone's objects from the document's highest ID +
/// 1, which can move our default stamp inside the table out of the generated range. Strict
/// convert and edit of that `.hwp` to `.hwpx` then refuse and publish nothing, and the printed
/// advice (plain convert, then rerun the edit on the converted file) works.
#[test]
fn a_clone_moving_our_stamp_out_of_range_refuses_and_the_advice_works() {
    let (seed, _) = to_hwp(&document(Site::Cell, None), "clone-stamp-seed.hwp");
    let mut doc = legacy_hwp(seed, "clone-stamp-seed.hwp");
    assert!(hwp_model::is_hwp5_generated_floating_picture_header(
        &the_picture(&doc, Site::Cell)
    ));
    // The table's own ID sits above the range, so the clone numbers from there + 1.
    for c in &mut doc.sections[0].paragraphs[0].controls {
        if let Control::Table(t) = c {
            t.common_data[32..36].copy_from_slice(&0x4000_0000u32.to_le_bytes());
        }
    }
    let src = temp("clone-stamp-src.hwp");
    write_hwp(&doc, &src);
    let cloned = temp("clone-stamp-cloned.hwp");
    let (ok, all) = run(&[
        "edit".as_ref(),
        src.as_ref(),
        "-o".as_ref(),
        cloned.as_ref(),
        "--clone-table".as_ref(),
        "0=>anchor=>keep".as_ref(),
    ]);
    assert!(ok, "the clone publishes: {all}");
    let ids: Vec<u32> = pictures(&hwp5::read_document(&cloned).unwrap().document)
        .iter()
        .map(instance_id)
        .collect();
    assert_eq!(ids.len(), 2, "source and clone pictures: {ids:?}");
    assert!(
        ids.iter()
            .any(|id| !hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.contains(id)),
        "the clone's stamp leaves the range: {ids:?}"
    );
    let out = temp("clone-stamp-strict.hwpx");
    let (ok, all) = run(&[
        "convert".as_ref(),
        cloned.as_ref(),
        "-o".as_ref(),
        out.as_ref(),
        "--strict".as_ref(),
    ]);
    assert!(!ok && !out.exists(), "strict convert refuses: {all}");
    assert!(
        all.contains("text_wrap_unrepresentable") && all.contains(CONVERT_HINT),
        "{all}"
    );
    let out = temp("clone-stamp-edit.hwpx");
    let (ok, all) = edit_to(&cloned, &out);
    assert!(!ok && !out.exists(), "edit refuses: {all}");
    assert!(all.contains(RERUN_HINT), "{all}");
    let converted = temp("clone-stamp-converted.hwpx");
    convert_plain(&cloned, &converted);
    let out = temp("clone-stamp-edit-after.hwpx");
    let (ok, all) = edit_to(&converted, &out);
    assert!(
        ok && out.exists(),
        "edit on the converted file works: {all}"
    );
}

/// The exact advice `new` gives for a wrap neither output format keeps (rule B20, #633).
const NEW_WRAP_ADVICE: &str = "해결: 그림이나 표의 본문 배치 방식(어울림, 자리 차지 등)을 출력 형식에 그대로 기록할 수 없습니다. 배치 방식을 보존하려면 \"Tight\"/\"Through\" 그림이나 표는 .hwpx로, {\"Hwp5Code\": n}(n은 4~7) 그림이나 표는 .hwp로 출력하세요. n이 4~7이 아니면 두 형식 모두 저장할 수 없으니 \"Square\" 같은 이름 있는 배치 방식이나 4~7로 바꾸세요. 변경을 수용하려면 ahwp new(MCP hwp_new)로 그 형식을 먼저 만든 뒤 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 원하는 형식으로 변환하세요. 두 종류가 한 JSON에 함께 있으면 \"Tight\"/\"Through\" 그림이나 표의 \"text_wrap\"을 \"Square\"로 바꾸고(배치 방식이 Square로 바뀝니다) .hwp로 만든 뒤, .hwpx가 필요하면 같은 방법으로 변환하세요. 손실된 것이 그림일 때는 현재 .hwp로 만들 때 기존 그림과 새로 만드는 그림이 같은 이미지를 쓰면 기존 그림의 이미지가 빠질 수 있으니(#702), 결과에서 그림마다 이미지를 확인하세요.";

/// Writes `doc` as self-contained JSON IR (images embedded).
fn json_ir(doc: &Document, name: &str) -> PathBuf {
    let path = temp(name);
    std::fs::write(&path, hwp_convert::to_json(doc, true, true).unwrap()).unwrap();
    path
}

/// `ahwp new --from <json> -o <out>` refuses with `new`'s own wrap advice and publishes nothing.
fn assert_new_refuses(json: &std::path::Path, out: &std::path::Path) {
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    assert!(!ok, "new must refuse {}: {all}", out.display());
    assert!(all.contains("text_wrap_unrepresentable"), "{all}");
    assert!(
        all.contains(NEW_WRAP_ADVICE),
        "new names its own way out: {all}"
    );
    assert!(!out.exists(), "new publishes nothing");
}

fn new_publishes(json: &std::path::Path, out: &std::path::Path) {
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    assert!(
        ok && out.exists(),
        "new must publish {}: {all}",
        out.display()
    );
}

/// Non-strict convert publishes and reports exactly `losses` wrap losses.
fn convert_publishes(input: &std::path::Path, out: &std::path::Path, losses: u64) {
    let report = temp(&format!(
        "{}-loss.json",
        out.file_name().unwrap().to_string_lossy()
    ));
    let (ok, all) = run(&[
        "convert".as_ref(),
        input.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
        "--loss-report".as_ref(),
        report.as_os_str(),
    ]);
    assert!(
        ok && out.exists(),
        "convert without --strict publishes: {all}"
    );
    assert_eq!(
        count_of(&loss_codes(&report), "text_wrap_unrepresentable"),
        losses,
        "{all}"
    );
}

/// The HWP5 wrap codes of every picture in a `.hwp`, in document order.
fn hwp_wrap_codes(path: &std::path::Path) -> Vec<u32> {
    pictures(&hwp5::read_document(path).unwrap().document)
        .iter()
        .map(|p| (attr(p) >> 21) & 0x7)
        .collect()
}

/// A body picture read back from `.hwp` with this wrap code: `common_data`, `extras` and a
/// placement as the HWP5 reader fills them.
fn hwp5_code_document(code: u32, name: &str) -> Document {
    let (mut doc, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::InFrontOfText)),
        &format!("{name}-seed.hwp"),
    );
    set_picture_attr(&mut doc, |a| (a & !(0x7 << 21)) | (code << 21));
    let path = temp(&format!("{name}.hwp"));
    write_hwp(&doc, &path);
    let doc = hwp5::read_document(&path).unwrap().document;
    assert_eq!(hwp_wrap_codes(&path), vec![code]);
    doc
}

/// Rule B20 (#633): `new --from <JSON IR>` refuses a wrap the output format cannot keep with
/// advice that works when followed. TIGHT to `.hwp`: create `.hwpx`, then convert without
/// `--strict`.
#[test]
fn new_from_json_tight_to_hwp_refuses_and_the_advice_works() {
    let json = json_ir(
        &document(Site::Body, Some(TextWrap::Tight)),
        "new-tight.json",
    );
    assert_new_refuses(&json, &temp("new-tight.hwp"));
    let hwpx = temp("new-tight.hwpx");
    new_publishes(&json, &hwpx);
    assert_eq!(
        the_picture(&hwpx::read_document(&hwpx).unwrap().document, Site::Body)
            .placement
            .map(|p| p.text_wrap),
        Some(TextWrap::Tight),
        ".hwpx keeps the wrap"
    );
    convert_publishes(&hwpx, &temp("new-tight-converted.hwp"), 1);
}

/// A one-cell table whose placement carries `wrap`, in a document with no pictures.
fn table_document(wrap: TextWrap) -> Document {
    let mut doc = hwp_convert::from_markdown("anchor\n");
    let mut t = table(vec![Paragraph::default()], None);
    t.placement = Some(GsoPlacement {
        treat_as_char: true,
        vert_rel_to: 2,
        horz_rel_to: 3,
        text_wrap: wrap,
        ..Default::default()
    });
    push_control(
        &mut doc.sections[0].paragraphs[0],
        11,
        *b"tbl ",
        Control::Table(t),
    );
    doc
}

fn first_table_wrap(doc: &Document) -> Option<TextWrap> {
    for paragraph in &doc.sections[0].paragraphs {
        for control in &paragraph.controls {
            if let Control::Table(t) = control {
                return t.placement.as_ref().map(|p| p.text_wrap);
            }
        }
    }
    None
}

/// Rule B20 (#633), table only: a TIGHT table in JSON IR to `.hwp` refuses with the same advice
/// as a picture, and following it (`.hwpx` first, then a non-strict convert) works for a table.
#[test]
fn new_from_json_tight_table_to_hwp_refuses_and_the_advice_works() {
    let json = json_ir(&table_document(TextWrap::Tight), "new-tight-table.json");
    assert_new_refuses(&json, &temp("new-tight-table.hwp"));
    let hwpx = temp("new-tight-table.hwpx");
    new_publishes(&json, &hwpx);
    assert_eq!(
        first_table_wrap(&hwpx::read_document(&hwpx).unwrap().document),
        Some(TextWrap::Tight),
        ".hwpx keeps the table wrap"
    );
    convert_publishes(&hwpx, &temp("new-tight-table-converted.hwp"), 1);
}

/// Rule B20 (#633), table only: an HWP5Code table in JSON IR to `.hwpx` refuses, and creating
/// `.hwp` first keeps the code.
#[test]
fn new_from_json_hwp5_code_table_to_hwpx_refuses_and_the_advice_works() {
    let json = json_ir(
        &table_document(TextWrap::Hwp5Code(6)),
        "new-code-table.json",
    );
    assert_new_refuses(&json, &temp("new-code-table.hwpx"));
    let hwp = temp("new-code-table.hwp");
    new_publishes(&json, &hwp);
    let doc = hwp5::read_document(&hwp).unwrap().document;
    let mut found = false;
    for paragraph in &doc.sections[0].paragraphs {
        for control in &paragraph.controls {
            if let Control::Table(t) = control {
                assert!(t.common_data.len() >= 4);
                let attr = u32::from_le_bytes(t.common_data[..4].try_into().unwrap());
                assert_eq!((attr >> 21) & 0x7, 6, ".hwp keeps the table code");
                found = true;
            }
        }
    }
    assert!(found, "no table in .hwp");
    convert_publishes(&hwp, &temp("new-code-table-converted.hwpx"), 1);
}

/// Rule B20 (#633): an HWP5 wrap code 4-7 in JSON IR to `.hwpx`, with a placement and with only
/// `common_data` (as `.hwp` to JSON gives it, extras included): create `.hwp`, then convert.
#[test]
fn new_from_json_hwp5_code_to_hwpx_refuses_and_the_advice_works() {
    for (case, keep_placement) in [("placement", true), ("common-data", false)] {
        let mut doc = hwp5_code_document(6, &format!("seed-code6-{case}"));
        if !keep_placement {
            edit_picture(&mut doc, &|p| p.placement = None);
        }
        let json = json_ir(&doc, &format!("new-code6-{case}.json"));
        assert_new_refuses(&json, &temp(&format!("new-code6-{case}.hwpx")));
        let hwp = temp(&format!("new-code6-{case}.hwp"));
        new_publishes(&json, &hwp);
        assert_eq!(hwp_wrap_codes(&hwp), vec![6], "{case}: .hwp keeps code 6");
        convert_publishes(&hwp, &temp(&format!("new-code6-{case}-converted.hwpx")), 1);
    }
}

/// Rule B20 (#633): JSON IR holding both kinds (TIGHT and an HWP5 code 4-7, the latter with a
/// placement or only `common_data`) refuses for both formats. Following the advice, the TIGHT
/// picture's `"text_wrap"` becomes `"Square"`; `.hwp` then keeps the code and SQUARE, and a
/// non-strict convert publishes `.hwpx` with one reported loss.
#[test]
fn new_from_mixed_json_refuses_both_formats_and_the_advice_works() {
    for (case, keep_placement) in [("placement", true), ("common-data", false)] {
        let mut doc = hwp5_code_document(6, &format!("seed-mixed-{case}"));
        if !keep_placement {
            edit_picture(&mut doc, &|p| p.placement = None);
        }
        let mut tight = picture(Some(TextWrap::Tight));
        // Its own image, which avoids #702 (a picture read from .hwp and a synthesized one sharing
        // an image), so this test sees only the wrap.
        tight.bin_ref = BinRef::ItemRef("tight-image".to_string());
        doc.bin_streams.push(BinStream {
            name: "tight-image".to_string(),
            data: PNG.to_vec(),
        });
        push_control(
            &mut doc.sections[0].paragraphs[0],
            11,
            *b"gso ",
            Control::Picture(tight),
        );
        let json = json_ir(&doc, &format!("new-mixed-{case}.json"));
        for ext in ["hwp", "hwpx"] {
            assert_new_refuses(&json, &temp(&format!("new-mixed-{case}.{ext}")));
        }
        let text = std::fs::read_to_string(&json).unwrap();
        assert_eq!(
            text.matches("\"text_wrap\": \"Tight\"").count(),
            1,
            "{case}"
        );
        let edited = temp(&format!("new-mixed-{case}-square.json"));
        std::fs::write(
            &edited,
            text.replace("\"text_wrap\": \"Tight\"", "\"text_wrap\": \"Square\""),
        )
        .unwrap();
        let hwp = temp(&format!("new-mixed-{case}.hwp"));
        new_publishes(&edited, &hwp);
        assert_eq!(
            hwp_wrap_codes(&hwp),
            vec![6, 0],
            "{case}: code 6 kept, edited is SQUARE"
        );
        convert_publishes(&hwp, &temp(&format!("new-mixed-{case}-converted.hwpx")), 1);
    }
}

/// Rule B20 (#633): a picture with a raw code 6 in `common_data`, empty `extras` and no
/// `placement` (hand-edited JSON IR) is written as on main by both writers. Both ignore its raw
/// header without native records, so `new` publishes `.hwpx` with no wrap loss. Expected
/// values, checked against main's binary for the PR: `.hwpx` writes main's fixed
/// PARA/PARA TOP/LEFT IN_FRONT_OF_TEXT, and `.hwp` writes the writer's default word.
#[test]
fn new_from_json_raw_code_without_extras_publishes_as_on_main() {
    let mut doc = hwp5_code_document(6, "seed-raw-code6");
    edit_picture(&mut doc, &|p| {
        p.placement = None;
        p.extras.clear();
    });
    let json = json_ir(&doc, "new-raw-code6.json");

    let hwpx = temp("new-raw-code6.hwpx");
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        hwpx.as_os_str(),
    ]);
    assert!(
        ok && hwpx.exists(),
        "new publishes .hwpx with no wrap loss: {all}"
    );
    assert!(!all.contains("text_wrap_unrepresentable"), "{all}");
    let section = {
        let file = std::fs::File::open(&hwpx).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("Contents/section0.xml").unwrap(), &mut xml)
            .unwrap();
        xml
    };
    assert!(
        section.contains("textWrap=\"IN_FRONT_OF_TEXT\""),
        "{section}"
    );
    assert!(
        section
            .contains("vertRelTo=\"PARA\" horzRelTo=\"PARA\" vertAlign=\"TOP\" horzAlign=\"LEFT\""),
        "{section}"
    );

    let hwp = temp("new-raw-code6.hwp");
    new_publishes(&json, &hwp);
    let pic = the_picture(&hwp5::read_document(&hwp).unwrap().document, Site::Body);
    assert_eq!(
        attr(&pic),
        hwp_model::HWP5_GENERATED_FLOATING_PICTURE_ATTR,
        ".hwp writes the writer's default word"
    );
}

/// Rule B20 (#633): Tight next to a raw-only picture without `extras`. `.hwp` is refused for
/// the Tight picture alone; following the advice (`new` to `.hwpx`, then `convert` without
/// `--strict`) publishes with that one loss.
#[test]
fn new_from_json_tight_with_a_raw_only_picture_follows_the_advice() {
    let mut doc = hwp5_code_document(6, "seed-tight-raw");
    edit_picture(&mut doc, &|p| {
        p.placement = None;
        p.extras.clear();
    });
    let mut tight = picture(Some(TextWrap::Tight));
    // Its own image, which avoids #702.
    tight.bin_ref = BinRef::ItemRef("tight-image".to_string());
    doc.bin_streams.push(BinStream {
        name: "tight-image".to_string(),
        data: PNG.to_vec(),
    });
    push_control(
        &mut doc.sections[0].paragraphs[0],
        11,
        *b"gso ",
        Control::Picture(tight),
    );
    let json = json_ir(&doc, "new-tight-raw.json");
    assert_new_refuses(&json, &temp("new-tight-raw.hwp"));
    let hwpx = temp("new-tight-raw.hwpx");
    new_publishes(&json, &hwpx);
    convert_publishes(&hwpx, &temp("new-tight-raw-converted.hwp"), 1);
}

// ── Rule B20 (#633): every wrap, relation and alignment in a floating picture's JSON
//    placement is written as given, reported as a loss, or refused by `new` before writing. ──

/// How `new --from <json> -o <out>` ended.
#[derive(Debug, PartialEq)]
enum NewOutcome {
    /// Refused by `new` before writing either format: an invalid placement value.
    RefusedBeforeWriting,
    /// Refused for `.hwp` because the picture sits in a container kept as raw records.
    RefusedInRawContainer,
    /// Refused through the loss report (`text_wrap_unrepresentable`).
    RefusedWithLoss,
    /// Published.
    Published,
}

fn new_outcome(json: &std::path::Path, out: &std::path::Path) -> (NewOutcome, String) {
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    let outcome = if ok {
        assert!(out.exists(), "{all}");
        NewOutcome::Published
    } else {
        assert!(!out.exists(), "a refusal publishes nothing: {all}");
        if all.contains("JSON IR의 떠 있는 그림") {
            assert!(
                all.contains("해결:"),
                "the refusal names a next step: {all}"
            );
            NewOutcome::RefusedBeforeWriting
        } else if all.contains("원래 레코드를 그대로 쓰므로") {
            NewOutcome::RefusedInRawContainer
        } else {
            assert!(all.contains("text_wrap_unrepresentable"), "{all}");
            NewOutcome::RefusedWithLoss
        }
    };
    (outcome, all)
}

/// The one floating picture's placement as written to `path`, read back by the format's own
/// reader.
fn read_back_placement(path: &std::path::Path) -> Option<GsoPlacement> {
    let doc = if path.extension().is_some_and(|e| e == "hwp") {
        hwp5::read_document(path).unwrap().document
    } else {
        hwpx::read_document(path).unwrap().document
    };
    pictures(&doc)
        .into_iter()
        .find(|p| !p.treat_as_char)
        .and_then(|p| p.placement)
}

/// Native (read from `.hwp`, with `extras` and `common_data`) or synthesized (built in IR, both
/// empty) floating picture, with this placement, in this site, as JSON IR text.
fn picture_json(native: bool, site: Site, placement: GsoPlacement, name: &str) -> PathBuf {
    let mut doc = if native {
        let (doc, _) = to_hwp(
            &document(site, Some(TextWrap::Square)),
            &format!("{name}-seed.hwp"),
        );
        doc
    } else {
        document(site, Some(TextWrap::Square))
    };
    fn set(paragraphs: &mut [Paragraph], placement: &GsoPlacement) {
        for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
            match control {
                Control::Picture(p) if !p.treat_as_char => p.placement = Some(placement.clone()),
                Control::Table(t) => {
                    for c in &mut t.cells {
                        set(&mut c.paragraphs, placement);
                    }
                    if let Some(c) = &mut t.caption {
                        set(&mut c.paragraphs, placement);
                    }
                }
                Control::Generic(g) => {
                    for l in &mut g.paragraph_lists {
                        set(&mut l.paragraphs, placement);
                    }
                }
                _ => {}
            }
        }
    }
    for s in &mut doc.sections {
        set(&mut s.paragraphs, &placement);
    }
    json_ir(&doc, &format!("{name}.json"))
}

fn named(
    vert_rel_to: u8,
    horz_rel_to: u8,
    vert_align: u8,
    horz_align: u8,
    wrap: TextWrap,
) -> GsoPlacement {
    GsoPlacement {
        vert_rel_to,
        horz_rel_to,
        vert_align,
        horz_align,
        text_wrap: wrap,
        ..Default::default()
    }
}

/// Sets one relation or alignment field of a placement.
type SetField = fn(&mut GsoPlacement, u8);

/// Every named wrap and `Hwp5Code` 0-8, native and synthesized, to both formats: each case is
/// refused before writing, refused with the loss report, or published so that it reads back exactly
/// as given.
#[test]
fn json_placement_wraps_are_written_reported_or_refused() {
    let mut wraps = vec![
        TextWrap::Square,
        TextWrap::TopAndBottom,
        TextWrap::BehindText,
        TextWrap::InFrontOfText,
        TextWrap::Tight,
        TextWrap::Through,
    ];
    wraps.extend((0..=8).map(TextWrap::Hwp5Code));
    for native in [true, false] {
        for wrap in &wraps {
            let tag = format!("wrapm-{}-{wrap:?}", if native { "n" } else { "s" })
                .replace(['(', ')'], "");
            let json = picture_json(native, Site::Body, named(1, 1, 0, 0, *wrap), &tag);
            for ext in ["hwp", "hwpx"] {
                let out = temp(&format!("{tag}.{ext}"));
                let (outcome, all) = new_outcome(&json, &out);
                let expected = match (wrap, ext) {
                    // A synthesized picture has no code kept as read; a native one keeps only
                    // its own stored code (Square here, code 0).
                    (TextWrap::Hwp5Code(_), _) => NewOutcome::RefusedBeforeWriting,
                    (TextWrap::Tight | TextWrap::Through, "hwp") => NewOutcome::RefusedWithLoss,
                    _ => NewOutcome::Published,
                };
                assert_eq!(outcome, expected, "{tag} -> .{ext}: {all}");
                if outcome == NewOutcome::Published {
                    assert_eq!(
                        read_back_placement(&out).map(|p| (
                            p.vert_rel_to,
                            p.horz_rel_to,
                            p.vert_align,
                            p.horz_align,
                            p.text_wrap
                        )),
                        Some((1, 1, 0, 0, *wrap)),
                        "{tag} -> .{ext} reads back as given"
                    );
                }
            }
        }
    }
}

/// Each relation and alignment field's valid values and its first invalid one, native and
/// synthesized, in the body and nested in a table cell, to both formats.
#[test]
fn json_placement_relations_are_written_or_refused() {
    // (field, valid range end, setter)
    let fields: [(&str, u8, SetField); 4] = [
        ("vrel", 2, |p, v| p.vert_rel_to = v),
        ("hrel", 3, |p, v| p.horz_rel_to = v),
        ("valign", 2, |p, v| p.vert_align = v),
        ("halign", 2, |p, v| p.horz_align = v),
    ];
    for native in [true, false] {
        for site in [Site::Body, Site::Cell] {
            for (field, last, set) in fields {
                for value in 0..=last + 1 {
                    let mut p = named(2, 3, 0, 0, TextWrap::InFrontOfText);
                    set(&mut p, value);
                    let tag = format!(
                        "rel-{}-{site:?}-{field}-{value}",
                        if native { "n" } else { "s" }
                    );
                    let json = picture_json(native, site, p.clone(), &tag);
                    for ext in ["hwp", "hwpx"] {
                        let out = temp(&format!("{tag}.{ext}"));
                        let (outcome, all) = new_outcome(&json, &out);
                        if value > last {
                            assert_eq!(
                                outcome,
                                NewOutcome::RefusedBeforeWriting,
                                "{tag}.{ext}: {all}"
                            );
                        } else {
                            assert_eq!(outcome, NewOutcome::Published, "{tag}.{ext}: {all}");
                            let back = read_back_placement(&out).unwrap();
                            assert_eq!(
                                (
                                    back.vert_rel_to,
                                    back.horz_rel_to,
                                    back.vert_align,
                                    back.horz_align
                                ),
                                (p.vert_rel_to, p.horz_rel_to, p.vert_align, p.horz_align),
                                "{tag}.{ext} reads back as given"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// OCR finding 1: an explicit `{"Hwp5Code": 5}` on a picture without `extras` no longer
/// reaches `.hwp` as the writer's default header (which `.hwpx` would then stamp
/// IN_FRONT_OF_TEXT without a report). `new` refuses it before writing.
#[test]
fn json_explicit_code_5_without_extras_is_refused_before_writing() {
    let json = picture_json(
        false,
        Site::Body,
        named(2, 3, 0, 0, TextWrap::Hwp5Code(5)),
        "find1",
    );
    let (outcome, all) = new_outcome(&json, &temp("find1.hwp"));
    assert_eq!(outcome, NewOutcome::RefusedBeforeWriting, "{all}");
}

/// OCR finding 2: an edited wrap, relation or alignment on a native picture reaches `.hwp`.
/// Tight is reported (and refused by `new`); a named wrap, relation and alignment are written.
#[test]
fn json_edits_on_a_native_picture_reach_hwp() {
    let json = picture_json(
        true,
        Site::Body,
        named(2, 3, 0, 0, TextWrap::Tight),
        "find2-tight",
    );
    let (outcome, all) = new_outcome(&json, &temp("find2-tight.hwp"));
    assert_eq!(outcome, NewOutcome::RefusedWithLoss, "{all}");

    let edited = named(0, 2, 1, 2, TextWrap::BehindText);
    let json = picture_json(true, Site::Body, edited.clone(), "find2-edit");
    let out = temp("find2-edit.hwp");
    let (outcome, all) = new_outcome(&json, &out);
    assert_eq!(outcome, NewOutcome::Published, "{all}");
    let back = read_back_placement(&out).unwrap();
    assert_eq!(
        (
            back.vert_rel_to,
            back.horz_rel_to,
            back.vert_align,
            back.horz_align,
            back.text_wrap
        ),
        (0, 2, 1, 2, TextWrap::BehindText)
    );
}

/// OCR finding 3: `{"Hwp5Code": 8}` on a synthesized picture is refused by `new` before writing instead of
/// being masked to SQUARE.
#[test]
fn json_invalid_code_8_is_refused_before_writing() {
    let json = picture_json(
        false,
        Site::Body,
        named(2, 3, 0, 0, TextWrap::Hwp5Code(8)),
        "find3",
    );
    for ext in ["hwp", "hwpx"] {
        let (outcome, all) = new_outcome(&json, &temp(&format!("find3.{ext}")));
        assert_eq!(outcome, NewOutcome::RefusedBeforeWriting, "{ext}: {all}");
    }
}

// ── Rule B20 (#633): `.hwp` writes a header, footer, text box or note read from `.hwp` from
//    its original records, so a picture placement edited inside one is refused for `.hwp`. ──

/// A container read back from `.hwp`, holding one floating picture: a header, a text box, or a
/// header holding a table whose cell holds the picture.
#[derive(Clone, Copy, Debug)]
enum RawSite {
    Header,
    Footer,
    Footnote,
    Endnote,
    TableInHeader,
}

const RAW_SITES: [RawSite; 5] = [
    RawSite::Header,
    RawSite::Footer,
    RawSite::Footnote,
    RawSite::Endnote,
    RawSite::TableInHeader,
];

/// The document read back from `.hwp`; its container keeps `raw_children`.
fn raw_container_document(site: RawSite, name: &str) -> Document {
    let doc = match site {
        RawSite::Header => document(Site::Header, Some(TextWrap::Square)),
        RawSite::Footer | RawSite::Footnote | RawSite::Endnote => {
            let (code, id) = match site {
                RawSite::Footer => (16, *b"foot"),
                RawSite::Footnote => (17, *b"fn  "),
                _ => (17, *b"en  "),
            };
            let mut doc = hwp_convert::from_markdown("anchor\n");
            doc.bin_streams.push(BinStream {
                name: "wrap-image".to_string(),
                data: PNG.to_vec(),
            });
            let mut data = 0u32.to_le_bytes().to_vec();
            data.extend_from_slice(&0u32.to_le_bytes());
            push_control(
                &mut doc.sections[0].paragraphs[0],
                code,
                id,
                Control::Generic(generic(
                    id,
                    data,
                    vec![picture_paragraph(Some(TextWrap::Square))],
                )),
            );
            doc
        }
        RawSite::TableInHeader => {
            let mut doc = hwp_convert::from_markdown("anchor\n");
            doc.bin_streams.push(BinStream {
                name: "wrap-image".to_string(),
                data: PNG.to_vec(),
            });
            let mut cell_para = Paragraph::default();
            push_control(
                &mut cell_para,
                11,
                *b"tbl ",
                Control::Table(table(vec![picture_paragraph(Some(TextWrap::Square))], None)),
            );
            let mut data = 0u32.to_le_bytes().to_vec();
            data.extend_from_slice(&0u32.to_le_bytes());
            push_control(
                &mut doc.sections[0].paragraphs[0],
                16,
                *b"head",
                Control::Generic(generic(*b"head", data, vec![cell_para])),
            );
            doc
        }
    };
    let (doc, _) = to_hwp(&doc, &format!("{name}-seed.hwp"));
    let raw = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .any(|c| matches!(c, Control::Generic(g) if !g.raw_children.is_empty()));
    assert!(
        raw,
        "{site:?}: the container read from .hwp keeps its records: {:?}",
        doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .map(|c| match c {
                Control::Generic(g) => format!("G {:?} raw={}", g.ctrl_id, g.raw_children.len()),
                Control::Picture(_) => "P".into(),
                Control::Table(_) => "T".into(),
                _ => "o".into(),
            })
            .collect::<Vec<_>>()
    );
    doc
}

/// Sets every floating picture's placement (Some or None) in the document.
fn set_placements(doc: &mut Document, placement: Option<GsoPlacement>) {
    fn walk(paragraphs: &mut [Paragraph], placement: &Option<GsoPlacement>) {
        for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
            match control {
                Control::Picture(p) if !p.treat_as_char => p.placement = placement.clone(),
                Control::Table(t) => {
                    for c in &mut t.cells {
                        walk(&mut c.paragraphs, placement);
                    }
                }
                Control::Generic(g) => {
                    for l in &mut g.paragraph_lists {
                        walk(&mut l.paragraphs, placement);
                    }
                }
                _ => {}
            }
        }
    }
    for s in &mut doc.sections {
        walk(&mut s.paragraphs, &placement);
    }
}

/// Each raw-kept container's full record trees (tag, data and children at every level), so a
/// change to a nested picture header is seen.
fn raw_container_records(doc: &Document) -> Vec<Vec<hwp_model::OpaqueRecord>> {
    doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Generic(g) if !g.raw_children.is_empty() => Some(g.raw_children.clone()),
            _ => None,
        })
        .collect()
}

/// An edited placement inside a container `.hwp` keeps as records is refused for `.hwp` with
/// the restore step only; restoring publishes to `.hwp`. Guard: the same JSON publishes to
/// `.hwpx` and reads back as given (not offered as advice).
#[test]
fn an_edited_placement_inside_a_raw_container_is_refused_for_hwp() {
    let edited = named(0, 2, 1, 2, TextWrap::BehindText);
    for site in RAW_SITES {
        let tag = format!("rawc-{site:?}");
        let mut doc = raw_container_document(site, &tag);
        let original = read_back_placement_in(&doc);
        assert!(
            original.is_some(),
            "{site:?}: the reader derived a placement"
        );
        set_placements(&mut doc, Some(edited.clone()));
        let json = json_ir(&doc, &format!("{tag}-edit.json"));

        let (outcome, all) = new_outcome(&json, &temp(&format!("{tag}-edit.hwp")));
        assert_eq!(
            outcome,
            NewOutcome::RefusedInRawContainer,
            "{site:?}: {all}"
        );
        assert!(
            all.contains(RAW_HWP_EXACT),
            "{site:?}: the exact message: {all}"
        );
        assert!(!all.contains(".hwpx"), "{site:?}: no .hwpx advice: {all}");

        // Guard: the same JSON to .hwpx keeps the edit.
        let out = temp(&format!("{tag}-edit.hwpx"));
        let (outcome, all) = new_outcome(&json, &out);
        assert_eq!(outcome, NewOutcome::Published, "{site:?}: {all}");
        let back = read_back_placement(&out).unwrap();
        assert_eq!(
            (
                back.vert_rel_to,
                back.horz_rel_to,
                back.vert_align,
                back.horz_align,
                back.text_wrap
            ),
            (0, 2, 1, 2, TextWrap::BehindText),
            "{site:?}: .hwpx reads the edit back"
        );

        // The restore step: the original placement publishes to .hwp.
        set_placements(&mut doc, original);
        let json = json_ir(&doc, &format!("{tag}-orig.json"));
        let (outcome, all) = new_outcome(&json, &temp(&format!("{tag}-orig.hwp")));
        assert_eq!(outcome, NewOutcome::Published, "{site:?}: {all}");
    }
}

/// Guard: unedited JSON from `.hwp` publishes to `.hwp` with its placement and without it (as
/// JSON exported by 2.1.1 or main has none), and the container's full record trees (tag, data
/// and children at every level) stay identical. Altering only the nested picture header makes
/// this comparison fail (checked by mutation).
#[test]
fn unedited_raw_container_json_publishes_to_hwp_unchanged() {
    for site in RAW_SITES {
        for keep in [true, false] {
            let tag = format!("rawg-{site:?}-{keep}");
            let mut doc = raw_container_document(site, &tag);
            let before = raw_container_records(&doc);
            if !keep {
                set_placements(&mut doc, None);
            }
            let json = json_ir(&doc, &format!("{tag}.json"));
            let out = temp(&format!("{tag}.hwp"));
            let (outcome, all) = new_outcome(&json, &out);
            assert_eq!(outcome, NewOutcome::Published, "{tag}: {all}");
            let back = hwp5::read_document(&out).unwrap().document;
            assert_eq!(
                raw_container_records(&back),
                before,
                "{tag}: records unchanged"
            );
        }
    }
}

fn read_back_placement_in(doc: &Document) -> Option<GsoPlacement> {
    pictures(doc)
        .into_iter()
        .find(|p| !p.treat_as_char)
        .and_then(|p| p.placement)
}

/// Codex's case: an edit that makes the picture's two JSON fields agree (`placement` and its
/// `common_data` word both say BEHIND_TEXT) while the container's records, which `.hwp` writes,
/// still hold the original. The check compares with those records, so it is refused.
#[test]
fn a_placement_matching_an_edited_common_data_inside_a_raw_container_is_refused() {
    for site in RAW_SITES {
        let tag = format!("rawcd-{site:?}");
        let mut doc = raw_container_document(site, &tag);
        let edited = named(0, 2, 1, 2, TextWrap::BehindText);
        fn walk(paragraphs: &mut [Paragraph], edited: &GsoPlacement) {
            for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
                match control {
                    Control::Picture(p) if !p.treat_as_char => {
                        let word = u32::from_le_bytes(p.common_data[..4].try_into().unwrap());
                        let word = hwp_model::control::apply_picture_placement(word, edited);
                        p.common_data[..4].copy_from_slice(&word.to_le_bytes());
                        p.placement = Some(edited.clone());
                    }
                    Control::Table(t) => {
                        for c in &mut t.cells {
                            walk(&mut c.paragraphs, edited);
                        }
                    }
                    Control::Generic(g) => {
                        for l in &mut g.paragraph_lists {
                            walk(&mut l.paragraphs, edited);
                        }
                    }
                    _ => {}
                }
            }
        }
        for s in &mut doc.sections {
            walk(&mut s.paragraphs, &edited);
        }
        let json = json_ir(&doc, &format!("{tag}.json"));
        let (outcome, all) = new_outcome(&json, &temp(&format!("{tag}.hwp")));
        assert_eq!(
            outcome,
            NewOutcome::RefusedInRawContainer,
            "{site:?}: {all}"
        );
    }
}

// ── Rule B20 (#633), the `.hwp` check: one rule for every floating picture with a placement:
//    the header `.hwp` will hold must read back as that placement. ──

const NO_HEADER: &str = "원래 개체 공통 헤더(common_data)가";
const RAW_HWP: &str = "머리말, 꼬리말, 각주, 미주, 도형, 글상자 등 개체의 원래 레코드";
/// The `.hwp` raw-container refusal, exactly.
const RAW_HWP_EXACT: &str = ".hwp 출력은 .hwp에서 읽은 머리말, 꼬리말, 각주, 미주, 도형, 글상자 등 개체의 원래 레코드를 그대로 쓰므로, 그 안에서 바뀐 그림 배치(placement)나 그림의 추가, 삭제, 순서 변경을 저장할 수 없습니다. 해결: 그 개체에서 추가, 삭제, 순서 변경한 그림을 되돌리고 그림의 placement를 원래 값으로 되돌리세요";
/// The no-header refusal, exactly.
const NO_HEADER_EXACT: &str = "JSON IR의 떠 있는 그림을 .hwp에 그 배치(placement)로 쓸 수 없습니다: 그림의 원래 개체 공통 헤더(common_data)가 글자처럼 취급한 그림의 것이거나, 비어 있거나 배치를 담기에 짧습니다. 해결: 그 그림의 treat_as_char, common_data, placement를 원래 값으로 되돌리세요";
const DEFAULT_HEADER: &str = "ahwp의 기본 헤더와 똑같게";

/// `new --from` to `.hwp`: published, or refused with the given message part.
fn hwp_outcome(doc: &Document, name: &str) -> Result<(), String> {
    let json = json_ir(doc, &format!("{name}.json"));
    let out = temp(&format!("{name}.hwp"));
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    if ok {
        assert!(out.exists(), "{all}");
        Ok(())
    } else {
        assert!(!out.exists(), "a refusal publishes nothing: {all}");
        Err(all)
    }
}

/// The body picture read back from `.hwp` (native: `extras` and `common_data` kept).
fn native_body_document(name: &str) -> Document {
    let (doc, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::Square)),
        &format!("{name}-seed.hwp"),
    );
    assert!(!pictures(&doc)[0].extras.is_empty());
    doc
}

fn body_picture(doc: &mut Document) -> &mut Picture {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Picture(p) => Some(p),
            _ => None,
        })
        .unwrap()
}

const INCOMPLETE_PICTURE: &str = "그림의 원래 레코드가 불완전";

fn check_incomplete_picture_refusal(placement: bool, name: &str) {
    let mut doc = native_body_document(name);
    let p = body_picture(&mut doc);
    assert!(p.placement.is_some());
    if !placement {
        p.placement = None;
    }
    let original = p.extras.clone();
    let shape = p.extras.iter_mut().find(|record| record.tag == 76).unwrap();
    let count = shape.children.len();
    shape.children.retain(|record| record.tag != 85);
    assert_eq!(shape.children.len() + 1, count);

    let err = hwp_outcome(&doc, &format!("{name}-damaged"))
        .expect_err("an incomplete native picture must refuse .hwp output");
    assert!(
        err.contains(INCOMPLETE_PICTURE) && err.contains("extras"),
        "{err}"
    );
    assert!(!err.contains(".hwpx"), "{err}");

    body_picture(&mut doc).extras = original;
    let restored = format!("{name}-restored");
    hwp_outcome(&doc, &restored).unwrap();
    let read = hwp5::read_document(&temp(&format!("{restored}.hwp"))).unwrap();
    assert_eq!(pictures(&read.document).len(), 1);
}

#[test]
fn incomplete_native_picture_with_placement_refuses() {
    check_incomplete_picture_refusal(true, "incomplete-placed");
}

#[test]
fn incomplete_native_picture_without_placement_refuses() {
    check_incomplete_picture_refusal(false, "incomplete-unplaced");
}

#[test]
fn short_native_picture_header_names_common_data_across_preflight_paths() {
    let mut native = native_body_document("short-common-data");
    let mut picture = body_picture(&mut native).clone();
    picture.placement = None;
    picture.common_data.truncate(19);
    let anchor = picture_paragraph(None);
    let mut failures = Vec::new();
    for site in ["inline", "cell", "caption", "generic-list"] {
        let mut inner = anchor.clone();
        let Control::Picture(target) = &mut inner.controls[0] else {
            unreachable!("picture fixture");
        };
        *target = picture.clone();
        target.treat_as_char = site == "inline";
        let mut doc = native.clone();
        let para = &mut doc.sections[0].paragraphs[0];
        *para = Paragraph::default();
        match site {
            "inline" => *para = inner,
            "cell" => push_control(para, 11, *b"tbl ", Control::Table(table(vec![inner], None))),
            "caption" => push_control(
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
                        paragraphs: vec![inner],
                    }),
                )),
            ),
            _ => push_control(
                para,
                11,
                *b"gso ",
                Control::Generic(generic(*b"gso ", Vec::new(), vec![inner])),
            ),
        }
        let error = hwp_outcome(&doc, &format!("short-common-{site}"))
            .expect_err("a truncated native header must refuse before writing");
        if !error.contains("common_data") || error.contains("extras") {
            failures.push(format!("{site}: {error}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Changes one picture in place.
type Damage = fn(&mut Picture);

/// Finding A: a native picture whose header cannot hold a placement (inline, cut short, or
/// empty) is refused for `.hwp` with the restore step only; restoring publishes to `.hwp`.
/// Guard: the same JSON publishes to `.hwpx` and reads back as given (not offered as advice).
#[test]
fn a_native_picture_whose_header_cannot_hold_its_placement_is_refused_for_hwp() {
    let edited = named(1, 1, 0, 0, TextWrap::BehindText);
    let cases: [(&str, Damage); 4] = [
        ("inline-bit", |p| p.common_data[0] |= 1),
        ("cut-20", |p| p.common_data.truncate(20)),
        ("empty", |p| p.common_data.clear()),
        ("empty-tight", |p| {
            p.common_data.clear();
            p.placement.as_mut().unwrap().text_wrap = TextWrap::Tight;
        }),
    ];
    for (tag, damage) in cases {
        let name = format!("hdr-{tag}");
        let original = native_body_document(&name);
        let mut doc = original.clone();
        let p = body_picture(&mut doc);
        p.treat_as_char = false;
        p.placement = Some(edited.clone());
        damage(p);
        let err = hwp_outcome(&doc, &format!("{name}-edit")).expect_err(tag);
        assert!(err.contains(NO_HEADER), "{tag}: {err}");
        assert!(
            err.contains(NO_HEADER_EXACT),
            "{tag}: the exact message: {err}"
        );
        assert!(!err.contains(".hwpx"), "{tag}: no .hwpx advice: {err}");
        // The restore step: the original picture publishes to .hwp.
        hwp_outcome(&original, &format!("{name}-orig")).expect(tag);
        // Guard: the same JSON publishes to .hwpx and reads back as given.
        let json = json_ir(&doc, &format!("{name}-edit-x.json"));
        let out = temp(&format!("{name}-edit.hwpx"));
        let (outcome, all) = new_outcome(&json, &out);
        assert_eq!(outcome, NewOutcome::Published, "{tag}: {all}");
        let back = read_back_placement(&out).unwrap();
        let given = body_picture(&mut doc).placement.clone().unwrap();
        assert_eq!(
            (back.vert_rel_to, back.horz_rel_to, back.text_wrap),
            (given.vert_rel_to, given.horz_rel_to, given.text_wrap),
            "{tag}: .hwpx keeps it"
        );
    }
}

/// Guards for finding A: an unedited native picture, a synthesized picture, JSON without
/// `placement`, and a native picture whose unnamed relation code is edited to a valid
/// placement all publish to `.hwp` (the last reads back as given).
#[test]
fn guard_native_synthesized_and_placementless_pictures_publish_to_hwp() {
    hwp_outcome(&native_body_document("g-native"), "g-native").unwrap();
    hwp_outcome(&document(Site::Body, Some(TextWrap::BehindText)), "g-synth").unwrap();
    let mut doc = native_body_document("g-none");
    body_picture(&mut doc).placement = None;
    hwp_outcome(&doc, "g-none").unwrap();

    // Vertical relation code 3 has no name: the reader gives no placement. Editing it to a
    // named placement publishes and reads back as given.
    let mut doc = native_body_document("g-unnamed");
    let p = body_picture(&mut doc);
    p.common_data[0] |= 0x3 << 3;
    p.placement = Some(named(2, 3, 0, 0, TextWrap::TopAndBottom));
    hwp_outcome(&doc, "g-unnamed").unwrap();
    let back = hwp5::read_document(&temp("g-unnamed.hwp"))
        .unwrap()
        .document;
    let back = pictures(&back)[0].placement.clone().unwrap();
    assert_eq!(
        (back.vert_rel_to, back.horz_rel_to, back.text_wrap),
        (2, 3, TextWrap::TopAndBottom)
    );
}

/// Codex's default-header case (decision 2): a native header equal to ahwp's default except
/// for its vertical relation (PAGE, 0x04aa4308), edited in JSON back to PARA, would become
/// the default and hide its code 5 from a later conversion. It is refused, with two next
/// steps: restore the placement (publishes) or use a named wrap (publishes).
#[test]
fn an_edit_that_makes_a_foreign_header_our_default_is_refused() {
    let (seed, _) = to_hwp(&document(Site::Body, None), "dflt-seed.hwp");
    let ours = legacy_hwp(seed, "dflt-seed.hwp");
    let mut doc = ours.clone();
    let p = body_picture(&mut doc);
    assert_eq!(
        attr(p),
        hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR
    );
    let foreign = 0x04aa_4308u32;
    p.common_data[..4].copy_from_slice(&foreign.to_le_bytes());
    let original = hwp_model::control::picture_placement_from_attr(foreign);
    assert_eq!(original.as_ref().map(|o| o.vert_rel_to), Some(1));
    let mut edited = original.clone().unwrap();
    edited.vert_rel_to = 2;
    p.placement = Some(edited.clone());
    let err = hwp_outcome(&doc, "dflt-edit").unwrap_err();
    assert!(err.contains(DEFAULT_HEADER), "{err}");
    assert!(
        err.contains("되돌리거나") && err.contains("InFrontOfText"),
        "{err}"
    );

    // Step 1: the original placement publishes.
    body_picture(&mut doc).placement = original;
    hwp_outcome(&doc, "dflt-orig").unwrap();
    // Step 2: a named wrap publishes.
    let mut named_wrap = edited;
    named_wrap.text_wrap = TextWrap::InFrontOfText;
    body_picture(&mut doc).placement = Some(named_wrap);
    hwp_outcome(&doc, "dflt-named").unwrap();

    // Guards: our own default, unedited and with only its offset moved, still publishes.
    hwp_outcome(&ours, "dflt-ours").unwrap();
    let mut moved = ours;
    body_picture(&mut moved).vert_offset += 1000;
    hwp_outcome(&moved, "dflt-moved").unwrap();
}

/// A raw-kept `gso ` container built in JSON (non-empty `raw_children`, a picture in
/// `paragraph_lists`). The check runs before anything is written, so the records only need to
/// exist; nothing claims they make a valid `.hwp`.
fn raw_shape(inner: Paragraph) -> Control {
    let mut g = generic(*b"gso ", vec![0; 40], vec![inner]);
    g.raw_children.push(hwp_model::OpaqueRecord {
        tag: 0x4c,
        data: vec![0; 8],
        children: Vec::new(),
    });
    Control::Generic(g)
}

fn picture_with(placement: GsoPlacement) -> Paragraph {
    let mut para = picture_paragraph(Some(TextWrap::Square));
    if let Control::Picture(p) = &mut para.controls[0] {
        p.placement = Some(placement);
    }
    para
}

fn doc_with(control: Control, code: u16, id: [u8; 4]) -> Document {
    let mut doc = hwp_convert::from_markdown("anchor\n");
    push_control(&mut doc.sections[0].paragraphs[0], code, id, control);
    doc
}

/// Finding B: inside a shape, text box or other object kept as records the refusal is the one
/// raw-container message, which names every container kind and gives only the restore step.
/// Checked for a picture in a `gso `, a `gso ` inside a header, and a table inside a `gso `.
#[test]
fn a_raw_container_refusal_names_the_kind_of_object() {
    let edited = named(0, 2, 1, 2, TextWrap::BehindText);
    let shape = doc_with(raw_shape(picture_with(edited.clone())), 11, *b"gso ");

    let mut header_para = Paragraph::default();
    push_control(
        &mut header_para,
        11,
        *b"gso ",
        raw_shape(picture_with(edited.clone())),
    );
    let mut data = 0u32.to_le_bytes().to_vec();
    data.extend_from_slice(&0u32.to_le_bytes());
    let mut header = generic(*b"head", data, vec![header_para]);
    header.raw_children.push(hwp_model::OpaqueRecord {
        tag: 0x48,
        data: vec![0; 8],
        children: Vec::new(),
    });
    let shape_in_header = doc_with(Control::Generic(header), 16, *b"head");

    let mut table_para = Paragraph::default();
    push_control(
        &mut table_para,
        11,
        *b"tbl ",
        Control::Table(table(vec![picture_with(edited.clone())], None)),
    );
    let table_in_shape = doc_with(raw_shape(table_para), 11, *b"gso ");

    for (tag, doc) in [
        ("shape", &shape),
        ("shape-in-header", &shape_in_header),
        ("table-in-shape", &table_in_shape),
    ] {
        let err = hwp_outcome(doc, &format!("kind-{tag}")).unwrap_err();
        assert!(
            err.contains(RAW_HWP_EXACT),
            "{tag}: the exact message: {err}"
        );
        assert!(!err.contains(".hwpx"), "{tag}: no .hwpx step: {err}");
    }
}

/// Guard: the local `.hwp` fixtures, exported to JSON unedited, pass the `.hwp` check (the
/// records read back as the JSON says).
#[test]
fn guard_unedited_fixture_json_passes_the_hwp_check() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hwp5");
    if fixture_skip::fixture_missing(&dir.join("624-header-footer.hwp")) {
        return;
    }
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "hwp") {
            continue;
        }
        let Ok(read) = hwp5::read_document(&path) else {
            continue;
        };
        let json = hwp_convert::to_json(&read.document, true, true).unwrap();
        let out = temp(&format!("fixture-{checked}.hwp"));
        let jpath = temp(&format!("fixture-{checked}.json"));
        std::fs::write(&jpath, json).unwrap();
        let (ok, all) = run(&[
            "new".as_ref(),
            "--from".as_ref(),
            jpath.as_os_str(),
            "-o".as_ref(),
            out.as_os_str(),
        ]);
        let refused = !ok
            && (all.contains(RAW_HWP)
                || all.contains(NO_HEADER)
                || all.contains(DEFAULT_HEADER)
                || all.contains(INCOMPLETE_PICTURE));
        assert!(
            !refused,
            "fixture {checked}: unedited JSON is refused by the .hwp check"
        );
        checked += 1;
    }
    assert!(checked > 0);
}

// ── Rule B20 (#633): raw-container pictures are compared by position only. ──

const LIST_EDIT_STEP: &str = "추가, 삭제, 순서 변경한 그림을 되돌리고";

/// A header read back from `.hwp` holding two floating pictures: SQUARE, then BEHIND_TEXT.
fn two_picture_header(name: &str) -> Document {
    let mut doc = hwp_convert::from_markdown("anchor\n");
    doc.bin_streams.push(BinStream {
        name: "wrap-image".to_string(),
        data: PNG.to_vec(),
    });
    let mut data = 0u32.to_le_bytes().to_vec();
    data.extend_from_slice(&0u32.to_le_bytes());
    push_control(
        &mut doc.sections[0].paragraphs[0],
        16,
        *b"head",
        Control::Generic(generic(
            *b"head",
            data,
            vec![
                picture_paragraph(Some(TextWrap::Square)),
                picture_paragraph(Some(TextWrap::BehindText)),
            ],
        )),
    );
    let (doc, _) = to_hwp(&doc, &format!("{name}-seed.hwp"));
    let wraps: Vec<_> = pictures(&doc)
        .iter()
        .map(|p| p.placement.as_ref().map(|p| p.text_wrap))
        .collect();
    assert_eq!(
        wraps,
        [Some(TextWrap::Square), Some(TextWrap::BehindText)],
        "the seed header keeps both pictures"
    );
    doc
}

fn header_list(doc: &mut Document) -> &mut Vec<Paragraph> {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Generic(g) if g.ctrl_id == *b"head" => {
                Some(&mut g.paragraph_lists[0].paragraphs)
            }
            _ => None,
        })
        .unwrap()
}

/// A picture without a placement added at the end of a header changes no placed picture's
/// position, so the JSON publishes to `.hwp` as on main (the added picture is not written: an
/// existing limit).
#[test]
fn a_placementless_picture_added_at_the_end_of_a_raw_container_publishes() {
    let mut doc = two_picture_header("add-end");
    let mut added = picture_paragraph(None);
    if let Control::Picture(p) = &mut added.controls[0] {
        p.placement = None;
    }
    header_list(&mut doc).push(added);
    hwp_outcome(&doc, "add-end").expect("a placementless picture added at the end publishes");
}

/// Removing the last picture of a header leaves the remaining pictures at their positions, so
/// the JSON publishes to `.hwp`.
#[test]
fn removing_the_last_picture_of_a_raw_container_publishes() {
    let mut doc = two_picture_header("rm-last");
    header_list(&mut doc).pop();
    hwp_outcome(&doc, "rm-last").expect("the remaining pictures match");
}

/// A picture added at the front shifts a picture with another placement into a position whose
/// record differs: refused, naming both causes; undoing the list edit publishes.
#[test]
fn a_picture_added_at_the_front_of_a_raw_container_is_refused() {
    let original = two_picture_header("add-front");
    let mut doc = original.clone();
    let mut front = picture_paragraph(None);
    if let Control::Picture(p) = &mut front.controls[0] {
        p.placement = None;
    }
    header_list(&mut doc).insert(0, front);
    let err = hwp_outcome(&doc, "add-front").unwrap_err();
    assert!(err.contains(RAW_HWP), "{err}");
    assert!(
        err.contains("그림의 추가, 삭제, 순서 변경") && err.contains(LIST_EDIT_STEP),
        "names both causes and undoes the list edit: {err}"
    );
    assert!(err.contains(RAW_HWP_EXACT), "the exact message: {err}");
    hwp_outcome(&original, "add-front-undone").expect("undoing the list edit publishes");
}

// ── Rule B20 (#633): the outermost raw-kept control is read back the normal way, and no
//    refusal offers another format. ──

/// The section's top-level PARA_HEADER records of a `.hwp`, as stored.
fn section_paragraph_records(path: &std::path::Path) -> Vec<hwp_model::OpaqueRecord> {
    let mut container = hwp5::Hwp5Container::open(path).unwrap();
    let section = container.body_sections()[0].clone();
    let bytes = container.read_record_stream(&section).unwrap();
    let scan = hwp5::record::scan_stream(&bytes, hwp5::record::ScanMode::Strict).unwrap();
    scan.roots.iter().map(hwp5::doc_info::to_opaque).collect()
}

fn find_gso(records: &[hwp_model::OpaqueRecord]) -> Option<hwp_model::OpaqueRecord> {
    records.iter().find_map(|r| {
        if r.tag == hwp5::record::tag::CTRL_HEADER && r.data.starts_with(b" osg") {
            Some(r.clone())
        } else {
            find_gso(&r.children)
        }
    })
}

/// Codex's case: JSON holds an outer `gso ` as a Generic with raw records that, read the normal
/// way, are a Picture (SQUARE) whose caption holds a second floating picture (BEHIND_TEXT).
/// Listed as a forced Generic, the caption picture would sit at position 0; read normally the
/// outer picture is there. A JSON caption picture with the BEHIND_TEXT placement matches only
/// the forced reading, so it is refused.
#[test]
fn a_raw_gso_that_reads_as_a_picture_is_compared_the_normal_way() {
    // Records: a native SQUARE picture node, and a body paragraph holding a BEHIND_TEXT one.
    let (_, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::Square)),
        "gso-pic-a.hwp",
    );
    let (_, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::BehindText)),
        "gso-pic-b.hwp",
    );
    let outer = find_gso(&section_paragraph_records(&temp("gso-pic-a.hwp"))).unwrap();
    let inner_para = section_paragraph_records(&temp("gso-pic-b.hwp"))
        .into_iter()
        .find(|r| find_gso(std::slice::from_ref(r)).is_some())
        .unwrap();
    // A caption LIST_HEADER (table 71: paragraph count 1, then the 22-byte caption prefix)
    // followed by that paragraph, placed first among the picture's children.
    let mut caption_header = vec![0u8; 34];
    caption_header[..4].copy_from_slice(&1i32.to_le_bytes());
    let mut raw = vec![
        hwp_model::OpaqueRecord {
            tag: hwp5::record::tag::LIST_HEADER,
            data: caption_header,
            children: Vec::new(),
        },
        inner_para,
    ];
    raw.extend(outer.children.clone());

    // The reader, on those records, gives a Picture with a caption picture.
    let read = hwp5::body_text::read_raw_control(*b"gso ", &outer.data[4..], &raw);
    let Control::Picture(outer_pic) = &read else {
        panic!("the records read as a Picture: {read:?}")
    };
    let caption_pic = pictures_in(&outer_pic.caption.as_ref().expect("a caption").paragraphs);
    assert_eq!(
        caption_pic
            .first()
            .and_then(|p| p.placement.as_ref())
            .map(|p| p.text_wrap),
        Some(TextWrap::BehindText)
    );

    // JSON: the outer control as a Generic holding only the caption picture, with BEHIND_TEXT.
    let mut doc = hwp_convert::from_markdown("anchor\n");
    let mut g = generic(
        *b"gso ",
        outer.data[4..].to_vec(),
        vec![picture_with(named(
            caption_pic[0].placement.as_ref().unwrap().vert_rel_to,
            caption_pic[0].placement.as_ref().unwrap().horz_rel_to,
            caption_pic[0].placement.as_ref().unwrap().vert_align,
            caption_pic[0].placement.as_ref().unwrap().horz_align,
            TextWrap::BehindText,
        ))],
    );
    g.raw_children = raw;
    push_control(
        &mut doc.sections[0].paragraphs[0],
        11,
        *b"gso ",
        Control::Generic(g),
    );
    let err = hwp_outcome(&doc, "gso-pic").unwrap_err();
    assert!(err.contains(RAW_HWP), "{err}");
}

fn pictures_in(paragraphs: &[Paragraph]) -> Vec<Picture> {
    paragraphs
        .iter()
        .flat_map(|p| &p.controls)
        .filter_map(|c| match c {
            Control::Picture(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

/// An `{"Hwp5Code": n}` picture refused in a header, and for a native header that cannot hold
/// the placement: the exact message, no `.hwpx` step, and each restore step publishes.
#[test]
fn an_hwp5_code_refusal_offers_only_the_restore_step() {
    let set_code = |p: &mut Picture, code: u32, rel: u8| {
        let mut word = u32::from_le_bytes(p.common_data[..4].try_into().unwrap());
        word = (word & !(0x7 << 21)) | (code << 21);
        p.common_data[..4].copy_from_slice(&word.to_le_bytes());
        let mut placement = named(rel, 3, 0, 0, TextWrap::Hwp5Code(code as u8));
        placement.horz_rel_to = 3;
        p.placement = Some(placement);
    };

    // In a header: the nested picture claims code 6 (its common_data agrees), relation PAPER,
    // while the header's records still hold SQUARE.
    let original = raw_container_document(RawSite::Header, "code6-note");
    let mut doc = original.clone();
    fn first_picture(paragraphs: &mut [Paragraph]) -> Option<&mut Picture> {
        for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
            match control {
                Control::Picture(p) => return Some(p),
                Control::Generic(g) => {
                    for l in &mut g.paragraph_lists {
                        if let Some(p) = first_picture(&mut l.paragraphs) {
                            return Some(p);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    set_code(
        first_picture(&mut doc.sections[0].paragraphs).unwrap(),
        6,
        0,
    );
    let err = hwp_outcome(&doc, "code6-note").unwrap_err();
    assert!(err.contains(RAW_HWP_EXACT), "{err}");
    assert!(!err.contains(".hwpx"), "no .hwpx step for Hwp5Code: {err}");
    hwp_outcome(&original, "code6-note-restored").unwrap();

    // A native header marked inline with code 6 stored.
    let original = native_body_document("code6-hdr");
    let mut doc = original.clone();
    let p = body_picture(&mut doc);
    p.treat_as_char = false;
    set_code(p, 6, 1);
    p.common_data[0] |= 1;
    let err = hwp_outcome(&doc, "code6-hdr").unwrap_err();
    assert!(err.contains(NO_HEADER_EXACT), "{err}");
    assert!(!err.contains(".hwpx"), "no .hwpx step for Hwp5Code: {err}");
    hwp_outcome(&original, "code6-hdr-restored").unwrap();
}

// ── Rule B20 (#633): `.hwpx` copies a captured object (e.g. `hp:container`) from its raw XML,
//    so the same position rule applies to the pictures in it. ──

const RAW_HWPX: &str = "그 개체의 원래 HWPX XML을 그대로 쓰므로";

const RAW_HWP_TABLE: &str = "머리말, 꼬리말, 각주, 미주, 도형, 글상자 등 개체의 원래 레코드를 그대로 쓰므로, 그 안에서 바뀐 표 배치 방식(placement.text_wrap)";
const RAW_HWPX_TABLE: &str =
    "그 개체의 원래 HWPX XML을 그대로 쓰므로, 그 안에서 바뀐 표 배치 방식(placement.text_wrap)";

/// The first table in the paragraphs or in the lists of their Generic controls.
fn nested_table(paragraphs: &mut [Paragraph]) -> Option<&mut Table> {
    paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Table(t) => Some(t),
            Control::Generic(g) => g
                .paragraph_lists
                .iter_mut()
                .find_map(|l| nested_table(&mut l.paragraphs)),
            _ => None,
        })
}

fn nested_table_wrap(doc: &mut Document) -> &mut TextWrap {
    let table = nested_table(&mut doc.sections[0].paragraphs).expect("a nested table");
    &mut table.placement.as_mut().expect("a placement").text_wrap
}

/// A document read back from `.hwp` holding a SQUARE table inside a container that keeps its
/// `raw_children`: a header, footer, footnote or endnote. (The `.hwp` writer moves a table out
/// of a text box it builds, so only a genuine file nests one there; the check is the same.)
fn raw_table_document(id: [u8; 4], name: &str) -> Document {
    let mut inner = Paragraph::default();
    let cell_para = Paragraph::default();
    push_control(
        &mut inner,
        11,
        *b"tbl ",
        Control::Table(table(vec![cell_para], None)),
    );
    let code = if matches!(&id, b"head" | b"foot") {
        16
    } else {
        17
    };
    let seed = doc_with(
        Control::Generic(generic(id, vec![0; 8], vec![inner])),
        code,
        id,
    );
    let (mut doc, _) = to_hwp(&seed, &format!("{name}-seed.hwp"));
    assert!(
        !raw_container_records(&doc).is_empty(),
        "{name}: the container keeps its records"
    );
    assert_eq!(*nested_table_wrap(&mut doc), TextWrap::Square, "{name}");
    doc
}

/// Removes every `text_wrap` key, as in JSON exported by 2.8.0, and returns how many.
fn drop_text_wraps(value: &mut serde_json::Value) -> usize {
    match value {
        serde_json::Value::Object(map) => {
            usize::from(map.remove("text_wrap").is_some())
                + map.values_mut().map(drop_text_wraps).sum::<usize>()
        }
        serde_json::Value::Array(list) => list.iter_mut().map(drop_text_wraps).sum(),
        _ => 0,
    }
}

/// #802: the `.hwp` writer copies these containers as records, so an edited wrap of a table
/// inside one is refused instead of dropped; the unedited JSON publishes with the same records.
#[test]
fn an_edited_table_wrap_inside_a_raw_container_is_refused_for_hwp() {
    for id in [*b"head", *b"foot", *b"fn  ", *b"en  "] {
        let tag = format!("rawt-{}", String::from_utf8_lossy(&id).trim());
        let mut doc = raw_table_document(id, &tag);

        let out = temp(&format!("{tag}-same.hwp"));
        new_publishes(&json_ir(&doc, &format!("{tag}-same.json")), &out);
        assert_eq!(
            raw_container_records(&hwp5::read_document(&out).unwrap().document),
            raw_container_records(&doc),
            "{tag}: the unedited container is written as it was"
        );

        // 2.8.0 JSON has no `text_wrap` here; the stored attributes supply it.
        let legacy = json_ir(&doc, &format!("{tag}-legacy.json"));
        let text = std::fs::read_to_string(&legacy).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(drop_text_wraps(&mut value), 1, "{tag}: one wrap to drop");
        std::fs::write(&legacy, value.to_string()).unwrap();
        new_publishes(&legacy, &temp(&format!("{tag}-legacy.hwp")));

        *nested_table_wrap(&mut doc) = TextWrap::BehindText;
        let json = json_ir(&doc, &format!("{tag}-edit.json"));
        let (outcome, all) = new_outcome(&json, &temp(&format!("{tag}-edit.hwp")));
        assert_eq!(outcome, NewOutcome::RefusedInRawContainer, "{tag}: {all}");
        assert!(
            all.contains(RAW_HWP_TABLE) && all.contains("표의 text_wrap을 원래 값으로 되돌리세요"),
            "{tag}: names the table and the next step: {all}"
        );
    }
}

/// #802: the same rule for an `hp:container` copied from raw XML. TOP_AND_BOTTOM over another
/// source wrap only warns: 2.8.0 JSON reads back so when nobody edited it.
#[test]
fn an_edited_table_wrap_inside_a_raw_hwpx_container_is_refused() {
    let mut inner = Paragraph::default();
    push_control(
        &mut inner,
        11,
        *b"tbl ",
        Control::Table(table(vec![Paragraph::default()], None)),
    );
    let seed = temp("hcont-table-seed.hwpx");
    let mut body = hwp_convert::from_markdown("anchor\n");
    body.sections[0].paragraphs.push(inner);
    hwpx::write::write_document_with_report(&body, &seed).unwrap();
    let xml = hwpx_element(&seed, "tbl");
    assert!(xml.contains("textWrap=\"SQUARE\""), "{xml}");
    let original = hwpx_container_document(&[xml]);

    let mut doc = original.clone();
    assert_eq!(*nested_table_wrap(&mut doc), TextWrap::Square);
    hwpx_outcome(&doc, "hcont-table-same").unwrap();

    *nested_table_wrap(&mut doc) = TextWrap::BehindText;
    let err = hwpx_outcome(&doc, "hcont-table-edit").unwrap_err();
    assert!(
        err.contains(RAW_HWPX_TABLE) && err.contains("표의 text_wrap을 원래 값으로 되돌리세요"),
        "{err}"
    );

    *nested_table_wrap(&mut doc) = TextWrap::TopAndBottom;
    let json = json_ir(&doc, "hcont-table-legacy.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    assert_eq!(drop_text_wraps(&mut value), 1);
    std::fs::write(&json, value.to_string()).unwrap();
    let out = temp("hcont-table-legacy.hwpx");
    let (outcome, all) = new_outcome(&json, &out);
    assert_eq!(outcome, NewOutcome::Published, "{all}");
    assert!(all.contains("원래 XML의 배치 방식을 유지했습니다"), "{all}");
    assert!(hwpx_element(&out, "tbl").contains("textWrap=\"SQUARE\""));
}

/// #802: a table code outside 4-7 fits neither format, so the `new` refusal must not send the
/// user from one to the other; its advice, a code 4-7 or a named wrap, publishes.
#[test]
fn an_out_of_range_table_code_gets_advice_that_works() {
    let with = |wrap| {
        let mut t = table(vec![Paragraph::default()], None);
        t.placement.as_mut().unwrap().text_wrap = wrap;
        doc_with(Control::Table(t), 11, *b"tbl ")
    };
    let json = json_ir(&with(TextWrap::Hwp5Code(8)), "code8.json");
    for ext in ["hwp", "hwpx"] {
        let (outcome, all) = new_outcome(&json, &temp(&format!("code8.{ext}")));
        assert_ne!(outcome, NewOutcome::Published, "{ext}: {all}");
        assert!(
            all.contains("n이 4~7이 아니면 두 형식 모두 저장할 수 없으니"),
            "{ext}: {all}"
        );
    }
    for (name, wrap) in [("7", TextWrap::Hwp5Code(7)), ("square", TextWrap::Square)] {
        let json = json_ir(&with(wrap), &format!("code8-to-{name}.json"));
        new_publishes(&json, &temp(&format!("code8-to-{name}.hwp")));
    }
}

/// The first `<hp:{tag}>` element in a `.hwpx` body.
fn hwpx_element(path: &std::path::Path, tag: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("Contents/section0.xml").unwrap(), &mut xml)
        .unwrap();
    let close = format!("</hp:{tag}>");
    let start = xml.find(&format!("<hp:{tag} ")).unwrap();
    let end = xml[start..].find(&close).unwrap() + start + close.len();
    xml[start..end].to_string()
}

/// The `<hp:pic>` element a `.hwpx` save holds for a floating picture with this wrap.
fn hwpx_pic_xml(wrap: TextWrap, name: &str) -> String {
    let out = temp(&format!("{name}.hwpx"));
    hwpx::write::write_document_with_report(&document(Site::Body, Some(wrap)), &out).unwrap();
    hwpx_element(&out, "pic")
}

/// A JSON document holding an `hp:container` read from `.hwpx`: its raw XML holds a subList
/// with the given pictures, and the reader built its `paragraph_lists` from that XML.
fn hwpx_container_document(pics: &[String]) -> Document {
    let body: String = pics
        .iter()
        .map(|p| format!("<hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\">{p}</hp:run></hp:p>"))
        .collect();
    let raw = format!(
        "<hp:container id=\"1\" zOrder=\"0\" numberingType=\"PICTURE\" textWrap=\"IN_FRONT_OF_TEXT\" textFlow=\"BOTH_SIDES\" lock=\"0\" dropcapstyle=\"None\" groupLevel=\"0\"><hp:sz width=\"2000\" widthRelTo=\"ABSOLUTE\" height=\"2000\" heightRelTo=\"ABSOLUTE\" protect=\"0\"/><hp:pos treatAsChar=\"0\" affectLSpacing=\"0\" flowWithText=\"1\" allowOverlap=\"1\" holdAnchorAndSO=\"0\" vertRelTo=\"PARA\" horzRelTo=\"PARA\" vertAlign=\"TOP\" horzAlign=\"LEFT\" vertOffset=\"0\" horzOffset=\"0\"/><hp:subList id=\"\" textDirection=\"HORIZONTAL\" lineWrap=\"BREAK\" vertAlign=\"TOP\">{body}</hp:subList></hp:container>"
    );
    let section = format!(
        "<hs:sec xmlns:hs=\"s\" xmlns:hp=\"p\"><hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\">{raw}</hp:run></hp:p></hs:sec>"
    );
    let (read, _) = hwpx::read::section::parse_section(&section).unwrap();
    let mut doc = hwp_convert::from_markdown("anchor\n");
    doc.bin_streams.push(BinStream {
        name: "wrap-image".to_string(),
        data: PNG.to_vec(),
    });
    let container = read.paragraphs[0]
        .controls
        .iter()
        .find(|c| matches!(c, Control::Generic(g) if g.hwpx_raw_xml.is_some()))
        .expect("the container keeps its raw XML")
        .clone();
    push_control(&mut doc.sections[0].paragraphs[0], 11, *b"cont", container);
    doc
}

fn container_list(doc: &mut Document) -> &mut Vec<Paragraph> {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Generic(g) if g.hwpx_raw_xml.is_some() => {
                Some(&mut g.paragraph_lists[0].paragraphs)
            }
            _ => None,
        })
        .unwrap()
}

fn hwpx_outcome(doc: &Document, name: &str) -> Result<(), String> {
    let json = json_ir(doc, &format!("{name}.json"));
    let out = temp(&format!("{name}.hwpx"));
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    if ok {
        assert!(out.exists(), "{all}");
        Ok(())
    } else {
        assert!(!out.exists(), "a refusal publishes nothing: {all}");
        Err(all)
    }
}

/// A placement edit on a picture inside an `hp:container` copied from raw XML is refused for
/// `.hwpx`, with only the restore step; restoring publishes.
#[test]
fn an_edited_placement_inside_a_raw_hwpx_container_is_refused() {
    let pic = hwpx_pic_xml(TextWrap::Square, "hcont-pic");
    let original = hwpx_container_document(std::slice::from_ref(&pic));
    let placed: Vec<_> = pictures(&original)
        .iter()
        .map(|p| p.placement.as_ref().map(|p| p.text_wrap))
        .collect();
    assert_eq!(
        placed,
        [Some(TextWrap::Square)],
        "the reader lists the nested picture"
    );
    let mut doc = original.clone();
    if let Control::Picture(p) = &mut container_list(&mut doc)[0].controls[0] {
        p.placement.as_mut().unwrap().text_wrap = TextWrap::BehindText;
    }
    let err = hwpx_outcome(&doc, "hcont-edit").unwrap_err();
    assert!(err.contains(RAW_HWPX), "{err}");
    assert!(
        err.contains(LIST_EDIT_STEP) && err.contains("원래 값으로 되돌리세요"),
        "{err}"
    );
    assert!(!err.contains("출력하세요"), "no other format step: {err}");
    hwpx_outcome(&original, "hcont-restored").expect("restoring publishes");
}

/// Guards: unedited JSON, JSON without `placement`, and a placementless picture added at the
/// end of the container still publish to `.hwpx`.
#[test]
fn guard_unedited_raw_hwpx_container_json_publishes() {
    let pic = hwpx_pic_xml(TextWrap::Square, "hcont-g-pic");
    let original = hwpx_container_document(std::slice::from_ref(&pic));
    hwpx_outcome(&original, "hcont-g-unedited").unwrap();
    let mut doc = original.clone();
    if let Control::Picture(p) = &mut container_list(&mut doc)[0].controls[0] {
        p.placement = None;
    }
    hwpx_outcome(&doc, "hcont-g-none").unwrap();
    let mut doc = original;
    let mut added = picture_paragraph(None);
    if let Control::Picture(p) = &mut added.controls[0] {
        p.placement = None;
    }
    container_list(&mut doc).push(added);
    hwpx_outcome(&doc, "hcont-g-added").unwrap();
}

/// Guard: the local `.hwpx` fixtures, exported to JSON unedited, pass the `.hwpx` check.
#[test]
fn guard_unedited_hwpx_fixture_json_passes_the_hwpx_check() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hwpx");
    if fixture_skip::fixture_missing(&dir.join("minimal.hwpx")) {
        return;
    }
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "hwpx") {
            continue;
        }
        let Ok(read) = hwpx::read_document(&path) else {
            continue;
        };
        let json = hwp_convert::to_json(&read.document, true, true).unwrap();
        let jpath = temp(&format!("hfixture-{checked}.json"));
        let out = temp(&format!("hfixture-{checked}.hwpx"));
        std::fs::write(&jpath, json).unwrap();
        let (ok, all) = run(&[
            "new".as_ref(),
            "--from".as_ref(),
            jpath.as_os_str(),
            "-o".as_ref(),
            out.as_os_str(),
        ]);
        let refused = !ok && (all.contains(RAW_HWPX) || all.contains("JSON IR의 떠 있는 그림"));
        assert!(
            !refused,
            "fixture {checked}: unedited JSON is refused by the .hwpx check"
        );
        checked += 1;
    }
    assert!(checked > 0);
}

/// Commands that only read JSON IR (`cat`, `render`) still load an out-of-range placement, as
/// on main; `new` refuses the same JSON for both formats.
#[test]
fn reading_commands_accept_an_out_of_range_placement_and_new_refuses_it() {
    let mut doc = document(Site::Body, Some(TextWrap::Square));
    body_picture(&mut doc)
        .placement
        .as_mut()
        .unwrap()
        .vert_rel_to = 3;
    let json = json_ir(&doc, "oor.json");
    let (ok, all) = run(&["cat".as_ref(), json.as_os_str()]);
    assert!(ok, "cat loads it: {all}");
    // An SVG render draws no text glyph from the anchor paragraph that needs a font to load
    // the document; only success is asserted, never output.
    let svg = temp("oor.svg");
    let (ok, all) = run(&[
        "render".as_ref(),
        json.as_os_str(),
        "--format".as_ref(),
        "svg".as_ref(),
        "-o".as_ref(),
        svg.as_os_str(),
    ]);
    assert!(ok, "render loads it: {all}");
    for ext in ["hwp", "hwpx"] {
        let (outcome, all) = new_outcome(&json, &temp(&format!("oor.{ext}")));
        assert_eq!(outcome, NewOutcome::RefusedBeforeWriting, "{ext}: {all}");
    }
}

// ── Rule B20 (#633): only a floating picture with a `placement` takes its position from the
//    JSON; every other picture read from `.hwp` keeps its stored header, as on main. ──

/// A native body picture with nonzero stored offsets (1000 vertical, 1500 horizontal).
fn native_with_offsets(name: &str) -> (Document, Vec<u8>) {
    let mut seed = document(Site::Body, Some(TextWrap::Square));
    body_picture(&mut seed).vert_offset = 1000;
    body_picture(&mut seed).horz_offset = 1500;
    let (mut doc, _) = to_hwp(&seed, &format!("{name}-seed.hwp"));
    let p = body_picture(&mut doc);
    assert_eq!((p.vert_offset, p.horz_offset), (1000, 1500));
    let header = p.common_data.clone();
    (doc, header)
}

/// JSON text for a document with the body picture's offset fields removed.
fn json_without_offsets(doc: &Document, name: &str) -> PathBuf {
    let mut value: serde_json::Value =
        serde_json::from_str(&hwp_convert::to_json(doc, true, true).unwrap()).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                if let Some(serde_json::Value::Object(pic)) = map.get_mut("Picture") {
                    pic.remove("vert_offset");
                    pic.remove("horz_offset");
                }
                for (_, child) in map.iter_mut() {
                    strip(child);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut value);
    let path = temp(&format!("{name}.json"));
    std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    path
}

fn new_hwp(json: &std::path::Path, name: &str) -> Document {
    let out = temp(&format!("{name}.hwp"));
    let (ok, all) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    assert!(ok, "{name}: {all}");
    hwp5::read_document(&out).unwrap().document
}

fn written_header(doc: &Document) -> Vec<u8> {
    pictures(doc)[0].common_data.clone()
}

/// A floating picture without `placement`, offsets missing from the JSON: the header stays
/// byte-identical, as on main (its stored 1000/1500).
#[test]
fn a_placementless_picture_with_missing_offsets_keeps_its_header() {
    let (mut doc, header) = native_with_offsets("np-missing");
    body_picture(&mut doc).placement = None;
    let back = new_hwp(&json_without_offsets(&doc, "np-missing"), "np-missing");
    assert_eq!(written_header(&back), header, "the stored header is kept");
}

/// A floating picture without `placement`, offsets edited in JSON: the header stays
/// byte-identical, as on main.
#[test]
fn a_placementless_picture_with_edited_offsets_keeps_its_header() {
    let (mut doc, header) = native_with_offsets("np-edited");
    let p = body_picture(&mut doc);
    p.placement = None;
    p.vert_offset = 2222;
    p.horz_offset = 3333;
    let back = new_hwp(&json_ir(&doc, "np-edited.json"), "np-edited");
    assert_eq!(written_header(&back), header, "the stored header is kept");
}

/// Guard: an inline picture, offsets missing from the JSON: the whole header is unchanged.
#[test]
fn an_inline_picture_with_missing_offsets_keeps_its_header() {
    let (mut doc, _) = native_with_offsets("in-missing");
    let p = body_picture(&mut doc);
    p.treat_as_char = true;
    p.common_data[0] |= 1;
    let header = p.common_data.clone();
    let back = new_hwp(&json_without_offsets(&doc, "in-missing"), "in-missing");
    assert_eq!(written_header(&back), header, "the stored header is kept");
}

/// Guard: an inline picture, offsets edited in JSON: the whole header is unchanged, as on main.
#[test]
fn an_inline_picture_with_edited_offsets_keeps_its_header() {
    let (mut doc, _) = native_with_offsets("in-edited");
    let p = body_picture(&mut doc);
    p.treat_as_char = true;
    p.common_data[0] |= 1;
    p.vert_offset = 2222;
    p.horz_offset = 3333;
    let header = p.common_data.clone();
    let back = new_hwp(&json_ir(&doc, "in-edited.json"), "in-edited");
    assert_eq!(written_header(&back), header, "the stored header is kept");
}

/// Guards: with a `placement`, the JSON position reaches `.hwp`: an edited offset, an explicit
/// 0, and a missing offset (its JSON default, 0).
#[test]
fn a_placed_picture_takes_its_offsets_from_the_json() {
    let (mut doc, _) = native_with_offsets("pl-edited");
    body_picture(&mut doc).vert_offset = 2222;
    body_picture(&mut doc).horz_offset = 3333;
    let back = new_hwp(&json_ir(&doc, "pl-edited.json"), "pl-edited");
    assert_eq!(
        (
            pictures(&back)[0].vert_offset,
            pictures(&back)[0].horz_offset
        ),
        (2222, 3333)
    );

    let (mut doc, _) = native_with_offsets("pl-zero");
    body_picture(&mut doc).vert_offset = 0;
    body_picture(&mut doc).horz_offset = 0;
    let back = new_hwp(&json_ir(&doc, "pl-zero.json"), "pl-zero");
    assert_eq!(
        (
            pictures(&back)[0].vert_offset,
            pictures(&back)[0].horz_offset
        ),
        (0, 0)
    );

    let (doc, _) = native_with_offsets("pl-missing");
    assert!(pictures(&doc)[0].placement.is_some());
    let back = new_hwp(&json_without_offsets(&doc, "pl-missing"), "pl-missing");
    assert_eq!(
        (
            pictures(&back)[0].vert_offset,
            pictures(&back)[0].horz_offset
        ),
        (0, 0)
    );
}

/// OCR's case: an edited picture with a named wrap in a header, and an unchanged
/// `{"Hwp5Code": 6}` picture in the body (which `.hwpx` would refuse). The `.hwp` refusal is the
/// exact raw-container message with no `.hwpx` step; restoring the header picture publishes.
#[test]
fn a_header_refusal_never_suggests_hwpx_even_with_another_code_picture() {
    let original = raw_container_document(RawSite::Header, "ocr-mixed");
    let mut base = original.clone();
    // A native body picture whose stored code is 6, kept as read.
    let (code_doc, _) = to_hwp(
        &document(Site::Body, Some(TextWrap::Square)),
        "ocr-mixed-code.hwp",
    );
    let mut code_pic = pictures(&code_doc)[0].clone();
    let mut word = u32::from_le_bytes(code_pic.common_data[..4].try_into().unwrap());
    word = (word & !(0x7 << 21)) | (6 << 21);
    code_pic.common_data[..4].copy_from_slice(&word.to_le_bytes());
    code_pic.placement =
        hwp_model::control::picture_placement_from_common_data(&code_pic.common_data);
    assert_eq!(
        code_pic.placement.as_ref().map(|p| p.text_wrap),
        Some(TextWrap::Hwp5Code(6))
    );
    push_control(
        &mut base.sections[0].paragraphs[0],
        11,
        *b"gso ",
        Control::Picture(code_pic),
    );
    base.bin_streams = code_doc.bin_streams.clone();

    let mut doc = base.clone();
    set_placements_in_header(&mut doc, named(0, 2, 1, 2, TextWrap::BehindText));
    let err = hwp_outcome(&doc, "ocr-mixed").unwrap_err();
    assert!(err.contains(RAW_HWP_EXACT), "the exact message: {err}");
    assert!(!err.contains(".hwpx"), "no .hwpx advice: {err}");
    // The restore step: the header picture back to its original placement publishes.
    hwp_outcome(&base, "ocr-mixed-restored").expect("restoring the header picture publishes");
}

fn set_placements_in_header(doc: &mut Document, placement: GsoPlacement) {
    for control in doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
    {
        if let Control::Generic(g) = control
            && g.ctrl_id == *b"head"
        {
            for l in &mut g.paragraph_lists {
                for c in l.paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
                    if let Control::Picture(p) = c {
                        p.placement = Some(placement.clone());
                    }
                }
            }
        }
    }
}

/// Rule B20 (#633), OCR finding: our default picture read from `.hwp` with one relation or
/// alignment edited in its JSON `placement` is no longer our default, because the HWPX writer
/// writes that placement. `new` to `.hwpx` refuses with the wrap loss (it used to publish with
/// no report), and the error's first step, `.hwp`, keeps the edited field and code 5.
fn an_edited_default_placement_is_reported(field: &str, edit: &dyn Fn(&mut GsoPlacement)) {
    let mut doc = hwp5_default(&format!("dpl-{field}-seed.hwp"), None);
    edit_picture(&mut doc, &|p| {
        let placement = p.placement.as_mut().expect("the reader fills a placement");
        assert_eq!(placement.text_wrap, TextWrap::Hwp5Code(5));
        edit(placement);
    });
    let expected = the_picture(&doc, Site::Body).placement.unwrap();
    let json = json_ir(&doc, &format!("dpl-{field}.json"));
    let hwpx_out = temp(&format!("dpl-{field}.hwpx"));
    assert_new_refuses(&json, &hwpx_out);

    let hwp_out = temp(&format!("dpl-{field}.hwp"));
    new_publishes(&json, &hwp_out);
    assert_eq!(hwp_wrap_codes(&hwp_out), vec![5], "{field}: code 5 stays");
    let back = read_back_placement(&hwp_out).unwrap();
    assert_eq!(
        (
            back.vert_rel_to,
            back.horz_rel_to,
            back.vert_align,
            back.horz_align
        ),
        (
            expected.vert_rel_to,
            expected.horz_rel_to,
            expected.vert_align,
            expected.horz_align
        ),
        "{field}: the edited field stays"
    );
}

#[test]
fn an_edited_default_vert_rel_to_is_reported() {
    an_edited_default_placement_is_reported("vrel", &|p| {
        assert_eq!(p.vert_rel_to, 2);
        p.vert_rel_to = 1;
    });
}

#[test]
fn an_edited_default_horz_rel_to_is_reported() {
    an_edited_default_placement_is_reported("hrel", &|p| {
        assert_eq!(p.horz_rel_to, 3);
        p.horz_rel_to = 2;
    });
}

#[test]
fn an_edited_default_vert_align_is_reported() {
    an_edited_default_placement_is_reported("valign", &|p| {
        assert_eq!(p.vert_align, 0);
        p.vert_align = 1;
    });
}

#[test]
fn an_edited_default_horz_align_is_reported() {
    an_edited_default_placement_is_reported("halign", &|p| {
        assert_eq!(p.horz_align, 0);
        p.horz_align = 1;
    });
}

/// Guard: our unedited default with its read `placement`, and with none, still publishes to
/// `.hwpx` with no wrap loss.
#[test]
fn guard_the_unedited_default_with_or_without_placement_publishes_to_hwpx() {
    let doc = hwp5_default("dpl-guard-seed.hwp", None);
    let json = json_ir(&doc, "dpl-guard.json");
    new_publishes(&json, &temp("dpl-guard.hwpx"));
    let mut bare = doc;
    edit_picture(&mut bare, &|p| p.placement = None);
    let json = json_ir(&bare, "dpl-guard-bare.json");
    new_publishes(&json, &temp("dpl-guard-bare.hwpx"));
}

#[test]
fn measured_floating_picture_settings_cross_the_format_boundary() {
    let probe = hwpx_pic_xml(TextWrap::Square, "position-settings-seed")
        .replace("vertRelTo=\"PAGE\"", "vertRelTo=\"PARA\"")
        .replace("horzRelTo=\"PAGE\"", "horzRelTo=\"PARA\"");
    let variants = [
        (
            "control",
            "affectLSpacing=\"0\"",
            "affectLSpacing=\"0\"",
            1 << 14,
            0,
            [0; 4],
        ),
        (
            "affect-line-spacing",
            "affectLSpacing=\"0\"",
            "affectLSpacing=\"1\"",
            (1 << 14) | (1 << 2),
            0,
            [0; 4],
        ),
        (
            "flow-with-text",
            "flowWithText=\"0\"",
            "flowWithText=\"1\"",
            (1 << 14) | (1 << 13),
            0,
            [0; 4],
        ),
        (
            "allow-overlap",
            "allowOverlap=\"1\"",
            "allowOverlap=\"0\"",
            0,
            0,
            [0; 4],
        ),
        (
            "hold-anchor",
            "holdAnchorAndSO=\"0\"",
            "holdAnchorAndSO=\"1\"",
            1 << 14,
            1,
            [0; 4],
        ),
        (
            "outer-margins",
            "outMargin left=\"0\" right=\"0\" top=\"0\" bottom=\"0\"",
            "outMargin left=\"283\" right=\"567\" top=\"850\" bottom=\"1134\"",
            1 << 14,
            0,
            [283, 567, 850, 1134],
        ),
    ];
    for (name, before, after, bits, hold, margins) in variants {
        let pic_xml = probe.replace(before, after);
        let section = format!(
            "<hs:sec xmlns:hs=\"s\" xmlns:hp=\"p\"><hp:p paraPrIDRef=\"0\" styleIDRef=\"0\"><hp:run charPrIDRef=\"0\">{pic_xml}</hp:run></hp:p></hs:sec>"
        );
        let (section, _) = hwpx::read::section::parse_section(&section).unwrap();
        let mut doc = document(Site::Body, Some(TextWrap::Square));
        let mut imported = section.paragraphs[0]
            .controls
            .iter()
            .find_map(|control| {
                if let Control::Picture(picture) = control {
                    Some(picture.clone())
                } else {
                    None
                }
            })
            .unwrap();
        let picture = body_picture(&mut doc);
        imported.bin_ref = picture.bin_ref.clone();
        *picture = imported;

        let check_header = |pic: &Picture| {
            assert_eq!(
                attr(pic) & ((1 << 2) | (1 << 13) | (1 << 14)),
                bits,
                "{name}: flag bits"
            );
            assert_eq!(pic.common_data[36], hold, "{name}: hold anchor");
            let actual = std::array::from_fn(|i| {
                let n = 24 + 2 * i;
                u16::from_le_bytes(pic.common_data[n..n + 2].try_into().unwrap())
            });
            assert_eq!(actual, margins, "{name}: four margins");
        };
        let (hwp, _) = to_hwp(&doc, &format!("position-settings-{name}.hwp"));
        check_header(&the_picture(&hwp, Site::Body));
        let (hwp_again, _) = to_hwp(&hwp, &format!("position-settings-{name}-native.hwp"));
        check_header(&the_picture(&hwp_again, Site::Body));
        for (label, input) in [("from-hwpx", &doc), ("from-hwp", &hwp)] {
            let (hwpx, _) = to_hwpx(input, &format!("position-settings-{name}-{label}.hwpx"));
            let (hwp, _) = to_hwp(&hwpx, &format!("position-settings-{name}-{label}.hwp"));
            check_header(&the_picture(&hwp, Site::Body));
        }
    }
}

fn measured_placement(settings: hwp_model::control::PicturePositionSettings) -> GsoPlacement {
    GsoPlacement {
        picture_settings: Some(settings),
        ..named(2, 3, 0, 0, TextWrap::Square)
    }
}

#[test]
fn native_picture_settings_preserve_every_flag_combination_and_other_header_bytes() {
    use hwp_model::control::PicturePositionSettings;

    let mut doc = native_body_document("position-settings-native-bits");
    let p = body_picture(&mut doc);
    p.placement = Some(measured_placement(PicturePositionSettings::default()));
    for extra_bit in [0, 1 << 31] {
        for bits in 0..16u8 {
            let settings = PicturePositionSettings {
                affect_line_spacing: bits & 1 != 0,
                flow_with_text: bits & 2 != 0,
                allow_overlap: bits & 4 != 0,
                hold_anchor: bits & 8 != 0,
                out_margins: [283, 567, 850, 1134],
            };
            p.placement.as_mut().unwrap().picture_settings = Some(settings);
            let word = (attr(p) & !(1 << 31)) | extra_bit;
            p.common_data[..4].copy_from_slice(&word.to_le_bytes());
            p.common_data[37] = 0x80;
            let written = hwp_model::control::hwp5_picture_header(p, true);
            assert_eq!(written[37..], p.common_data[37..]);
            assert_eq!(
                u32::from_le_bytes(written[..4].try_into().unwrap()) & (1 << 31),
                extra_bit
            );

            let mut native = p.clone();
            native.common_data = written.clone();
            native.placement = hwp_model::control::picture_placement_from_common_data(&written);
            assert_eq!(
                native.placement.as_ref().unwrap().picture_settings,
                Some(settings)
            );
            assert_eq!(
                hwp_model::control::hwp5_picture_header(&native, true),
                written
            );
            native.placement.as_mut().unwrap().picture_settings = None;
            assert_eq!(
                hwp_model::control::hwp5_picture_header(&native, true),
                written,
                "older JSON without the group must keep native values"
            );
        }
    }
}

#[test]
fn an_incomplete_hwpx_group_retains_the_b20_placement() {
    let pic = hwpx_pic_xml(TextWrap::Square, "position-settings-partial")
        .replace("vertRelTo=\"PAGE\"", "vertRelTo=\"PARA\"")
        .replace("horzRelTo=\"PAGE\"", "horzRelTo=\"PARA\"");

    for changed in [
        pic.replace(" holdAnchorAndSO=\"0\"", ""),
        pic.replace("flowWithText=\"0\"", "flowWithText=\"unknown\""),
        pic.replace("<hp:outMargin left=\"0\"", "<hp:outMargin left=\"65536\""),
        pic.replace("<hp:outMargin left=\"0\"", "<hp:outMargin"),
    ] {
        let doc = hwpx_container_document(&[changed]);
        let placement = pictures(&doc)[0].placement.clone().unwrap();
        assert_eq!(placement, named(2, 3, 0, 0, TextWrap::Square));
        assert!(
            serde_json::to_value(&placement)
                .unwrap()
                .get("picture_settings")
                .is_none()
        );
    }
}

#[test]
fn edited_picture_settings_in_raw_hwpx_containers_are_refused() {
    let xml = hwpx_pic_xml(TextWrap::Square, "position-settings-container")
        .replace("vertRelTo=\"PAGE\"", "vertRelTo=\"PARA\"")
        .replace("horzRelTo=\"PAGE\"", "horzRelTo=\"PARA\"");
    let original = hwpx_container_document(&[xml]);
    let mut changed = original.clone();
    let Control::Picture(p) = &mut container_list(&mut changed)[0].controls[0] else {
        panic!("expected picture inside copied XML");
    };
    p.placement
        .as_mut()
        .unwrap()
        .picture_settings
        .as_mut()
        .unwrap()
        .hold_anchor = true;
    let err = hwpx_outcome(&changed, "position-settings-container-edit").unwrap_err();
    assert!(err.contains(RAW_HWPX) && err.contains("placement"), "{err}");
    hwpx_outcome(&original, "position-settings-container-restored").unwrap();
}

#[test]
fn json_picture_settings_are_written_or_refused_without_creating_a_file() {
    use hwp_model::control::PicturePositionSettings;

    let mut measured = document(Site::Body, Some(TextWrap::Square));
    let settings = PicturePositionSettings {
        hold_anchor: true,
        out_margins: [283, 567, 850, 1134],
        ..Default::default()
    };
    body_picture(&mut measured).placement = Some(measured_placement(settings));
    let json = json_ir(&measured, "position-settings-authoring.json");
    for suffix in ["hwpx", "hwp"] {
        let out = temp(&format!("position-settings-authoring.{suffix}"));
        new_publishes(&json, &out);
        assert_eq!(
            read_back_placement(&out).unwrap().picture_settings,
            Some(settings)
        );
    }
    let complete = std::fs::read_to_string(&json).unwrap();
    let group_start = complete.find("\"picture_settings\"").unwrap();
    let field = complete[group_start..].find("\"flow_with_text\"").unwrap() + group_start;
    let comma = complete[field..].find(',').unwrap() + field;
    let mut partial = complete;
    partial.replace_range(field..=comma, "");
    let partial_json = temp("position-settings-authoring-partial.json");
    std::fs::write(&partial_json, partial).unwrap();
    let out = temp("position-settings-authoring-partial.hwp");
    let (ok, diagnostic) = run(&[
        "new".as_ref(),
        "--from".as_ref(),
        partial_json.as_os_str(),
        "-o".as_ref(),
        out.as_os_str(),
    ]);
    assert!(!ok, "{diagnostic}");
    assert!(!out.exists());
    assert!(diagnostic.contains("flow_with_text"), "{diagnostic}");
    for (name, inline) in [("inline", true), ("unmeasured", false)] {
        let mut changed = measured.clone();
        let p = body_picture(&mut changed);
        p.treat_as_char = inline;
        if !inline {
            p.placement.as_mut().unwrap().vert_rel_to = 1;
        }
        for (suffix, publish) in [
            ("hwp", hwp_outcome as fn(&Document, &str) -> _),
            ("hwpx", hwpx_outcome),
        ] {
            let tag = format!("position-settings-{name}-{suffix}");
            let err = publish(&changed, &tag).unwrap_err();
            assert!(
                err.contains("picture_settings") && err.contains("지우세요"),
                "{err}"
            );
            let mut restored = changed.clone();
            body_picture(&mut restored)
                .placement
                .as_mut()
                .unwrap()
                .picture_settings = None;
            publish(&restored, &format!("{tag}-restored")).unwrap();
        }
    }
}

#[test]
fn an_unrecognized_native_hold_anchor_byte_preserves_native_data_and_refuses_json_edit() {
    use hwp_model::control::PicturePositionSettings;

    let mut original = native_body_document("position-settings-native-unmeasured");
    let p = body_picture(&mut original);
    p.placement = Some(measured_placement(PicturePositionSettings::default()));
    p.common_data = hwp_model::control::hwp5_picture_header(p, true);
    p.common_data[36] = 0x80;
    p.placement = hwp_model::control::picture_placement_from_common_data(&p.common_data);
    assert!(p.placement.as_ref().unwrap().picture_settings.is_none());
    assert_eq!(hwp_model::control::hwp5_picture_header(p, true)[36], 0x80);

    let mut changed = original.clone();
    let settings = PicturePositionSettings {
        hold_anchor: true,
        ..Default::default()
    };
    body_picture(&mut changed).placement = Some(measured_placement(settings));
    let err = hwp_outcome(&changed, "position-settings-native-unmeasured-edit").unwrap_err();
    assert!(
        err.contains("common_data") && err.contains("picture_settings"),
        "{err}"
    );
    hwp_outcome(&original, "position-settings-native-unmeasured-restored").unwrap();
}

#[test]
fn edited_picture_settings_in_raw_hwp_containers_are_refused() {
    use hwp_model::control::PicturePositionSettings;

    let mut seed = hwp_convert::from_markdown("anchor");
    seed.bin_streams.push(BinStream {
        name: "wrap-image".into(),
        data: PNG.to_vec(),
    });
    let data = vec![0; 8];
    let settings = PicturePositionSettings {
        hold_anchor: true,
        ..Default::default()
    };
    push_control(
        &mut seed.sections[0].paragraphs[0],
        16,
        *b"head",
        Control::Generic(generic(
            *b"head",
            data,
            vec![picture_with(measured_placement(settings))],
        )),
    );
    let (original, _) = to_hwp(&seed, "position-settings-native-container.hwp");
    let mut changed = original.clone();
    let Control::Picture(p) = &mut header_list(&mut changed)[0].controls[0] else {
        panic!("expected picture inside native raw container");
    };
    let group = p
        .placement
        .as_mut()
        .unwrap()
        .picture_settings
        .as_mut()
        .unwrap();
    assert!(group.hold_anchor);
    group.hold_anchor = false;
    let err = hwp_outcome(&changed, "position-settings-native-container-edit").unwrap_err();
    assert!(err.contains(RAW_HWP) && err.contains("placement"), "{err}");
    hwp_outcome(&original, "position-settings-native-container-restored").unwrap();
}

#[test]
fn unsupported_picture_settings_are_reported_by_name() {
    use hwp_model::control::PicturePositionSettings;

    let mut doc = document(Site::Body, Some(TextWrap::Square));
    let settings = PicturePositionSettings {
        flow_with_text: true,
        ..Default::default()
    };
    let mut placement = measured_placement(settings);
    placement.vert_rel_to = 1;
    body_picture(&mut doc).placement = Some(placement);

    let (_, report) = to_hwpx(&doc, "position-settings-loss.hwpx");
    assert_eq!(report.preservation.events.len(), 1);
    assert_eq!(
        report.preservation.events[0].code,
        PreservationCode::PictureFlowWithTextUnrepresentable,
    );
    let (_, taken) = to_hwp(&doc, "position-settings-loss.hwp");
    assert!(
        taken
            .preservation
            .events
            .iter()
            .any(|e| e.code == PreservationCode::PictureFlowWithTextUnrepresentable),
        "{taken:?}"
    );
}
