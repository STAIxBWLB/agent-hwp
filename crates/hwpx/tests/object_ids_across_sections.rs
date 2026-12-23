//! Fresh HWPX object ids are unique across the sections of one document, in a full write and
//! in a surgical rewrite of one section, and a cross-reference to a shared id is reported apart
//! from one to an absent id (#850).

use std::io::Read;
use std::path::{Path, PathBuf};

use hwp_model::{Control, Document, Paragraph};

/// A table whose `id` is `id` (0 reads as no stored id).
fn table_xml(id: u32) -> String {
    format!(
        r#"<hp:tbl id="{id}" zOrder="0" numberingType="TABLE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="CELL" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="1" noAdjust="0"><hp:sz width="1000" widthRelTo="ABSOLUTE" height="500" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:tr><hp:tc name="" header="0" hasMargin="0" protect="0" editable="0" dirty="0" borderFillIDRef="1"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="CENTER" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0"><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0"><hp:t>c</hp:t></hp:run></hp:p></hp:subList><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="500"/><hp:cellMargin left="0" right="0" top="0" bottom="0"/></hp:tc></hp:tr></hp:tbl>"#
    )
}

/// A cross-reference to the table number of object `target`.
fn reference_xml(target: u32) -> String {
    format!(
        r#"<hp:ctrl><hp:fieldBegin id="90" type="CROSSREF" name="" editable="0" dirty="0" zorder="-1" fieldid="628650598" metaTag=""><hp:parameters cnt="8" name=""><hp:booleanParam name="Fiexde">1</hp:booleanParam><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">?#{target};0;1;0;0;</hp:stringParam><hp:stringParam name="RefPath">?#{target};</hp:stringParam><hp:stringParam name="RefType">TARGET_TABLE</hp:stringParam><hp:stringParam name="RefContentType">OBJECT_TYPE_NUMBER</hp:stringParam><hp:booleanParam name="RefHyperLink">false</hp:booleanParam><hp:stringParam name="RefOpenType">HWPHYPERLINK_JUMP_CURRENTTAB</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl><hp:t>2</hp:t><hp:ctrl><hp:fieldEnd beginIDRef="90" fieldid="628650598"/></hp:ctrl>"#
    )
}

