//! #600 GE-6: a figure or table caption number (atno kind 3 or 4) keeps its kind and number
//! through HWPX -> HWPX and HWPX -> HWP5 -> read. The payloads are the one shape
//! measured in genuine Hancom-saved files: props 3 (figure) or 4 (table), the number, then six
//! zero bytes (한글문서파일형식 5.0 §4.3.10.5). The exact XML is pinned by the hwpx unit tests.

use hwp_model::{Caption, CaptionDirection, CaptionSide, Control, GenericControl, HwpChar};

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

/// A complete 1x1 transparent PNG, including valid CRCs and an IEND chunk.
const VALID_PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

/// Genuine figure 7 and table 4 payloads.
const FIGURE_7: [u8; 12] = [3, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0];
const TABLE_4: [u8; 12] = [4, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0];

/// A caption whose paragraph holds the label text and one atno control with `payload`.
fn numbered_caption(label: &str, payload: [u8; 12]) -> Caption {
    let mut paragraph = hwp_model::Paragraph::default();
    paragraph.chars.extend(label.chars().map(HwpChar::Text));
    paragraph.chars.push(HwpChar::ExtCtrl {
        code: 18,
        ctrl_id: *b"atno",
        payload: vec![b'o', b'n', b't', b'a', 0, 0, 0, 0, 0, 0, 0, 0],
        ctrl_index: Some(0),
    });
    paragraph.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"atno",
        data: payload.to_vec(),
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
    Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 850,
        width: None,
        last_width: 0,
        paragraphs: vec![paragraph],
    }
}

/// A document with a table captioned "Table 4" and a picture captioned "Fig. 7".
fn captioned_document() -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("| Header |\n| --- |\n| Value |\n\nbody\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("generated table");
    table.caption = Some(numbered_caption("Table ", TABLE_4));

    let picture = hwp_model::Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: hwp_model::HwpUnit(1000),
        height: hwp_model::HwpUnit(500),
        treat_as_char: true,
        z_order: 0,
        vert_offset: 0,
        horz_offset: 0,
        description: None,
        crop: None,
        flip: 0,
        rotation: None,
        brightness: 0,
        contrast: 0,
        effect_flags: 0,
        effects_raw: Vec::new(),
        placement: None,
        caption: Some(numbered_caption("Fig. ", FIGURE_7)),
        bin_ref: hwp_model::BinRef::ItemRef("img".to_string()),
        extras: Vec::new(),
    };
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let para = doc.sections[0]
        .paragraphs
        .last_mut()
        .expect("body paragraph");
    para.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"gso ",
        payload: Vec::new(),
        ctrl_index: Some(para.controls.len() as u32),
    });
    para.controls.push(Control::Picture(picture));
    doc
}

/// The atno payloads inside the table caption and the picture caption, in that order.
fn caption_numbers(doc: &hwp_model::Document) -> Vec<Vec<u8>> {
    let atno = |caption: Option<&Caption>| -> Vec<u8> {
        caption
            .expect("caption")
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .find_map(|control| match control {
                Control::Generic(g) if g.ctrl_id == *b"atno" => Some(g.data.clone()),
                _ => None,
            })
            .expect("caption number")
    };
    let controls = || {
        doc.sections[0]
            .paragraphs
            .iter()
            .flat_map(|paragraph| &paragraph.controls)
    };
    let table = controls().find_map(|c| match c {
        Control::Table(t) => Some(atno(t.caption.as_ref())),
        _ => None,
    });
    let picture = controls().find_map(|c| match c {
        Control::Picture(p) => Some(atno(p.caption.as_ref())),
        _ => None,
    });
    vec![
        table.expect("table caption number"),
        picture.expect("picture caption number"),
    ]
}

#[test]
fn caption_numbers_keep_kind_and_number_through_hwpx_and_hwp5() {
    let doc = captioned_document();

    // HWPX -> HWPX.
    let first = temp_path::TempPath::new("hwp5-auto-num-kinds", "first.hwpx");
    hwpx::write_document(&doc, &first).unwrap();
    let from_hwpx = hwpx::read_document(&first).unwrap().document;
    assert_eq!(
        caption_numbers(&from_hwpx),
        [TABLE_4.to_vec(), FIGURE_7.to_vec()],
        "HWPX -> HWPX"
    );
    let second = temp_path::TempPath::new("hwp5-auto-num-kinds", "second.hwpx");
    hwpx::write_document(&from_hwpx, &second).unwrap();
    assert_eq!(
        caption_numbers(&hwpx::read_document(&second).unwrap().document),
        [TABLE_4.to_vec(), FIGURE_7.to_vec()],
        "HWPX -> HWPX -> HWPX"
    );

    // HWPX -> HWP5 -> read, then back to HWPX.
    let hwp = temp_path::TempPath::new("hwp5-auto-num-kinds", "from-hwpx.hwp");
    hwp5::write_document(&from_hwpx, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp = hwp5::read_document(&hwp).unwrap().document;
    assert_eq!(
        caption_numbers(&from_hwp),
        [TABLE_4.to_vec(), FIGURE_7.to_vec()],
        "HWPX -> HWP5 -> read"
    );
    let back = temp_path::TempPath::new("hwp5-auto-num-kinds", "back.hwpx");
    hwpx::write_document(&from_hwp, &back).unwrap();
    assert_eq!(
        caption_numbers(&hwpx::read_document(&back).unwrap().document),
        [TABLE_4.to_vec(), FIGURE_7.to_vec()],
        "HWPX -> HWP5 -> HWPX"
    );
}
