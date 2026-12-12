//! #701: merging `.hwp` inputs that each hold a picture to `.hwp` keeps every picture on its own
//! image. The saved SHAPE_COMPONENT_PICTURE record's BinItem ID (bytes 71..73, 한글문서파일형식
//! 5.0 §4.3.9.4) must follow the shifted `BinRef::Id`, on both merge paths and for three inputs.
use hwp_model::{BinRef, BinStream, Control, Document, HwpChar, HwpUnit, OpaqueRecord, Picture};
use std::io::{Cursor, Read, Write};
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
    input_with(&[rgba], general)
}

/// One paragraph with one inline picture per colour, each on its own image item.
fn input_with(colours: &[[u8; 4]], general: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("Owner-authored image paragraph.\n");
    doc.hwpx_bin_manifest.clear();
    for (k, rgba) in colours.iter().enumerate() {
        add_picture(&mut doc, *rgba, &format!("logo{k}"));
    }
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

fn add_picture(doc: &mut Document, rgba: [u8; 4], item: &str) {
    let paragraph = &mut doc.sections[0].paragraphs[0];
    let index = paragraph.controls.len() as u32;
    paragraph.controls.push(Control::Picture(Picture {
        instance_id: None,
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
        bin_ref: BinRef::ItemRef(item.into()),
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
    let href = format!("BinData/{item}.png");
    doc.bin_streams.push(BinStream {
        name: href.clone(),
        data: png(rgba),
    });
    doc.hwpx_bin_manifest.push((item.into(), href));
}

/// Where each input's picture sits.
#[derive(Clone, Copy)]
enum Nest {
    Top,
    /// In a paragraph of a 1x1 table's cell.
    Cell,
    /// In the caption of a 1x1 table (a modeled `Table` caption).
    TableCaption,
    /// Top level, plus a raw-backed text box gso whose paragraph holds a second picture record
    /// naming item 1. HWPX-to-HWP conversion drops text boxes, so the gso is added to the
    /// written `.hwp` as records; the HWP5 writer emits `raw_children` verbatim.
    RawTextBox,
    /// As `RawTextBox`, with the picture in the gso's caption list instead.
    RawCaption,
}

const SUB: &str = r#"<hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"#;

fn para(id: u32, inner: &str) -> String {
    format!(
        r#"<hp:p id="{id}" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0">{inner}<hp:t xml:space="preserve">nested</hp:t></hp:run></hp:p>"#
    )
}

const INLINE_POS: &str = r#"<hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/>"#;

fn cell_table(pic: &str) -> String {
    table(&para(900101, pic), "")
}

/// A 1x1 table whose caption holds the picture and whose cell holds plain text.
fn caption_table(pic: &str) -> String {
    let caption = format!(
        r#"<hp:caption side="BOTTOM" fullSz="0" width="20000" gap="850" lastWidth="20000">{SUB}{}</hp:subList></hp:caption>"#,
        para(900103, pic)
    );
    table(&para(900102, ""), &caption)
}

fn table(cell: &str, caption: &str) -> String {
    format!(
        r#"<hp:tbl id="900100" zOrder="50" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="20000" widthRelTo="ABSOLUTE" height="5000" heightRelTo="ABSOLUTE" protect="0"/>{INLINE_POS}<hp:outMargin left="283" right="283" top="283" bottom="283"/>{caption}<hp:inMargin left="510" right="510" top="141" bottom="141"/><hp:tr><hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1">{SUB}{cell}</hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="20000" height="5000"/><hp:cellMargin left="510" right="510" top="141" bottom="141"/></hp:tc></hp:tr></hp:tbl>"#
    )
}

/// Moves the written top-level `<hp:pic>` of `path` into the `nest` container.
fn nest_picture(path: &Path, nest: Nest) {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut entries = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entries.push((
            entry.name().unwrap().into_owned(),
            entry.compression(),
            data,
        ));
    }
    drop(archive);
    for (name, _, data) in &mut entries {
        if name != "Contents/section0.xml" {
            continue;
        }
        let xml = String::from_utf8(std::mem::take(data)).unwrap();
        let start = xml.find("<hp:pic ").expect("written picture");
        let end = xml[start..].find("</hp:pic>").unwrap() + start + "</hp:pic>".len();
        let pic = &xml[start..end];
        let wrapped = match nest {
            Nest::Cell => cell_table(pic),
            Nest::TableCaption => caption_table(pic),
            Nest::Top | Nest::RawTextBox | Nest::RawCaption => pic.to_string(),
        };
        *data = format!("{}{wrapped}{}", &xml[..start], &xml[end..]).into_bytes();
    }
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, method, data) in entries {
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        writer.start_file(name, options).unwrap();
        writer.write_all(&data).unwrap();
    }
    writer.finish().unwrap();
}

const SHAPE_COMPONENT: u16 = 0x10 + 60;
const PARA_HEADER: u16 = 0x10 + 50;
const CTRL_HEADER: u16 = 0x10 + 55;
const LIST_HEADER: u16 = 0x10 + 56;
const PICTURE: u16 = hwp_model::object_ids::SHAPE_COMPONENT_PICTURE_TAG;

fn record(tag: u16, data: Vec<u8>, children: Vec<OpaqueRecord>) -> OpaqueRecord {
    OpaqueRecord {
        tag,
        data,
        children,
    }
}

fn find_picture_record(records: &[OpaqueRecord]) -> Option<&OpaqueRecord> {
    records.iter().find_map(|r| {
        if r.tag == PICTURE {
            Some(r)
        } else {
            find_picture_record(&r.children)
        }
    })
}

/// Adds a raw-backed gso to the first paragraph of the `.hwp` at `path`. Its record tree holds a
/// paragraph (so the reader keeps it as a shape, not a picture) whose inline gso carries a copy
/// of the document's picture record, which names item 1.
fn add_raw_gso(path: &Path, nest: Nest) {
    let mut doc = hwp5::read_document(path).unwrap().document;
    let picture = pictures(&doc)[0].clone();
    let inner = record(
        CTRL_HEADER,
        [b" osg".as_slice(), &picture.common_data].concat(),
        vec![record(
            SHAPE_COMPONENT,
            b"cip$cip$".to_vec(),
            vec![find_picture_record(&picture.extras).unwrap().clone()],
        )],
    );
    let paragraph = record(PARA_HEADER, vec![0; 24], vec![inner]);
    let raw_children = match nest {
        Nest::RawTextBox => vec![record(
            SHAPE_COMPONENT,
            b"cer$cer$".to_vec(),
            vec![paragraph],
        )],
        Nest::RawCaption => vec![
            record(LIST_HEADER, vec![0; 22], vec![]),
            paragraph,
            // A text-box paragraph without a picture keeps the reader on the shape path.
            record(
                SHAPE_COMPONENT,
                b"cer$cer$".to_vec(),
                vec![record(PARA_HEADER, vec![0; 24], vec![])],
            ),
        ],
        _ => unreachable!(),
    };
    let gso = hwp_model::GenericControl {
        ctrl_id: *b"gso ",
        data: picture.common_data.clone(),
        paragraph_lists: vec![],
        extras: vec![],
        raw_children,
        gso_shapes: vec![],
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: Default::default(),
    };
    let para = &mut doc.sections[0].paragraphs[0];
    let index = para.controls.len() as u32;
    para.controls.push(Control::Generic(gso));
    para.chars.insert(
        para.chars.len().saturating_sub(1),
        HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"gso ",
            payload: vec![],
            ctrl_index: Some(index),
        },
    );
    hwp5::write_document(&doc, path, &Default::default()).unwrap();
}

/// The picture records inside raw-backed gso controls, in document order.
fn raw_gso_picture_ids(doc: &Document) -> Vec<u16> {
    doc.sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .flat_map(|para| &para.controls)
        .filter_map(|control| match control {
            Control::Generic(g) if &g.ctrl_id == b"gso " => find_picture_record(&g.raw_children),
            _ => None,
        })
        .map(|r| u16::from_le_bytes([r.data[71], r.data[72]]))
        .collect()
}

/// Folds the document's two top-level pictures into one gso group: the first picture's
/// `extras` get a container SHAPE_COMPONENT holding both pictures' record trees (items 1 and 2),
/// and the second picture control goes. The reader models such a group as one `Picture`.
fn group_pictures(path: &Path) {
    let mut doc = hwp5::read_document(path).unwrap().document;
    let para = &mut doc.sections[0].paragraphs[0];
    let at: Vec<usize> = para
        .controls
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Control::Picture(_)))
        .map(|(i, _)| i)
        .collect();
    let [first, second] = at[..] else {
        panic!("two pictures to group")
    };
    let Control::Picture(other) = para.controls.remove(second) else {
        unreachable!()
    };
    para.chars.retain(
        |ch| !matches!(ch, HwpChar::ExtCtrl { ctrl_index: Some(i), .. } if *i as usize == second),
    );
    let Control::Picture(picture) = &mut para.controls[first] else {
        unreachable!()
    };
    let mut members = std::mem::take(&mut picture.extras);
    members.extend(other.extras);
    picture.extras = vec![record(SHAPE_COMPONENT, b"noc$noc$".to_vec(), members)];
    hwp5::write_document(&doc, path, &Default::default()).unwrap();
}

