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

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hwpx-object-ids-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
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

/// AC3: a single-section document writes exactly what the single-section writer wrote before:
/// the document path now threads one id state through the sections, and for one section that
/// state starts empty.
#[test]
fn single_section_output_is_unchanged() {
    let doc = document(&[&[table_xml(0), table_xml(77), reference_xml(77)]]);
    let out = tmp("single.hwpx");
    hwpx::write_document(&doc, &out).unwrap();
    let mut bins = hwpx::write::section::BinCollector::default();
    let alone = hwpx::write::section::write_section_with_report(
        &doc,
        &doc.sections[0],
        false,
        &mut bins,
        &mut hwp_model::WriteReport::new(),
    );
    assert_eq!(entry(&out, "Contents/section0.xml"), alone);
}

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
