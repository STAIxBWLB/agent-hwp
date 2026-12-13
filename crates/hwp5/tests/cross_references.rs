//! #831: cross-reference fields (`%xrf` / `CROSSREF`), equation numbers and captioned equations
//! survive conversion in both directions. The shapes are the ones measured in genuine Hancom
//! files: the Command `?#<object id>;<kind>;<content>;<hyperlink>;0;`, HWP 5.0 props
//! `02 00 00 00` and extra byte `00`, the eight HWPX parameters in Hancom's order, and the equation
//! number as atno kind 5 / `numType="EQUATION"`.

use std::io::Read as _;

use hwp_model::{Control, Document, GenericControl, Paragraph};

#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

fn tmp(name: &str) -> temp_path::TempPath {
    temp_path::TempPath::new("hwp5-cross-references", name)
}

/// A document whose only section is the given `hs:sec` XML (char shape, para shape and style 0
/// come from the Markdown default header).
fn document_from_section(section_xml: &str) -> Document {
    let mut doc = hwp_convert::from_markdown("x");
    let (section, _) = hwpx::read::section::parse_section(section_xml).expect("section xml");
    let sec_def = doc.sections[0].paragraphs[0].clone();
    doc.sections[0] = section;
    // Keep the synthesized section definition in front so both writers see a complete section.
    doc.sections[0].paragraphs.insert(0, sec_def);
    doc.meta.source_format = "hwpx".to_string();
    doc
}

