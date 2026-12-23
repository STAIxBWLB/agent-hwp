//! #802: a table's `textWrap` must survive HWPX -> .hwp (common-data bits 21-23) and
//! HWPX -> HWPX. Measured on Hancom 12.30.0: bits 21-23 are SQUARE 0, TIGHT 0,
//! THROUGH 0, TOP_AND_BOTTOM 1, BEHIND_TEXT 2, IN_FRONT_OF_TEXT 3. TIGHT and THROUGH
//! share SQUARE's code, so a .hwp round trip keeps only the code, not the name.

use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::Command;

use zip::ZipArchive;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("table-text-wrap-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn write_hwpx(path: &PathBuf, text_wrap: Option<&str>) {
    let wrap_attr = text_wrap.map_or(String::new(), |w| format!(r#" textWrap="{w}""#));
    let section = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:tbl id="1" zOrder="0" numberingType="TABLE"{wrap_attr} textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="NONE" repeatHeader="0" rowCnt="1" colCnt="1" cellSpacing="0" borderFillIDRef="0" noAdjust="0"><hp:sz width="1000" widthRelTo="ABSOLUTE" height="1000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:tc><hp:cellAddr colAddr="0" rowAddr="0"/><hp:cellSpan colSpan="1" rowSpan="1"/><hp:cellSz width="1000" height="1000"/><hp:subList><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:t>x</hp:t></hp:run></hp:p></hp:subList></hp:tc></hp:tbl></hp:run></hp:p></hs:sec>"##
    );
    let file = std::fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/hwp+zip").unwrap();
    zip.start_file("version.xml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hv:HCFVersion xmlns:hv="http://www.hancom.co.kr/hwpml/2011/version" tagetApplication="WORDPROCESSOR" major="5" minor="1" micro="1" buildNumber="0" os="1" xmlVersion="1.5" application="Hancom Office Hangul" appVersion="9.1.1.4321"/>"#)
        .unwrap();
    zip.start_file("Contents/header.xml", deflated).unwrap();
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><hh:head xmlns:hh="http://www.hancom.co.kr/hwpml/2011/head"/>"#)
        .unwrap();
    zip.start_file("Contents/section0.xml", deflated).unwrap();
    zip.write_all(section.as_bytes()).unwrap();
    zip.finish().unwrap();
}

fn convert(input: &PathBuf, output: &PathBuf) {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .arg("convert")
        .arg(input)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "convert failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn hwp_wrap_code(path: &PathBuf) -> u32 {
    let result = hwp5::read_document(path).expect("read converted .hwp");
    for section in &result.document.sections {
        for paragraph in &section.paragraphs {
            for control in &paragraph.controls {
                if let hwp_model::Control::Table(table) = control {
                    assert!(
                        table.common_data.len() >= 4,
                        "table common_data too short"
                    );
                    let attr =
                        u32::from_le_bytes(table.common_data[..4].try_into().unwrap());
                    return (attr >> 21) & 0x7;
                }
            }
        }
    }
    panic!("no table found in converted .hwp");
}

fn hwpx_section(path: &PathBuf) -> String {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();
    let mut entry = archive
        .by_name("Contents/section0.xml")
        .expect("section0.xml present");
    let mut text = String::new();
    entry.read_to_string(&mut text).unwrap();
    text
}

#[test]
fn table_text_wrap_round_trips_to_hwp() {
    for (wrap, code) in [
        ("SQUARE", 0u32),
        ("TIGHT", 0),
        ("THROUGH", 0),
        ("TOP_AND_BOTTOM", 1),
        ("BEHIND_TEXT", 2),
        ("IN_FRONT_OF_TEXT", 3),
    ] {
        let input = tmp(&format!("{wrap}.hwpx"));
        write_hwpx(&input, Some(wrap));
        let output = tmp(&format!("{wrap}.hwp"));
        convert(&input, &output);
        assert_eq!(
            hwp_wrap_code(&output),
            code,
            "bits 21-23 for textWrap={wrap} in .hwp output"
        );
    }
}

#[test]
fn table_text_wrap_round_trips_to_hwpx() {
    for wrap in [
        "SQUARE",
        "TIGHT",
        "THROUGH",
        "TOP_AND_BOTTOM",
        "BEHIND_TEXT",
        "IN_FRONT_OF_TEXT",
    ] {
        let input = tmp(&format!("{wrap}-rt.hwpx"));
        write_hwpx(&input, Some(wrap));
        let output = tmp(&format!("{wrap}-rt-out.hwpx"));
        convert(&input, &output);
        let section = hwpx_section(&output);
        assert!(
            section.contains(&format!(r#"textWrap="{wrap}""#)),
            "HWPX output must keep textWrap={wrap}; section has: {section}"
        );
    }
}

#[test]
fn table_default_wrap_keeps_top_and_bottom() {
    let input = tmp("default.hwpx");
    write_hwpx(&input, Some("TOP_AND_BOTTOM"));
    let output = tmp("default-out.hwpx");
    convert(&input, &output);
    let section = hwpx_section(&output);
    assert!(
        section.contains(r#"textWrap="TOP_AND_BOTTOM""#),
        "default wrap must survive HWPX -> HWPX; section has: {section}"
    );
}