fn picture_ids(records: &[OpaqueRecord], out: &mut Vec<u16>) {
    for r in records {
        if r.tag == PICTURE {
            out.push(u16::from_le_bytes([r.data[71], r.data[72]]));
        }
        picture_ids(&r.children, out);
    }
}

const SECOND: [[u8; 4]; 3] = [[250, 200, 0, 255], [0, 200, 200, 255], [120, 0, 120, 255]];

/// #701 review: a gso group read as one `Picture` holds two picture records on two items.
/// After the merge each record names its own input's own item and shows its own image.
fn group_case(name: &str, general: bool) {
    let count = 3;
    let dir = temp_path::TempPath::new("hwp701-merge-pictures", name);
    std::fs::create_dir_all(&*dir).unwrap();
    let mut args = vec!["merge".to_string()];
    for n in 0..count {
        let hwpx = format!("in{n}.hwpx");
        let hwp = format!("in{n}.hwp");
        hwpx::write_document(
            &input_with(&[COLOURS[n], SECOND[n]], general),
            &dir.join(&hwpx),
        )
        .unwrap();
        ahwp(&dir, &["convert", &hwpx, "-o", &hwp]);
        group_pictures(&dir.join(&hwp));
        let read = hwp5::read_document(&dir.join(&hwp)).unwrap().document;
        let found = pictures(&read);
        assert_eq!(
            found.len(),
            1,
            "{name}: input {n} reads as one group picture"
        );
        let mut ids = Vec::new();
        picture_ids(&found[0].extras, &mut ids);
        assert_eq!(ids, [1, 2], "{name}: input {n}'s group names items 1 and 2");
        args.push(hwp);
    }
    args.extend(["-o".into(), "out.hwp".into()]);
    ahwp(&dir, &args.iter().map(String::as_str).collect::<Vec<_>>());

    let merged = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    let found = pictures(&merged);
    assert_eq!(found.len(), count, "{name}: one group per input");
    for (n, picture) in found.iter().enumerate() {
        let mut ids = Vec::new();
        picture_ids(&picture.extras, &mut ids);
        let own = [2 * n as u16 + 1, 2 * n as u16 + 2];
        assert_eq!(
            ids, own,
            "{name}: group {n}'s records name its own input's two items"
        );
        for (id, colour) in own.iter().zip([COLOURS[n], SECOND[n]]) {
            let bytes = merged
                .resolve_bin(&BinRef::Id(hwp_model::BinDataId(*id)))
                .expect("image resolves");
            assert_eq!(
                centre_pixel(bytes),
                colour,
                "{name}: group {n} item {id} image"
            );
        }
    }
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

fn pictures(doc: &Document) -> Vec<&Picture> {
    fn walk<'a>(paras: &'a [hwp_model::Paragraph], out: &mut Vec<&'a Picture>) {
        for control in paras.iter().flat_map(|para| &para.controls) {
            match control {
                Control::Picture(picture) => {
                    out.push(picture);
                    if let Some(caption) = &picture.caption {
                        walk(&caption.paragraphs, out);
                    }
                }
                Control::Table(table) => {
                    for cell in &table.cells {
                        walk(&cell.paragraphs, out);
                    }
                    if let Some(caption) = &table.caption {
                        walk(&caption.paragraphs, out);
                    }
                }
                Control::Generic(generic) => {
                    for list in &generic.paragraph_lists {
                        walk(&list.paragraphs, out);
                    }
                    if let Some(caption) = &generic.caption {
                        walk(&caption.paragraphs, out);
                    }
                }
                Control::SectionDef(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    for section in &doc.sections {
        walk(&section.paragraphs, &mut out);
    }
    out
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
fn case(name: &str, count: usize, general: bool, nest: Nest) {
    let dir = temp_path::TempPath::new("hwp701-merge-pictures", name);
    std::fs::create_dir_all(&*dir).unwrap();
    let mut args = vec!["merge".to_string()];
    for (n, colour) in COLOURS.iter().take(count).enumerate() {
        let hwpx = format!("in{n}.hwpx");
        let hwp = format!("in{n}.hwp");
        hwpx::write_document(&input(*colour, general), &dir.join(&hwpx)).unwrap();
        nest_picture(&dir.join(&hwpx), nest);
        ahwp(&dir, &["convert", &hwpx, "-o", &hwp]);
        if matches!(nest, Nest::RawTextBox | Nest::RawCaption) {
            add_raw_gso(&dir.join(&hwp), nest);
        }
        let read = hwp5::read_document(&dir.join(&hwp)).unwrap().document;
        let BinRef::Id(id) = &pictures(&read)[0].bin_ref else {
            panic!("{name}: input {n}'s picture reads back as a numeric reference");
        };
        assert_eq!(id.0, 1, "{name}: input {n}'s saved picture names item 1");
        args.push(hwp);
    }
    args.extend(["-o".into(), "out.hwp".into()]);
    ahwp(&dir, &args.iter().map(String::as_str).collect::<Vec<_>>());

    let merged = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    if matches!(nest, Nest::RawTextBox | Nest::RawCaption) {
        let expected: Vec<u16> = (1..=count as u16).collect();
        assert_eq!(
            raw_gso_picture_ids(&merged),
            expected,
            "{name}: each input's raw gso picture record names that input's item"
        );
    }
    // The reader may also surface a raw gso's nested picture after its input's top-level one.
    let found = pictures(&merged);
    let per_input = found.len() / count;
    assert!(
        per_input >= 1 && found.len() == per_input * count,
        "{name}: the same pictures per input, got {}",
        found.len()
    );
    for (i, picture) in found.iter().enumerate() {
        let n = i / per_input;
        let BinRef::Id(id) = &picture.bin_ref else {
            panic!("{name}: picture {n} reads back as a numeric reference");
        };
        // The merge appends each input's single BIN_DATA item, so input n's is item n + 1.
        assert_eq!(
            usize::from(id.0),
            n + 1,
            "{name}: picture {n}'s saved record names its own input's item"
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
    let found = pictures(&converted);
    assert!(
        found.len() >= count,
        "{name}: the HWPX conversion keeps every picture, got {}",
        found.len()
    );
    let per_input = (found.len() / count).max(1);
    for (i, picture) in found.iter().enumerate() {
        let n = i / per_input;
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
fn fast_path_2_hwp_inputs_top_pictures_keep_their_own_images() {
    case("fast-2-top", 2, false, Nest::Top);
}

#[test]
fn general_path_2_hwp_inputs_top_pictures_keep_their_own_images() {
    case("general-2-top", 2, true, Nest::Top);
}

#[test]
fn fast_path_3_hwp_inputs_top_pictures_keep_their_own_images() {
    case("fast-3-top", 3, false, Nest::Top);
}

#[test]
fn general_path_3_hwp_inputs_top_pictures_keep_their_own_images() {
    case("general-3-top", 3, true, Nest::Top);
}

#[test]
fn fast_path_3_hwp_inputs_cell_pictures_keep_their_own_images() {
    case("fast-3-cell", 3, false, Nest::Cell);
}

#[test]
fn general_path_3_hwp_inputs_cell_pictures_keep_their_own_images() {
    case("general-3-cell", 3, true, Nest::Cell);
}

#[test]
fn fast_path_3_hwp_inputs_raw_text_box_pictures_keep_their_own_images() {
    case("fast-3-raw_text_box", 3, false, Nest::RawTextBox);
}

#[test]
fn general_path_3_hwp_inputs_raw_text_box_pictures_keep_their_own_images() {
    case("general-3-raw_text_box", 3, true, Nest::RawTextBox);
}

#[test]
fn fast_path_3_hwp_inputs_raw_caption_pictures_keep_their_own_images() {
    case("fast-3-raw_caption", 3, false, Nest::RawCaption);
}

#[test]
fn general_path_3_hwp_inputs_raw_caption_pictures_keep_their_own_images() {
    case("general-3-raw_caption", 3, true, Nest::RawCaption);
}

#[test]
fn fast_path_3_hwp_inputs_table_caption_pictures_keep_their_own_images() {
    case("fast-3-table_caption", 3, false, Nest::TableCaption);
}

#[test]
fn general_path_3_hwp_inputs_table_caption_pictures_keep_their_own_images() {
    case("general-3-table_caption", 3, true, Nest::TableCaption);
}

#[test]
fn fast_path_3_hwp_inputs_picture_groups_keep_their_own_images() {
    group_case("fast-3-group", false);
}

#[test]
fn general_path_3_hwp_inputs_picture_groups_keep_their_own_images() {
    group_case("general-3-group", true);
}

fn assert_merge_drops_unreferenced_duplicate_bindata(second_has_picture: bool) {
    let case = if second_has_picture {
        "with-picture"
    } else {
        "without-picture"
    };
    let dir = temp_path::TempPath::new("hwp835-merge-bindata-collision", case);
    std::fs::create_dir_all(&*dir).unwrap();

    let mut first = input(COLOURS[0], false);
    first.meta.source_format = "hwpx".into();
    hwp5::write_document(&first, &dir.join("a.hwp"), &Default::default()).unwrap();

    let mut second = if second_has_picture {
        input(COLOURS[1], false)
    } else {
        hwp_convert::from_markdown("Owner-authored text without a picture.\n")
    };
    second.bin_streams.push(BinStream {
        name: "BinData/BIN0001.png".into(),
        data: png(COLOURS[2]),
    });
    hwpx::write_document(&second, &dir.join("b.hwpx")).unwrap();
    let read_second = hwpx::read_document(&dir.join("b.hwpx")).unwrap().document;
    assert!(
        read_second
            .bin_streams
            .iter()
            .any(|stream| stream.name == "BinData/BIN0001.png"),
        "the second input must carry the unreferenced colliding stream"
    );
    assert_eq!(
        pictures(&read_second).len(),
        if second_has_picture { 1 } else { 0 },
        "the second input has only its requested referenced picture"
    );

    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .current_dir(&*dir)
        .args(["merge", "a.hwp", "b.hwpx", "-o", "out.hwp"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "merge must keep the referenced image and leave out the later unreferenced duplicate: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let merged = hwp5::read_document(&dir.join("out.hwp")).unwrap().document;
    let found = pictures(&merged);
    assert_eq!(
        found.len(),
        if second_has_picture { 2 } else { 1 },
        "the merge keeps all referenced pictures"
    );
    assert_eq!(
        centre_pixel(
            merged
                .resolve_bin(&found[0].bin_ref)
                .expect("a.hwp image resolves")
        ),
        COLOURS[0],
        "a.hwp's picture keeps its own image bytes"
    );
    if second_has_picture {
        assert_eq!(
            centre_pixel(
                merged
                    .resolve_bin(&found[1].bin_ref)
                    .expect("b.hwpx image resolves")
            ),
            COLOURS[1],
            "b.hwpx's referenced picture keeps its own image bytes"
        );
    }
}

#[test]
fn hwp_merge_drops_unreferenced_duplicate_bindata_without_losing_picture() {
    assert_merge_drops_unreferenced_duplicate_bindata(false);
}

#[test]
fn hwp_merge_keeps_both_pictures_when_second_has_unreferenced_duplicate_bindata() {
    assert_merge_drops_unreferenced_duplicate_bindata(true);
}