fn section_xml_of(path: &std::path::Path) -> String {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
    let mut xml = String::new();
    archive
        .by_name("Contents/section0.xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

fn walk<'a>(paragraphs: &'a [Paragraph], out: &mut Vec<&'a GenericControl>) {
    for para in paragraphs {
        for control in &para.controls {
            if let Control::Generic(g) = control {
                out.push(g);
                if let Some(caption) = &g.caption {
                    walk(&caption.paragraphs, out);
                }
            }
        }
    }
}

fn generics(doc: &Document) -> Vec<&GenericControl> {
    let mut out = Vec::new();
    for section in &doc.sections {
        walk(&section.paragraphs, &mut out);
    }
    out
}

/// The Command of each cross-reference in document order.
fn crossref_commands(doc: &Document) -> Vec<String> {
    generics(doc)
        .into_iter()
        .filter(|g| g.ctrl_id == *b"%xrf")
        .map(|g| {
            hwp_convert::field::field_meta(&Control::Generic(g.clone()))
                .1
                .expect("Command")
        })
        .collect()
}

const KINDS: [(u32, &str); 3] = [
    (0, "TARGET_TABLE"),
    (1, "TARGET_PICTURE"),
    (2, "TARGET_EQUATION"),
];
const CONTENTS: [(u32, &str); 4] = [
    (0, "OBJECT_TYPE_PAGE"),
    (1, "OBJECT_TYPE_NUMBER"),
    (2, "OBJECT_TYPE_CONTENTS"),
    (3, "OBJECT_TYPE_UPDOWNPOS"),
];

fn object_id_for_kind(kind: u32) -> u32 {
    match kind {
        0 => 900,
        1 => 805_306_368,
        2 => 902,
        _ => unreachable!("known cross-reference kind"),
    }
}

/// The twelve (kind, content) pairs, the hyperlink flag alternating.
fn references() -> Vec<(u32, u32, bool, String)> {
    let mut out = Vec::new();
    for (kind, _) in KINDS {
        for (content, _) in CONTENTS {
            let link = (kind + content) % 2 == 1;
            let command = format!(
                "?#{};{kind};{content};{};0;",
                object_id_for_kind(kind),
                u8::from(link)
            );
            out.push((kind, content, link, command));
        }
    }
    out
}

/// The fieldBegin parameters Hancom writes for one reference.
fn hancom_parameters(kind: u32, content: u32, link: bool, command: &str) -> String {
    format!(
        r#"<hp:parameters cnt="8" name=""><hp:booleanParam name="Fiexde">1</hp:booleanParam><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">{command}</hp:stringParam><hp:stringParam name="RefPath">?#{};</hp:stringParam><hp:stringParam name="RefType">{}</hp:stringParam><hp:stringParam name="RefContentType">{}</hp:stringParam><hp:booleanParam name="RefHyperLink">{link}</hp:booleanParam><hp:stringParam name="RefOpenType">HWPHYPERLINK_JUMP_CURRENTTAB</hp:stringParam></hp:parameters>"#,
        object_id_for_kind(kind),
        KINDS[kind as usize].1,
        CONTENTS[content as usize].1,
    )
}

fn crossref_section() -> String {
    let mut runs = String::new();
    for (i, (kind, content, link, command)) in references().into_iter().enumerate() {
        let id = 100 + i;
        runs.push_str(&format!(
            r#"<hp:ctrl><hp:fieldBegin id="{id}" type="CROSSREF" name="" editable="0" dirty="0" zorder="-1" fieldid="628650598" metaTag="">{}</hp:fieldBegin></hp:ctrl><hp:t>v{i}</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="{id}" fieldid="628650598"/></hp:ctrl>"#,
            hancom_parameters(kind, content, link, &command)
        ));
    }
    let objects = [
        table_xml(object_id_for_kind(0), 1),
        picture_xml(object_id_for_kind(1)),
        equation_xml(object_id_for_kind(2)),
    ]
    .into_iter()
    .map(|object| {
        format!(
            r#"<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{object}</hp:run></hp:p>"#
        )
    })
    .collect::<String>();
    format!(
        r#"<?xml version="1.0"?><hs:sec>{objects}<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{runs}</hp:run></hp:p></hs:sec>"#
    )
}

/// AC1/AC2 for the field itself: every kind and content keeps its Command through
/// HWPX -> HWP 5.0 -> HWPX, the HWP 5.0 field has the measured bytes, and the written HWPX field
/// the measured attributes and parameters.
#[test]
fn cross_references_keep_type_parameters_and_bytes_both_ways() {
    let mut doc = document_from_section(&crossref_section());
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let expected: Vec<String> = references().into_iter().map(|r| r.3).collect();
    assert_reference_targets(&doc, "HWPX read");
    assert_eq!(crossref_commands(&doc), expected, "HWPX read");

    let hwp = tmp("crossref.hwp");
    hwp5::write_document(&doc, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp = hwp5::read_document(&hwp).unwrap().document;
    assert_reference_targets(&from_hwp, "HWPX -> HWP 5.0");
    assert_eq!(crossref_commands(&from_hwp), expected, "HWPX -> HWP 5.0");
    for g in generics(&from_hwp)
        .into_iter()
        .filter(|g| g.ctrl_id == *b"%xrf")
    {
        assert_eq!(g.data[..5], [2, 0, 0, 0, 0], "props 02 00 00 00, extra 00");
        assert_eq!(g.data[g.data.len() - 4..], [0, 0, 0, 0], "trailing u32 0");
    }

    let hwpx = tmp("crossref.hwpx");
    hwpx::write_document(&from_hwp, &hwpx).unwrap();
    let xml = section_xml_of(&hwpx);
    for (kind, content, link, command) in references() {
        assert!(
            xml.contains(&hancom_parameters(kind, content, link, &command)),
            "{command}: {xml}"
        );
    }
    assert_eq!(
        xml.matches(r#" type="CROSSREF" name="" editable="0" dirty="0" zorder="-1" fieldid="628650598" metaTag="">"#).count(),
        12,
        "{xml}"
    );
    assert_eq!(
        xml.matches(r#"fieldid="628650598"/>"#).count(),
        12,
        "every fieldEnd carries the constant fieldid: {xml}"
    );
    let back = hwpx::read_document(&hwpx).unwrap().document;
    assert_reference_targets(&back, "HWP 5.0 -> HWPX");
    assert_eq!(crossref_commands(&back), expected, "HWP 5.0 -> HWPX");

    let hwp_again = tmp("crossref-again.hwp");
    hwp5::write_document(&back, &hwp_again, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp_again = hwp5::read_document(&hwp_again).unwrap().document;
    assert_reference_targets(&from_hwp_again, "HWP 5.0 -> HWPX -> HWP 5.0");
    assert_eq!(
        crossref_commands(&from_hwp_again),
        expected,
        "HWP 5.0 -> HWPX -> HWP 5.0"
    );
}

/// The two names older writers used stay readable as cross-references.
#[test]
fn older_cross_reference_names_stay_readable() {
    for name in ["CROSS_REF", "CROSS_REFERENCE"] {
        let xml = format!(
            r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:ctrl><hp:fieldBegin id="1" type="{name}" name=""><hp:parameters cnt="1" name=""><hp:stringParam name="Command">?#5;0;1;0;0;</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t>1</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="1" fieldid="1"/></hp:ctrl></hp:run></hp:p></hs:sec>"#
        );
        let doc = document_from_section(&xml);
        assert_eq!(crossref_commands(&doc), ["?#5;0;1;0;0;"], "{name}");
    }
}

const EQUATION_SCRIPT: &str = "a+b";

fn equation_xml(id: u32) -> String {
    format!(
        r##"<hp:equation id="{id}" zOrder="0" numberingType="EQUATION" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" version="Equation Version 60" baseLine="89" textColor="#000000" baseUnit="1000" lineMode="CHAR" font="HancomEQN"><hp:sz width="3570" widthRelTo="ABSOLUTE" height="1163" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="56" right="56" top="0" bottom="0"/><hp:script>{EQUATION_SCRIPT}</hp:script></hp:equation>"##
    )
}

fn captioned_equation_section() -> String {
    format!(
        r##"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:equation id="7" zOrder="0" numberingType="EQUATION" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" version="Equation Version 60" baseLine="89" textColor="#000000" baseUnit="1000" lineMode="CHAR" font="HancomEQN"><hp:sz width="3570" widthRelTo="ABSOLUTE" height="1163" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="56" right="56" top="0" bottom="0"/><hp:caption side="BOTTOM" fullSz="0" width="8504" gap="850" lastWidth="3570"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>Eq. </hp:t><hp:ctrl><hp:autoNum num="3" numType="EQUATION"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar="" supscript="0"/></hp:autoNum></hp:ctrl><hp:t> sum</hp:t></hp:run></hp:p></hp:subList></hp:caption><hp:script>{EQUATION_SCRIPT}</hp:script></hp:equation></hp:run></hp:p></hs:sec>"##
    )
}

/// The equation's script, its caption's own text (the number is a control) and the caption
/// number's atno payload.
fn equation_parts(doc: &Document) -> (String, String, Vec<u8>) {
    let g = generics(doc)
        .into_iter()
        .find(|g| g.ctrl_id == *b"eqed")
        .expect("equation");
    let caption = g.caption.as_ref().expect("equation caption");
    let number = generics(doc)
        .into_iter()
        .find(|g| g.ctrl_id == *b"atno")
        .expect("caption number")
        .data
        .clone();
    (
        g.equation.as_ref().expect("script").script.clone(),
        caption.paragraphs[0].own_text(),
        number,
    )
}

/// AC3: a captioned equation keeps its script, caption text and number (atno kind 5) through
/// HWPX -> HWP 5.0 -> HWPX and HWP 5.0 -> HWPX -> HWP 5.0.
#[test]
fn captioned_equation_keeps_script_caption_and_number_both_ways() {
    let number = vec![5, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0];
    let expected = (EQUATION_SCRIPT.to_string(), "Eq.  sum".to_string(), number);
    let doc = document_from_section(&captioned_equation_section());
    assert_eq!(equation_parts(&doc), expected, "HWPX read");

    let hwp = tmp("equation.hwp");
    let report = hwp5::write_document(&doc, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp = hwp5::read_document(&hwp).unwrap().document;
    assert_eq!(
        equation_parts(&from_hwp),
        expected,
        "HWPX -> HWP 5.0: {report:?}"
    );

    let hwpx = tmp("equation.hwpx");
    hwpx::write_document(&from_hwp, &hwpx).unwrap();
    let xml = section_xml_of(&hwpx);
    assert!(xml.contains(r#"numType="EQUATION""#), "{xml}");
    let caption_at = xml.find("<hp:caption").expect("caption written");
    assert!(
        caption_at < xml.find("<hp:script>").unwrap(),
        "caption before script: {xml}"
    );
    let from_hwpx = hwpx::read_document(&hwpx).unwrap().document;
    assert_eq!(equation_parts(&from_hwpx), expected, "HWP 5.0 -> HWPX");

    let again = tmp("equation-again.hwp");
    hwp5::write_document(&from_hwpx, &again, &hwp5::WriteOptions::default()).unwrap();
    let reread = hwp5::read_document(&again).unwrap().document;
    assert_eq!(
        equation_parts(&reread),
        expected,
        "HWP 5.0 -> HWPX -> HWP 5.0"
    );
}

/// A complete 1x1 transparent PNG, including valid CRCs and an IEND chunk.
const VALID_PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x60, 0x00, 0x02, 0x00,
    0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn picture_xml(id: u32) -> String {
    format!(
        r##"<hp:pic id="{id}" zOrder="0" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="1000" height="500"/><hp:curSz width="1000" height="500"/><hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="500" centerY="250" rotateimage="1"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo><hc:img binaryItemIDRef="img" bright="0" contrast="0" effect="REAL_PIC" alpha="0"/><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="1000" y="0"/><hc:pt2 x="1000" y="500"/><hc:pt3 x="0" y="500"/></hp:imgRect><hp:imgClip left="0" right="1000" top="0" bottom="500"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="1000" dimheight="500"/><hp:sz width="1000" widthRelTo="ABSOLUTE" height="500" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/></hp:pic>"##
    )
}

fn set_picture_common_id(picture: &mut hwp_model::Picture, id: u32) {
    picture.extras.clear();
    picture.common_data = vec![0; 40];
    picture.common_data[32..36].copy_from_slice(&id.to_le_bytes());
    picture.instance_id = None;
}

fn reference_xml(target: u32, kind: u32) -> String {
    let command = format!("?#{target};{kind};1;0;0;");
    let ref_type = KINDS[kind as usize].1;
    format!(
        r#"<hp:ctrl><hp:fieldBegin id="90" type="CROSSREF" name="" editable="0" dirty="0" zorder="-1" fieldid="628650598" metaTag=""><hp:parameters cnt="8" name=""><hp:booleanParam name="Fiexde">1</hp:booleanParam><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">{command}</hp:stringParam><hp:stringParam name="RefPath">?#{target};</hp:stringParam><hp:stringParam name="RefType">{ref_type}</hp:stringParam><hp:stringParam name="RefContentType">OBJECT_TYPE_NUMBER</hp:stringParam><hp:booleanParam name="RefHyperLink">false</hp:booleanParam><hp:stringParam name="RefOpenType">HWPHYPERLINK_JUMP_CURRENTTAB</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t>2</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="90" fieldid="628650598"/></hp:ctrl>"#
    )
}

/// Every table, picture and equation id in document order, and every reference target.
fn ids_and_targets(doc: &Document) -> (Vec<u32>, Vec<u32>) {
    fn walk(paragraphs: &[Paragraph], ids: &mut Vec<u32>, targets: &mut Vec<u32>) {
        for para in paragraphs {
            for control in &para.controls {
                ids.extend(hwp_model::object_instance_id(control));
                if let Control::Generic(g) = control
                    && let Some(reference) = hwp_model::cross_ref::cross_reference(g)
                {
                    targets.push(reference.object_id);
                }
                match control {
                    Control::Table(table) => {
                        if let Some(caption) = &table.caption {
                            walk(&caption.paragraphs, ids, targets);
                        }
                        for cell in &table.cells {
                            walk(&cell.paragraphs, ids, targets);
                        }
                    }
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            walk(&caption.paragraphs, ids, targets);
                        }
                    }
                    Control::Generic(generic) => {
                        for list in &generic.paragraph_lists {
                            walk(&list.paragraphs, ids, targets);
                        }
                        if let Some(caption) = &generic.caption {
                            walk(&caption.paragraphs, ids, targets);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let (mut ids, mut targets) = (Vec::new(), Vec::new());
    for section in &doc.sections {
        walk(&section.paragraphs, &mut ids, &mut targets);
    }
    (ids, targets)
}

fn assert_reference_targets(doc: &Document, step: &str) {
    fn walk(
        paragraphs: &[Paragraph],
        objects: &mut std::collections::BTreeMap<u32, u32>,
        references: &mut Vec<hwp_model::cross_ref::CrossRef>,
    ) {
        for para in paragraphs {
            for control in &para.controls {
                let kind = match control {
                    Control::Table(_) => Some(0),
                    Control::Picture(_) => Some(1),
                    Control::Generic(g) if g.equation.is_some() => Some(2),
                    _ => None,
                };
                if let (Some(kind), Some(id)) = (kind, hwp_model::object_instance_id(control)) {
                    assert!(
                        objects.insert(id, kind).is_none(),
                        "duplicate object id {id}"
                    );
                }
                if let Control::Generic(g) = control
                    && let Some(reference) = hwp_model::cross_ref::cross_reference(g)
                {
                    references.push(reference);
                }
                for list in hwp_model::memo::nested_paragraph_lists(control) {
                    walk(list, objects, references);
                }
            }
        }
    }

    let (mut objects, mut cross_refs) = (std::collections::BTreeMap::new(), Vec::new());
    for section in &doc.sections {
        walk(&section.paragraphs, &mut objects, &mut cross_refs);
    }
    assert_eq!(
        objects,
        std::collections::BTreeMap::from([
            (object_id_for_kind(0), 0),
            (object_id_for_kind(1), 1),
            (object_id_for_kind(2), 2),
        ]),
        "{step}: one table, picture and equation"
    );
    let expected: Vec<_> = references()
        .into_iter()
        .map(
            |(kind, content, hyperlink, _)| hwp_model::cross_ref::CrossRef {
                object_id: object_id_for_kind(kind),
                kind,
                content,
                hyperlink,
            },
        )
        .collect();
    assert_eq!(cross_refs, expected, "{step}: twelve typed references");
    for reference in cross_refs {
        assert_eq!(
            objects.get(&reference.object_id),
            Some(&reference.kind),
            "{step}: {:?} reference resolves to one object of the same kind",
            reference
        );
    }
}

/// AC1 / ruling 7: a reference to the second of two pictures still names the second picture
/// after HWPX -> HWP 5.0 -> HWPX.
#[test]
fn reference_follows_the_second_of_two_pictures_through_hwp5() {
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>See </hp:t>{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(805306368),
        picture_xml(805306369),
        reference_xml(805306369, 1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let check = |doc: &Document, step: &str| {
        let (ids, targets) = ids_and_targets(doc);
        assert_eq!(ids.len(), 2, "{step}: two pictures, {ids:?}");
        assert_ne!(ids[0], ids[1], "{step}: distinct ids");
        assert_eq!(
            targets,
            [ids[1]],
            "{step}: the reference names the second picture"
        );
    };
    check(&doc, "HWPX read");
    let first = tmp("two-pictures.hwpx");
    hwpx::write_document(&doc, &first).unwrap();
    let from_hwpx = hwpx::read_document(&first).unwrap().document;
    check(&from_hwpx, "HWPX -> HWPX");
    let hwp = tmp("two-pictures.hwp");
    hwp5::write_document(&from_hwpx, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp = hwp5::read_document(&hwp).unwrap().document;
    check(&from_hwp, "HWPX -> HWP 5.0");
    let back = tmp("two-pictures-back.hwpx");
    hwpx::write_document(&from_hwp, &back).unwrap();
    check(
        &hwpx::read_document(&back).unwrap().document,
        "HWPX -> HWP 5.0 -> HWPX",
    );
}

#[test]
fn synthesized_picture_id_skips_a_source_cross_reference_target() {
    let reference_target = hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.start;
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(0),
        reference_xml(reference_target, 1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });

    let output = tmp("fresh-picture-id-skips-reference.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let (ids, targets) = ids_and_targets(&written);

    assert_eq!(ids.len(), 1, "one synthesized picture: {ids:?}");
    assert_eq!(targets, [reference_target]);
    assert_ne!(
        ids[0], reference_target,
        "a synthesized HWP5 picture must not take the ID named by a source reference"
    );
}

#[test]
fn synthesized_picture_keeps_its_common_data_id_for_references() {
    let reference_target = 77;
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(0),
        reference_xml(reference_target, 1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let picture = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("picture parsed");
    set_picture_common_id(picture, reference_target);

    let output = tmp("synthesized-picture-keeps-common-id.hwp");
    let report =
        hwp5::write_document_with_report(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let (ids, targets) = ids_and_targets(&written);

    assert_eq!(
        ids,
        [reference_target],
        "the synthesized picture keeps its ID"
    );
    assert_eq!(
        targets,
        [reference_target],
        "the reference still names the picture"
    );
    assert!(
        report.warnings.iter().all(|warning| {
            !warning.contains("상호참조 대상 개체") || !warning.contains("77")
        }),
        "the valid reference has no missing-target warning: {:?}",
        report.warnings
    );
}

#[test]
fn synthesized_pictures_with_duplicate_common_data_ids_get_distinct_ids() {
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(0),
        picture_xml(1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let pictures = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .filter_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(pictures.len(), 2, "two synthesized pictures");
    for picture in pictures {
        set_picture_common_id(picture, 77);
    }
    let mut prepared = doc.clone();
    let mut prepare_report = hwp_model::WriteReport::new();
    hwp5::write::prepare_object_instance_ids(&mut prepared, &mut prepare_report).unwrap();
    let prepared_ids = ids_and_targets(&prepared).0;
    assert_eq!(prepared_ids, [77], "one duplicate keeps the source ID");

    let output = tmp("synthesized-pictures-duplicate-common-ids.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let (ids, _) = ids_and_targets(&written);

    assert_eq!(ids.len(), 2, "both pictures are written: {ids:?}");
    assert_ne!(
        ids[0], ids[1],
        "duplicate common-data IDs are reminted: {ids:?}"
    );
    assert!(ids.contains(&77), "the first picture keeps its ID: {ids:?}");
}

#[test]
fn unsupported_reference_kind_uses_generic_field_path_in_both_writers() {
    let command = "?#77;3;1;0;0;";
    let mut doc = hwp_convert::from_markdown("x\n");
    let control = Control::Generic(GenericControl {
        ctrl_id: *b"%xrf",
        data: hwp_convert::field::make_field_command_data(b"%xrf", command),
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
    });
    let paragraph = &mut doc.sections[0].paragraphs[0];
    let ctrl_index = paragraph.controls.len() as u32;
    paragraph.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"%xrf",
        payload: Vec::new(),
        ctrl_index: Some(ctrl_index),
    });
    paragraph.controls.push(control);

    let hwp_path = tmp("unsupported-reference-kind.hwp");
    hwp5::write_document(&doc, &hwp_path, &hwp5::WriteOptions::default()).unwrap();
    let hwp_read = hwp5::read_document(&hwp_path).unwrap().document;
    assert_eq!(crossref_commands(&hwp_read), [command.to_string()]);

    let hwpx_path = tmp("unsupported-reference-kind.hwpx");
    hwpx::write_document(&doc, &hwpx_path).unwrap();
    let xml = section_xml_of(&hwpx_path);
    assert!(
        xml.contains(r#"type="CROSSREF""#),
        "generic field type: {xml}"
    );
    assert!(
        xml.contains(&format!(
            r#"<hp:stringParam name="Command">{command}</hp:stringParam>"#
        )),
        "generic field Command is unchanged: {xml}"
    );
    assert!(!xml.contains("<hp:stringParam name=\"RefType\">"), "{xml}");
    let hwpx_read = hwpx::read_document(&hwpx_path).unwrap().document;
    assert_eq!(crossref_commands(&hwpx_read), [command.to_string()]);
}

#[test]
fn hwp5_picture_id_remap_preserves_unmeasured_reference_kind() {
    let picture_id = 0x3000_0000;
    let table_id = picture_id ^ 0x0010_0000;
    let unsupported_reference = reference_xml(picture_id, 1).replace(
        &format!("?#{picture_id};1;1;0;0;"),
        &format!("?#{picture_id};3;1;0;0;"),
    );
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(picture_id),
        table_xml(table_id, 1),
        unsupported_reference,
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let before = crossref_commands(&doc);
    assert_eq!(before, [format!("?#{picture_id};3;1;0;0;")]);

    let output = tmp("unsupported-kind-picture-remap.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    assert_eq!(crossref_commands(&written), before, "kind 3 was retargeted");
}

#[test]
fn hwp5_does_not_report_unmeasured_reference_kind_as_unresolved() {
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        reference_xml(5, 1).replace("?#5;1;1;0;0;", "?#5;3;1;0;0;"),
    );
    let doc = document_from_section(&xml);
    let output = tmp("unsupported-kind-no-missing-target-warning.hwp");
    let report =
        hwp5::write_document_with_report(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .all(|warning| !warning.contains("상호참조 대상 개체")),
        "kind 3 is outside the supported object-id reference set: {report:?}"
    );
}

#[test]
fn synthesized_table_id_skips_a_source_cross_reference_target() {
    let reference_target = 0x5000_0000 | 42;
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        table_xml(0, 42),
        reference_xml(reference_target, 0),
    );
    let doc = document_from_section(&xml);
    let output = tmp("fresh-table-id-skips-reference.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let (ids, targets) = ids_and_targets(&written);

    assert_eq!(ids.len(), 1, "one synthesized table: {ids:?}");
    assert_eq!(targets, [reference_target]);
    assert_ne!(
        ids[0], reference_target,
        "a synthesized HWP5 table must not take the ID named by a source reference"
    );
}

fn table_xml(id: u32, z: u32) -> String {
    format!(
        r#"<hp:tbl id="{id}" zOrder="{z}" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="1000" widthRelTo="ABSOLUTE" height="500" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:tr><hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>c</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc></hp:tr></hp:tbl>"#
    )
}

/// Ruling 7: two objects sharing one id in the source get distinct ids in the output, and the
/// reference that named the shared id is kept as written and reported, not guessed.
#[test]
fn duplicate_source_ids_get_distinct_ids_and_the_reference_is_reported() {
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        table_xml(77, 1),
        table_xml(77, 2),
        reference_xml(77, 0),
    );
    let doc = document_from_section(&xml);
    let hwp = tmp("duplicate.hwp");
    let report = hwp5::write_document(&doc, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let (ids, targets) = ids_and_targets(&hwp5::read_document(&hwp).unwrap().document);
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_ne!(ids[0], ids[1], "HWP 5.0: distinct ids {ids:?}");
    assert_eq!(targets, [77], "the reference text is kept");
    assert!(
        report.iter().any(|w| w.contains("77")),
        "HWP 5.0 reports the ambiguous reference: {report:?}"
    );

    let hwpx_out = tmp("duplicate.hwpx");
    let hwpx_report = hwpx::write_document_with_report(&doc, &hwpx_out).unwrap();
    let (ids, targets) = ids_and_targets(&hwpx::read_document(&hwpx_out).unwrap().document);
    assert_ne!(ids[0], ids[1], "HWPX: distinct ids {ids:?}");
    assert_eq!(targets, [77], "the reference text is kept");
    assert!(
        hwpx_report.warnings.iter().any(|w| w.contains("77")),
        "HWPX reports the ambiguous reference: {:?}",
        hwpx_report.warnings
    );
}

/// A placement-only table must not fall back to the z-order-derived ID when that ID is already
/// held by another table, whether its source ID was duplicated or absent.
#[test]
fn synthesized_table_ids_avoid_the_z_order_fallback_collision() {
    let collision_id = 0x5000_002a;
    let cases = [
        (
            "duplicate-table-id.hwp",
            table_xml(collision_id, 1),
            table_xml(collision_id, 42),
        ),
        (
            "missing-table-id.hwp",
            table_xml(collision_id, 1),
            table_xml(0, 42),
        ),
    ];

    for (name, first_table, second_table) in cases {
        let xml = format!(
            r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{first_table}{second_table}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
            reference_xml(collision_id, 0),
        );
        let doc = document_from_section(&xml);
        let output = tmp(name);
        let report = hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
        let written = hwp5::read_document(&output).unwrap().document;
        let (ids, targets) = ids_and_targets(&written);
        assert_eq!(ids.len(), 2, "{name}: {ids:?}");
        assert_ne!(
            ids[0], ids[1],
            "{name}: synthesized table ids must be unique"
        );
        assert_eq!(ids[0], collision_id, "{name}: preserve the first table id");
        assert_eq!(
            targets,
            [collision_id],
            "{name}: keep the source reference target"
        );
        if name == "duplicate-table-id.hwp" {
            assert!(
                report.iter().any(|warning| warning.contains("1342177322")),
                "{name}: report that the shared source id is ambiguous: {report:?}"
            );
        }
        std::fs::remove_file(output).unwrap();
    }
}

#[test]
fn kept_picture_ids_do_not_collide_with_derived_picture_record_ids() {
    let first_id = 0x3000_0000;
    let second_id = 0x3010_0000;
    let second_picture = picture_xml(second_id).replace("zOrder=\"0\"", "zOrder=\"1\"");
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(first_id),
        second_picture,
        reference_xml(second_id, 1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let output = tmp("kept-picture-derived-id-collision.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let (ids, targets) = ids_and_targets(&written);
    assert_eq!(ids.len(), 2, "both pictures are present: {ids:?}");
    let object_ids: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    assert!(
        ids.iter()
            .all(|id| !object_ids.contains(&(id ^ 0x0010_0000))),
        "picture record IDs must not collide with any object ID: {ids:x?}"
    );
    let second_written_id = written.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) if picture.z_order == 1 => {
                hwp_model::picture_instance_id(picture)
            }
            _ => None,
        })
        .expect("second picture id");
    assert_eq!(
        targets,
        [second_written_id],
        "the reference follows its picture"
    );
    std::fs::remove_file(output).unwrap();
}

#[test]
fn kept_picture_derived_record_id_avoids_a_kept_table_id() {
    let source_picture_id = 0x3000_0000;
    let table_id = source_picture_id ^ 0x0010_0000;
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        picture_xml(source_picture_id),
        table_xml(table_id, 1),
        reference_xml(source_picture_id, 1),
    );
    let mut doc = document_from_section(&xml);
    doc.bin_streams.push(hwp_model::BinStream {
        name: "img".to_string(),
        data: VALID_PNG_1X1.to_vec(),
    });
    let picture = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("picture parsed");
    set_picture_common_id(picture, source_picture_id);
    let output = tmp("kept-picture-derived-id-collides-with-table.hwp");
    hwp5::write_document(&doc, &output, &hwp5::WriteOptions::default()).unwrap();
    let written = hwp5::read_document(&output).unwrap().document;
    let picture = written.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Picture(picture) => Some(picture),
            _ => None,
        })
        .expect("picture written");
    let picture_id = hwp_model::picture_instance_id(picture).expect("picture instance id");
    let table_id = written.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => hwp_model::table_instance_id(table),
            _ => None,
        })
        .expect("table instance id");
    fn picture_record_id(records: &[hwp_model::OpaqueRecord]) -> Option<u32> {
        for record in records {
            if record.tag == hwp_model::object_ids::SHAPE_COMPONENT_PICTURE_TAG
                && let Some(bytes) = record.data.get(74..78)
            {
                return Some(u32::from_le_bytes(bytes.try_into().ok()?));
            }
            if let Some(id) = picture_record_id(&record.children) {
                return Some(id);
            }
        }
        None
    }
    let record_id = picture_record_id(&picture.extras).expect("picture record id");
    assert_ne!(
        record_id, table_id,
        "picture record must not reuse a table id"
    );
    let (ids, targets) = ids_and_targets(&written);
    assert_eq!(ids.len(), 2, "picture and table are present: {ids:?}");
    assert_ne!(ids[0], ids[1], "picture and table ids are unique: {ids:?}");
    assert_ne!(picture_id, source_picture_id, "the picture id is reminted");
    assert_eq!(
        targets,
        [picture_id],
        "the reference stays with its picture"
    );
    assert!(
        ids.contains(&table_id),
        "table id remains present: {ids:x?}"
    );
    std::fs::remove_file(output).unwrap();
}

fn memo_document_with_table_reference() -> Document {
    let mut doc = hwp_convert::from_markdown("anchor\n");
    doc.meta.source_format = "hwpx".to_string();
    let anchor_paragraph = doc.sections[0].paragraphs.len() - 1;
    hwp_convert::edit::add_memo(
        &mut doc,
        0,
        &hwp_convert::edit::MemoAnchor {
            para: anchor_paragraph,
            start: 16,
            end: 17,
        },
        "author",
        Some(0),
        &["placeholder".to_string()],
    )
    .unwrap();

    let body = document_from_section(&format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}{}</hp:run></hp:p></hs:sec>"#,
        table_xml(77, 1),
        reference_xml(77, 0),
    ));
    let body_paragraph = body
        .sections
        .into_iter()
        .next()
        .expect("section")
        .paragraphs
        .into_iter()
        .last()
        .expect("body paragraph");
    let memo = doc.sections[0].paragraphs[anchor_paragraph]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::Generic(generic) if hwp_model::memo::is_memo_anchor(generic) => Some(generic),
            _ => None,
        })
        .expect("memo anchor");
    memo.paragraph_lists[0].paragraphs = vec![body_paragraph];
    doc
}

#[test]
fn memo_body_object_and_reference_survive_merge_and_both_writers() {
    let primary = document_from_section(&format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        table_xml(100, 1),
    ));
    let mut secondary = primary.clone();
    secondary.sections = memo_document_with_table_reference().sections;
    let merged = hwp_convert::document_merge::merge_documents(&[primary, secondary])
        .unwrap()
        .document;
    let (ids, targets) = ids_and_targets(&merged);
    assert_eq!(ids.len(), 2, "primary and memo-body tables: {ids:?}");
    assert_ne!(ids[0], ids[1], "merge assigns a distinct memo-body id");
    assert_eq!(targets, [ids[1]], "merge retargets the memo-body reference");

    let hwp = tmp("memo-body-crossref.hwp");
    let report =
        hwp5::write_document_with_report(&merged, &hwp, &hwp5::WriteOptions::default()).unwrap();
    assert!(
        report.warnings.iter().all(|warning| {
            !warning.contains("상호참조 대상 개체") || !warning.contains(&ids[1].to_string())
        }),
        "HWP 5.0 must count memo-body targets before checking references: {:?}",
        report.warnings
    );

    let hwpx = tmp("memo-body-crossref.hwpx");
    hwpx::write_document(&merged, &hwpx).unwrap();
    let from_hwpx = hwpx::read_document(&hwpx).unwrap().document;
    let (ids, targets) = ids_and_targets(&from_hwpx);
    assert_eq!(targets, [ids[1]], "HWPX keeps the memo-body object target");
    std::fs::remove_file(hwp).unwrap();
    std::fs::remove_file(hwpx).unwrap();
}

/// Ruling 7: a copied table does not keep its source's id, and a reference to the source
/// still names the source.
#[test]
fn copied_table_gets_its_own_id() {
    let xml = format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>anchor</hp:t>{}</hp:run></hp:p><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{}</hp:run></hp:p></hs:sec>"#,
        table_xml(4242, 1),
        reference_xml(4242, 0),
    );
    let mut doc = document_from_section(&xml);
    hwp_convert::edit::clone_table(
        &mut doc,
        0,
        "anchor",
        hwp_convert::edit::CloneTextMode::Keep,
    )
    .unwrap();
    let (ids, targets) = ids_and_targets(&doc);
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_eq!(ids[0], 4242, "the source keeps its id");
    assert_ne!(ids[1], 4242, "the copy gets its own id");
    assert_eq!(targets, [4242], "the reference still names the source");
    let hwpx_out = tmp("copied.hwpx");
    hwpx::write_document(&doc, &hwpx_out).unwrap();
    let (ids, targets) = ids_and_targets(&hwpx::read_document(&hwpx_out).unwrap().document);
    assert_ne!(ids[0], ids[1], "HWPX: {ids:?}");
    assert_eq!(targets, [ids[0]], "HWPX: the reference names the source");
}
