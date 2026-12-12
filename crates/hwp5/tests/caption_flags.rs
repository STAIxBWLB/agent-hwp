//! Captioned HWP5 objects need the common-header caption bit and a final caption paragraph flag.

use hwp_model::{
    BinStream, Caption, CaptionDirection, CaptionSide, Control, Document, Equation, GenericControl,
    HwpChar, HwpUnit, Paragraph, Picture,
};

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

const CAPTION_OBJECT_BIT: u32 = 0x2000_0000;

const VALID_PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn caption(lines: &[&str]) -> Caption {
    Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs: lines
            .iter()
            .map(|line| Paragraph {
                chars: line.chars().map(HwpChar::Text).collect(),
                ..Paragraph::default()
            })
            .collect(),
    }
}

fn picture(caption: Option<Caption>) -> Picture {
    Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: HwpUnit(1000),
        height: HwpUnit(500),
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
        caption,
        bin_ref: hwp_model::BinRef::ItemRef("caption-image.png".to_string()),
        extras: Vec::new(),
    }
}

fn generic_shape(caption: Option<Caption>) -> GenericControl {
    GenericControl {
        ctrl_id: *b"gso ",
        // GSO common attributes, with the caption bit initially clear.
        data: vec![0; 42],
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

fn push_control(paragraph: &mut Paragraph, ctrl_id: [u8; 4], control: Control) {
    let index = paragraph.controls.len() as u32;
    paragraph.chars.push(HwpChar::ExtCtrl {
        code: 11,
        ctrl_id,
        payload: vec![0; 12],
        ctrl_index: Some(index),
    });
    paragraph.controls.push(control);
}

fn captioned_document() -> Document {
    let mut doc = hwp_convert::from_markdown(
        "| Field | Value |\n| --- | --- |\n| alpha | one |\n\nAnchor paragraph.\n",
    );
    doc.bin_streams.push(BinStream {
        name: "caption-image.png".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });

    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("markdown table");
    table.caption = Some(caption(&["Table caption first", "Table caption last"]));
    push_control(
        &mut table.cells[0].paragraphs[0],
        *b"gso ",
        Control::Picture(picture(Some(caption(&[
            "Cell picture first",
            "Cell picture last",
        ])))),
    );

    let anchor = doc.sections[0]
        .paragraphs
        .last_mut()
        .expect("anchor paragraph");
    push_control(
        anchor,
        *b"gso ",
        Control::Picture(picture(Some(caption(&[
            "Picture caption first",
            "Picture caption last",
        ])))),
    );
    push_control(
        anchor,
        *b"gso ",
        Control::Generic(generic_shape(Some(caption(&[
            "Shape caption first",
            "Shape caption last",
        ])))),
    );
    push_control(
        anchor,
        *b"eqed",
        Control::Generic(GenericControl {
            ctrl_id: *b"eqed",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: Some(Box::new(Equation {
                script: "x".to_string(),
                width: 1000,
                height: 500,
                ..Equation::authored()
            })),
            column_def: None,
            caption: Some(caption(&[
                "Equation caption first",
                "Equation caption last",
            ])),
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    );
    doc
}

fn roundtrip(doc: &Document, name: &str) -> Document {
    let path = temp_path::TempPath::new("hwp5-caption-flags", name);
    hwp5::write_document(doc, &path, &hwp5::WriteOptions::default()).unwrap();
    hwp5::read_document(&path).unwrap().document
}

fn first_attr(common_data: &[u8]) -> u32 {
    u32::from_le_bytes(common_data[0..4].try_into().unwrap())
}

fn assert_caption_paragraph_flags(paragraphs: &[Paragraph]) {
    let flags: Vec<bool> = paragraphs
        .iter()
        .map(|paragraph| paragraph.header.chars_flags & 0x80 != 0)
        .collect();
    assert_eq!(
        flags,
        [false, true],
        "only a caption list's last paragraph is marked"
    );
}

fn assert_caption_flags(caption: &Caption) {
    assert_caption_paragraph_flags(&caption.paragraphs);
}

fn direct_controls(doc: &Document) -> impl Iterator<Item = &Control> {
    doc.sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|paragraph| &paragraph.controls)
}

#[test]
fn captioned_table_common_header_sets_bit_29() {
    let back = roundtrip(&captioned_document(), "table");
    let table = direct_controls(&back)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("written table");
    assert_ne!(first_attr(&table.common_data) & CAPTION_OBJECT_BIT, 0);
}

#[test]
fn captioned_picture_common_header_sets_bit_29() {
    let back = roundtrip(&captioned_document(), "picture");
    let picture = direct_controls(&back)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("written picture");
    assert_ne!(first_attr(&picture.common_data) & CAPTION_OBJECT_BIT, 0);
}

#[test]
fn captioned_shape_common_header_sets_bit_29() {
    let back = roundtrip(&captioned_document(), "shape");
    let shape = direct_controls(&back)
        .find_map(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"gso " => Some(generic),
            _ => None,
        })
        .expect("written shape");
    assert_ne!(first_attr(&shape.data) & CAPTION_OBJECT_BIT, 0);
}

#[test]
fn captioned_equation_common_header_sets_bit_29() {
    let back = roundtrip(&captioned_document(), "equation");
    let equation = direct_controls(&back)
        .find_map(|control| match control {
            Control::Generic(generic) if generic.ctrl_id == *b"eqed" => Some(generic),
            _ => None,
        })
        .expect("written equation");
    assert_ne!(first_attr(&equation.data) & CAPTION_OBJECT_BIT, 0);
}

#[test]
fn caption_lists_set_bit_31_only_on_the_last_paragraph() {
    let back = roundtrip(&captioned_document(), "caption-paragraphs");
    for control in direct_controls(&back) {
        match control {
            Control::Table(table) => assert_caption_flags(table.caption.as_ref().unwrap()),
            Control::Picture(picture) => assert_caption_flags(picture.caption.as_ref().unwrap()),
            Control::Generic(generic) if generic.ctrl_id == *b"gso " => {
                assert_caption_flags(generic.caption.as_ref().unwrap())
            }
            Control::Generic(generic) if generic.ctrl_id == *b"eqed" => {
                let [caption] = generic.paragraph_lists.as_slice() else {
                    panic!("equation caption must be represented by one paragraph list")
                };
                assert_caption_paragraph_flags(&caption.paragraphs);
            }
            _ => {}
        }
    }
}

#[test]
fn caption_inside_a_table_cell_sets_its_last_paragraph_flag() {
    let back = roundtrip(&captioned_document(), "cell-caption");
    let table = direct_controls(&back)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("written table");
    let nested_picture = table.cells[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("picture inside table cell");
    assert_caption_flags(nested_picture.caption.as_ref().unwrap());
}

#[test]
fn uncaptioned_objects_keep_bit_29_clear() {
    let mut doc = hwp_convert::from_markdown(
        "| Field | Value |\n| --- | --- |\n| alpha | one |\n\nAnchor.\n",
    );
    doc.bin_streams.push(BinStream {
        name: "caption-image.png".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    push_control(
        doc.sections[0].paragraphs.last_mut().unwrap(),
        *b"gso ",
        Control::Picture(picture(None)),
    );
    let back = roundtrip(&doc, "uncaptioned");
    let table = direct_controls(&back)
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("written table");
    let picture = direct_controls(&back)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("written picture");
    assert_eq!(first_attr(&table.common_data) & CAPTION_OBJECT_BIT, 0);
    assert_eq!(first_attr(&picture.common_data) & CAPTION_OBJECT_BIT, 0);
}