fn section(runs: &[String]) -> hwp_model::Section {
    let paragraphs: String = runs
        .iter()
        .map(|run| {
            format!(
                r#"<hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{run}</hp:run></hp:p>"#
            )
        })
        .collect();
    let xml = format!(r#"<?xml version="1.0"?><hs:sec>{paragraphs}</hs:sec>"#);
    hwpx::read::section::parse_section(&xml)
        .expect("section xml")
        .0
}

/// A document with one section per entry of `sections`; every section starts with the same
/// synthesized section definition, so the sections differ only in the runs given.
fn document(sections: &[&[String]]) -> Document {
    let mut doc = hwp_convert::from_markdown("x");
    let sec_def = doc.sections[0].paragraphs[0].clone();
    doc.sections = sections.iter().map(|runs| section(runs)).collect();
    for section in &mut doc.sections {
        section.paragraphs.insert(0, sec_def.clone());
    }
    doc.meta.source_format = "hwpx".to_string();
    doc
}

/// A new path per call: the tests of one process run in parallel and may reuse a name.
fn tmp(name: &str) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("hwpx-object-ids-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(format!("{call}-{name}"))
}

fn entry(path: &Path, name: &str) -> String {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

/// The `id` of every table written in a section XML, in order.
fn table_ids(xml: &str) -> Vec<u32> {
    xml.match_indices("<hp:tbl id=\"")
        .map(|(at, tag)| {
            let rest = &xml[at + tag.len()..];
            rest[..rest.find('"').unwrap()].parse().unwrap()
        })
        .collect()
}

/// Every table id of a written package, over all its sections.
fn package_table_ids(path: &Path, sections: usize) -> Vec<u32> {
    (0..sections)
        .flat_map(|i| table_ids(&entry(path, &format!("Contents/section{i}.xml"))))
        .collect()
}

fn assert_distinct(ids: &[u32], what: &str) {
    let unique: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "{what}: ids repeat: {ids:?}");
}

/// AC1: two sections whose tables have no stored id write distinct ids.
#[test]
fn tables_without_stored_ids_get_distinct_ids_across_sections() {
    let doc = document(&[&[table_xml(0)], &[table_xml(0)]]);
    let out = tmp("fresh.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let ids = package_table_ids(&out, 2);
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_distinct(&ids, "fresh ids");
}

/// AC2: two sections whose tables share one stored id write distinct ids.
#[test]
fn tables_sharing_a_stored_id_get_distinct_ids_across_sections() {
    let doc = document(&[&[table_xml(77)], &[table_xml(77)]]);
    let out = tmp("shared.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let ids = package_table_ids(&out, 2);
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_distinct(&ids, "shared stored id");
}

/// A kept id in one section and a fresh id in the other do not meet either, and the kept id is
/// written unchanged.
#[test]
fn a_fresh_id_avoids_a_kept_id_in_another_section() {
    let doc = document(&[&[table_xml(0), table_xml(0)], &[table_xml(3)]]);
    let out = tmp("kept.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let ids = package_table_ids(&out, 2);
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert_eq!(ids[2], 3, "the kept id is written as it is");
    assert_distinct(&ids, "kept and fresh ids");
}

/// Every ` id="N"` attribute of a section XML, in document order: paragraph, field and object
/// ids alike.
fn all_ids(xml: &str) -> Vec<u32> {
    xml.match_indices(" id=\"")
        .filter_map(|(at, tag)| {
            let rest = &xml[at + tag.len()..];
            rest[..rest.find('"').unwrap()].parse().ok()
        })
        .collect()
}

/// AC3: a single-section document writes the ids the code before #850 wrote for it (recorded
/// on ac26080a), and the document path still matches the single-section writer.
#[test]
fn single_section_output_is_unchanged() {
    let doc = document(&[&[table_xml(0), rect_xml(0), table_xml(77), reference_xml(77)]]);
    let out = tmp("single.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let written = entry(&out, "Contents/section0.xml");
    assert_eq!(all_ids(&written), SINGLE_SECTION_IDS, "{written}");
    let mut bins = hwpx::write::section::BinCollector::default();
    let alone = hwpx::write::section::write_section_with_report(
        &doc,
        &doc.sections[0],
        false,
        &mut bins,
        &mut hwp_model::WriteReport::new(),
    );
    assert_eq!(written, alone);
}

/// The ids ac26080a writes for the document of [`single_section_output_is_unchanged`].
const SINGLE_SECTION_IDS: &[u32] = &[1, 2, 3, 4, 5, 6, 8, 77, 9, 10, 11];

/// The surgical rewrite of one section gives its fresh object ids values that the sections it
/// leaves alone do not hold.
#[test]
fn a_surgical_rewrite_avoids_ids_of_sections_it_leaves_alone() {
    let source = tmp("surgical-source.hwpx");
    hwpx::write_document(&document(&[&[table_xml(0)], &[table_xml(0)]]), &source).unwrap();
    let kept = table_ids(&entry(&source, "Contents/section0.xml"));
    let mut doc = hwpx::read_document(&source).unwrap().document;
    // A new table without an id in section 1, the only section rewritten.
    let new_table = doc.sections[1]
        .paragraphs
        .iter()
        .find(|p| p.controls.iter().any(|c| matches!(c, Control::Table(_))))
        .cloned()
        .map(|mut p: Paragraph| {
            for control in &mut p.controls {
                if let Control::Table(t) = control {
                    t.instance_id = None;
                    t.common_data.clear();
                }
            }
            p
        })
        .unwrap();
    doc.sections[1].paragraphs.push(new_table);
    let out = tmp("surgical.hwpx");
    hwpx::patch::rewrite_document_staged(
        &source,
        &out,
        &doc,
        &hwpx::patch::DirtyEntries {
            sections: Some(vec![1]),
            header: false,
            content_hpf: false,
        },
        &hwpx::package::PackageLimits::default(),
    )
    .unwrap();
    assert_eq!(
        entry(&out, "Contents/section0.xml"),
        entry(&source, "Contents/section0.xml"),
        "the section left alone is copied as it is"
    );
    let rewritten = table_ids(&entry(&out, "Contents/section1.xml"));
    let mut all = kept.clone();
    all.extend(&rewritten);
    assert_eq!(all.len(), 3, "{all:?}");
    assert_distinct(&all, "surgical rewrite");
}

/// AC5: a reference to an id two objects share and a reference to an id no object holds get
/// different warnings.
#[test]
fn shared_and_missing_reference_targets_get_different_warnings() {
    let shared = document(&[&[table_xml(77), reference_xml(77)], &[table_xml(77)]]);
    let missing = document(&[&[table_xml(77), reference_xml(55)]]);
    let warning = |doc: &Document, name: &str, id: &str| {
        let report = hwpx::write_document_with_report(doc, &tmp(name)).unwrap();
        let found: Vec<_> = report
            .warnings
            .iter()
            .filter(|w| w.contains("상호참조") && w.contains(id))
            .cloned()
            .collect();
        assert_eq!(found.len(), 1, "{name}: {:?}", report.warnings);
        found[0].clone()
    };
    let shared = warning(&shared, "shared-ref.hwpx", "77");
    let missing = warning(&missing, "missing-ref.hwpx", "55");
    assert!(shared.contains("하나로 정할 수 없어"), "{shared}");
    assert!(missing.contains("찾을 수 없어"), "{missing}");
}

/// A top-level rectangle shape whose `id` is `id`.
fn rect_xml(id: u32) -> String {
    format!(
        r##"<hp:rect id="{id}" zOrder="0" numberingType="PICTURE" textWrap="IN_FRONT_OF_TEXT" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" ratio="0"><hp:sz width="2000" widthRelTo="ABSOLUTE" height="1000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="0" affectLSpacing="0" flowWithText="1" allowOverlap="1" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:lineShape color="#000000" width="33" style="SOLID"/></hp:rect>"##
    )
}

/// The `id` of every drawing object written in a section XML (tables, pictures, equations
/// and shapes), in order.
fn object_ids(xml: &str) -> Vec<u32> {
    const ELEMENTS: &[&str] = &[
        "tbl",
        "pic",
        "equation",
        "rect",
        "ellipse",
        "line",
        "polygon",
        "curve",
        "arc",
        "container",
        "ole",
        "chart",
    ];
    let mut ids = Vec::new();
    for element in ELEMENTS {
        let open = format!("<hp:{element} id=\"");
        for (at, _) in xml.match_indices(&open) {
            let rest = &xml[at + open.len()..];
            ids.push(rest[..rest.find('"').unwrap()].parse().unwrap());
        }
    }
    ids
}

fn package_object_ids(path: &Path, sections: usize) -> Vec<u32> {
    (0..sections)
        .flat_map(|i| object_ids(&entry(path, &format!("Contents/section{i}.xml"))))
        .collect()
}

fn assert_two_section_ids_distinct(name: &str, first: String, second: String) {
    let doc = document(&[&[first], &[second]]);
    let out = tmp(&format!("{name}.hwpx"));
    hwpx::write_document(&doc, &out).unwrap();
    let ids = package_object_ids(&out, 2);
    assert_eq!(ids.len(), 2, "{name}: {ids:?}");
    assert_distinct(&ids, name);
}

/// A shape in one section and a table without a stored id in the other get distinct ids.
#[test]
fn a_shape_and_a_table_get_distinct_ids_across_sections() {
    assert_two_section_ids_distinct("shape-table", rect_xml(0), table_xml(0));
}

/// A shape in each of two sections: each gets its own id.
#[test]
fn shapes_get_distinct_ids_across_sections() {
    assert_two_section_ids_distinct("shape-shape", rect_xml(0), rect_xml(0));
}

/// A container that the reader keeps as raw XML, whose own `id` is `id`.
fn raw_container_xml(id: u32) -> String {
    format!(
        r##"<hp:container id="{id}" zOrder="1"><hp:sz width="6000" height="2400"/><hp:pos treatAsChar="1" vertOffset="1500" horzOffset="1000"/><hp:rect id="{}" ratio="10"><hp:sz width="2000" height="1000"/><hp:pos treatAsChar="0" vertOffset="200" horzOffset="100"/><hp:lineShape color="#FF0000" width="40" style="SOLID"/></hp:rect></hp:container>"##,
        id + 100
    )
}

/// A surgical rewrite of every section: a fresh table id in the first rewritten section must
/// not repeat the id of a raw captured object in a later rewritten section.
#[test]
fn a_surgical_rewrite_of_several_sections_avoids_later_raw_ids() {
    let source = tmp("raw-source.hwpx");
    hwpx::write_document(
        &document(&[&[table_xml(0)], &[raw_container_xml(3)]]),
        &source,
    )
    .unwrap();
    let mut doc = hwpx::read_document(&source).unwrap().document;
    assert!(
        doc.sections[1]
            .paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .any(|c| matches!(c, Control::Generic(g) if g.hwpx_raw_xml.is_some())),
        "the container is kept as raw XML"
    );
    // The table loses its id, so the rewrite gives it a fresh one.
    for control in doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
    {
        if let Control::Table(t) = control {
            t.instance_id = None;
            t.common_data.clear();
        }
    }
    let out = tmp("raw.hwpx");
    hwpx::patch::rewrite_document_staged(
        &source,
        &out,
        &doc,
        &hwpx::patch::DirtyEntries {
            sections: None,
            header: false,
            content_hpf: false,
        },
        &hwpx::package::PackageLimits::default(),
    )
    .unwrap();
    let ids = package_object_ids(&out, 2);
    assert!(ids.contains(&3), "the raw container keeps id 3: {ids:?}");
    assert_distinct(&ids, "rewrite of several sections");
}

#[test]
fn clash_free_section_keeps_its_bytes() {
    use sha2::{Digest, Sha256};
    let doc = document(&[&[table_xml(0), raw_container_xml(37)]]);
    let out = tmp("clash-free.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let xml = entry(&out, "Contents/section0.xml");
    let digest: [u8; 32] = Sha256::digest(xml.as_bytes()).into();
    // SHA-256 of the complete section written at 0a682d77.
    assert_eq!(
        digest,
        [
            58, 5, 209, 90, 101, 9, 199, 96, 246, 110, 168, 183, 253, 87, 234, 125, 188, 100, 107,
            79, 108, 250, 6, 218, 223, 227, 191, 26, 190, 169, 87, 73
        ]
    );
}

#[test]
fn fresh_table_avoids_raw_id_in_same_section() {
    let doc = document(&[&[table_xml(0), raw_container_xml(3)]]);
    let out = tmp("same-section.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let ids = package_object_ids(&out, 1);
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&3));
    assert_distinct(&ids, "same section");
}

#[test]
fn surgical_rewrite_avoids_raw_id_in_same_section() {
    let source = tmp("same-source.hwpx");
    hwpx::write_document(
        &document(&[&[table_xml(71), raw_container_xml(3)]]),
        &source,
    )
    .unwrap();
    let doc = document(&[&[table_xml(0), raw_container_xml(3)]]);
    let out = tmp("same-rewrite.hwpx");
    hwpx::patch::rewrite_document_staged(
        &source,
        &out,
        &doc,
        &hwpx::patch::DirtyEntries {
            sections: Some(vec![0]),
            header: false,
            content_hpf: false,
        },
        &hwpx::package::PackageLimits::default(),
    )
    .unwrap();
    let ids = package_object_ids(&out, 1);
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&3) && !ids.contains(&71));
    assert_distinct(&ids, "same section rewrite");
}

fn table_before_raw(name: &str, raw: &str) -> u32 {
    let mut doc = document(&[&[table_xml(0), raw_container_xml(3)]]);
    doc.hwpx_section_xmlns
        .push(r#"xmlns:alt="http://www.hancom.co.kr/hwpml/2011/paragraph""#.into());
    doc.hwpx_section_xmlns
        .push(r#"xmlns:ext="urn:other""#.into());
    let capture = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|p| &mut p.controls)
        .find_map(|c| match c {
            Control::Generic(g) => g.hwpx_raw_xml.as_mut(),
            _ => None,
        })
        .unwrap();
    *capture = raw.to_owned();
    let out = tmp(name);
    hwpx::write_document(&doc, &out).unwrap();
    let xml = entry(&out, "Contents/section0.xml");
    assert!(xml.contains(raw));
    table_ids(&xml)[0]
}

#[test]
fn single_quoted_raw_id_is_reserved() {
    assert_ne!(
        table_before_raw("single.hwpx", "<hp:container id = '3'/>"),
        3
    );
}

#[test]
fn inherited_paragraph_prefix_reserves_raw_id() {
    assert_ne!(
        table_before_raw("alias.hwpx", r#"<alt:container id="3"></alt:container>"#),
        3
    );
}

#[test]
fn unrelated_markup_does_not_move_the_fresh_id() {
    assert_eq!(
        table_before_raw(
            "foreign.hwpx",
            r#"<hp:container id="37"><alt:rect xmlns:alt="urn:other" id="3"/><ext:rect id="3"/></hp:container>"#
        ),
        3
    );
}
