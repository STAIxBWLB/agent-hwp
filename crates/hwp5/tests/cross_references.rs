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

/// The twelve (kind, content) pairs, the hyperlink flag alternating.
fn references() -> Vec<(u32, u32, bool, String)> {
    let mut out = Vec::new();
    for (kind, _) in KINDS {
        for (content, _) in CONTENTS {
            let link = (kind + content) % 2 == 1;
            let command = format!("?#{};{kind};{content};{};0;", 900 + kind, u8::from(link));
            out.push((kind, content, link, command));
        }
    }
    out
}

/// The fieldBegin parameters Hancom writes for one reference.
fn hancom_parameters(kind: u32, content: u32, link: bool, command: &str) -> String {
    format!(
        r#"<hp:parameters cnt="8" name=""><hp:booleanParam name="Fiexde">1</hp:booleanParam><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">{command}</hp:stringParam><hp:stringParam name="RefPath">?#{};</hp:stringParam><hp:stringParam name="RefType">{}</hp:stringParam><hp:stringParam name="RefContentType">{}</hp:stringParam><hp:booleanParam name="RefHyperLink">{link}</hp:booleanParam><hp:stringParam name="RefOpenType">HWPHYPERLINK_JUMP_CURRENTTAB</hp:stringParam></hp:parameters>"#,
        900 + kind,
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
    format!(
        r#"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{runs}</hp:run></hp:p></hs:sec>"#
    )
}

/// AC1/AC2 for the field itself: every kind and content keeps its Command through
/// HWPX -> HWP 5.0 -> HWPX, the HWP 5.0 field has the measured bytes, and the written HWPX field
/// the measured attributes and parameters.
#[test]
fn cross_references_keep_type_parameters_and_bytes_both_ways() {
    let doc = document_from_section(&crossref_section());
    let expected: Vec<String> = references().into_iter().map(|r| r.3).collect();
    assert_eq!(crossref_commands(&doc), expected, "HWPX read");

    let hwp = tmp("crossref.hwp");
    hwp5::write_document(&doc, &hwp, &hwp5::WriteOptions::default()).unwrap();
    let from_hwp = hwp5::read_document(&hwp).unwrap().document;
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
    assert_eq!(crossref_commands(&back), expected, "HWP 5.0 -> HWPX");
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
