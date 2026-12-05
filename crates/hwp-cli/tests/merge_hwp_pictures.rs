//! #701: merging `.hwp` inputs that each hold a picture to `.hwp` keeps every picture on its own
//! image. The saved SHAPE_COMPONENT_PICTURE record's BinItem ID (bytes 71..73, 한글문서파일형식
//! 5.0 §4.3.9.4) must follow the shifted `BinRef::Id`, on both merge paths and for three inputs.
use hwp_model::{BinRef, BinStream, Control, Document, HwpChar, HwpUnit, OpaqueRecord, Picture};
use std::io::Cursor;
use std::path::Path;
use std::process::Command;
#[path = "common/temp_path.rs"]
mod temp_path;

const COLOURS: [[u8; 4]; 3] = [[200, 30, 30, 255], [30, 160, 30, 255], [30, 30, 200, 255]];

fn png(rgba: [u8; 4]) -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba)))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

/// One paragraph with one inline picture of `rgba`. `general` adds a style and a border fill
/// so the merge takes the general header graft (`remap_paragraph_general`).
fn input(rgba: [u8; 4], general: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("Owner-authored image paragraph.\n");
    let paragraph = &mut doc.sections[0].paragraphs[0];
    let index = paragraph.controls.len() as u32;
    paragraph.controls.push(Control::Picture(Picture {
        common_data: vec![],
        width: HwpUnit(1000),
        height: HwpUnit(1000),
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
        effects_raw: vec![],
        placement: None,
        caption: None,
        bin_ref: BinRef::ItemRef("logo".into()),
        extras: vec![],
    }));
    paragraph.chars.insert(
        paragraph.chars.len().saturating_sub(1),
        HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"gso ",
            payload: vec![],
            ctrl_index: Some(index),
        },
    );
    doc.bin_streams.push(BinStream {
        name: "BinData/logo.png".into(),
        data: png(rgba),
    });
    doc.hwpx_bin_manifest = vec![("logo".into(), "BinData/logo.png".into())];
    if general {
        doc.header.styles.push(hwp_model::Style {
            name: "ExtraStyle".into(),
            english_name: "ExtraStyle".into(),
            ..Default::default()
        });
        doc.header.border_fills.push(Default::default());
    }
    doc
}

fn ahwp(dir: &Path, args: &[&str]) {
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "ahwp {args:?} failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

fn raw_item_id(records: &[OpaqueRecord]) -> Option<u16> {
    records.iter().find_map(|record| {
        if record.tag == hwp_model::object_ids::SHAPE_COMPONENT_PICTURE_TAG {
            record
                .data
                .get(71..73)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
        } else {
            raw_item_id(&record.children)
        }
    })
}

fn pictures(doc: &Document) -> Vec<&Picture> {
    doc.sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|para| &para.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect()
}

fn centre_pixel(bytes: &[u8]) -> [u8; 4] {
    image::load_from_memory(bytes)
        .unwrap()
        .to_rgba8()
        .get_pixel(1, 1)
        .0
}

/// Builds `count` `.hwp` inputs (each converted from HWPX, so each picture carries a native
/// raw picture record naming item 1), merges them to `.hwp`, then checks the saved file and
/// its HWPX conversion.
fn case(name: &str, count: usize, general: bool) {
    let dir = temp_path::TempPath::new("hwp701-merge-pictures", name);
    std::fs::create_dir_all(&*dir).unwrap();
    let mut args = vec!["merge".to_string()];
    for (n, colour) in COLOURS.iter().take(count).enumerate() {
        let hwpx = format!("in{n}.hwpx");
        let hwp = format!("in{n}.hwp");
        hwpx::write_document(&input(*colour, general), &dir.join(&hwpx)).unwrap();
        ahwp(&dir, &["convert", &hwpx, "-o", &hwp]);
        let read = hwp5::read_document(&dir.join(&hwp)).unwrap().document;
        assert_eq!(
            raw_item_id(&pictures(&read)[0].extras),
            Some(1),
            "{name}: input {n} carries a native picture record naming item 1"
        );
        args.push(hwp);
    }
    args.extend(["-o".into(), "out.hwp".into()]);
    ahwp(&dir, &args.iter().map(String::as_str).collect::<Vec<_>>());

    let merged = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    let found = pictures(&merged);
    assert_eq!(found.len(), count, "{name}: one picture per input");
    for (n, picture) in found.iter().enumerate() {
        let BinRef::Id(id) = &picture.bin_ref else {
            panic!("{name}: picture {n} reads back as a numeric reference");
        };
        assert_eq!(
            raw_item_id(&picture.extras),
            Some(id.0),
            "{name}: picture {n}'s saved record names its own item"
        );
        let bytes = merged
            .resolve_bin(&picture.bin_ref)
            .expect("image resolves");
        assert_eq!(
            centre_pixel(bytes),
            COLOURS[n],
            "{name}: picture {n} shows its own input's image"
        );
    }

    ahwp(&dir, &["convert", "out.hwp", "-o", "out.hwpx"]);
    let converted = hwpx::read_document(&dir.join("out.hwpx")).unwrap();
    let converted = converted.document;
    for (n, picture) in pictures(&converted).iter().enumerate() {
        let bytes = converted
            .resolve_bin(&picture.bin_ref)
            .expect("image resolves");
        assert_eq!(
            centre_pixel(bytes),
            COLOURS[n],
            "{name}: HWPX picture {n} keeps its own image"
        );
    }
}

#[test]
fn fast_path_two_hwp_inputs_keep_their_own_images() {
    case("fast-2", 2, false);
}

#[test]
fn general_path_two_hwp_inputs_keep_their_own_images() {
    case("general-2", 2, true);
}

#[test]
fn fast_path_three_hwp_inputs_keep_their_own_images() {
    case("fast-3", 3, false);
}

#[test]
fn general_path_three_hwp_inputs_keep_their_own_images() {
    case("general-3", 3, true);
}
