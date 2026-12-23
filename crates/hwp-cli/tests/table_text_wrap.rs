//! #802: a table's `textWrap` must survive HWPX -> .hwp (common-data bits 21-23) and
//! HWPX -> HWPX. Measured on Hancom 12.30.0: bits 21-23 are SQUARE 0, TIGHT 0,
//! THROUGH 0, TOP_AND_BOTTOM 1, BEHIND_TEXT 2, IN_FRONT_OF_TEXT 3. TIGHT and THROUGH
//! share SQUARE's code, so a .hwp round trip keeps only the code, not the name.
//!
//! The default wrap is TOP_AND_BOTTOM: every `hp:tbl` and `hp:equation` in the
//! fixtures carries it, and a placement-free table keeps the 0x082A high half in
//! the .hwp attribute word.

#[path = "common/temp_path.rs"]
mod temp_path;

#[path = "common/paper_template.rs"]
mod paper_template;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use zip::ZipArchive;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("table-text-wrap-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn write_equation_hwpx(path: &Path, text_wrap: Option<&str>) {
    let wrap_attr = text_wrap.map_or(String::new(), |w| format!(r#" textWrap="{w}""#));
    let section = format!(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core"><hp:p id="0" paraPrIDRef="0" styleIDRef="0" pageBreak="0" columnBreak="0" merged="0"><hp:run charPrIDRef="0"><hp:equation id="1" zOrder="0" numberingType="EQUATION"{wrap_attr} textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" lineMode="CHAR" baseUnit="1000" textColor="#000000" baseLine="0" version="Equation Version 60" font="HancomEQN"><hp:sz width="2000" widthRelTo="ABSOLUTE" height="1000" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/><hp:script>x = 1</hp:script></hp:equation></hp:run></hp:p></hs:sec>"##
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

fn write_hwpx(path: &Path, text_wrap: Option<&str>) {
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

fn new_from_markdown(markdown: &Path, output: &Path) {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["new", "--from"])
        .arg(markdown)
        .arg("-o")
        .arg(output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "new failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn first_attr_of(path: &Path, kind: &str) -> u32 {
    let result = hwp5::read_document(path).expect("read .hwp");
    for section in &result.document.sections {
        for paragraph in &section.paragraphs {
            for control in &paragraph.controls {
                let common = match control {
                    hwp_model::Control::Table(table) => {
                        assert_eq!(kind, "table", "first control is not a {kind}");
                        &table.common_data
                    }
                    hwp_model::Control::Generic(generic) if generic.ctrl_id == *b"eqed" => {
                        assert_eq!(kind, "equation", "first control is not a {kind}");
                        &generic.data
                    }
                    _ => continue,
                };
                assert!(common.len() >= 4, "{kind} common data too short");
                return u32::from_le_bytes(common[..4].try_into().unwrap());
            }
        }
    }
    panic!("no {kind} found in .hwp");
}

fn convert(input: &Path, output: &Path) {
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

fn hwp_wrap_code(path: &Path) -> u32 {
    let result = hwp5::read_document(path).expect("read converted .hwp");
    for section in &result.document.sections {
        for paragraph in &section.paragraphs {
            for control in &paragraph.controls {
                if let hwp_model::Control::Table(table) = control {
                    assert!(table.common_data.len() >= 4, "table common_data too short");
                    let attr = u32::from_le_bytes(table.common_data[..4].try_into().unwrap());
                    return (attr >> 21) & 0x7;
                }
            }
        }
    }
    panic!("no table found in converted .hwp");
}

fn hwpx_section(path: &Path) -> String {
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
fn markdown_table_keeps_the_082a_high_half_in_hwp() {
    let markdown = tmp("markdown-table.md");
    std::fs::write(&markdown, "| A | B |\n| --- | --- |\n| 1 | 2 |\n").unwrap();
    let output = tmp("markdown-table.hwp");
    new_from_markdown(&markdown, &output);
    assert_eq!(
        first_attr_of(&output, "table") & 0xFFFF_0000,
        0x082A_0000,
        "placement-free Markdown table must keep the default TOP_AND_BOTTOM high half"
    );
}

#[test]
fn default_equation_keeps_the_082a_high_half_in_hwp() {
    let markdown = tmp("default-equation.md");
    std::fs::write(&markdown, "$$\\frac{a}{b}$$\n").unwrap();
    let output = tmp("default-equation.hwp");
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["new", "--from"])
        .arg(&markdown)
        .args(["--math", "latex", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "new --math latex failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let attr = first_attr_of(&output, "equation");
    assert_eq!(
        (attr >> 21) & 0x7,
        1,
        "default equation must keep wrap TOP_AND_BOTTOM (bits 21-23 = 1)"
    );
    assert_eq!(
        attr & 0x0F00_0000,
        0x0C00_0000,
        "default equation keeps the 0x0C high byte (bit 26 is the equation flag)"
    );
}

#[test]
fn hwpx_equation_top_and_bottom_keeps_code_one_in_hwp() {
    // Only TOP_AND_BOTTOM is measured in the paired fixtures; other wraps stay HWPX-only
    // and refuse publication (hwpx_to_hwp_verify.rs). An inline TOP_AND_BOTTOM equation
    // must keep wrap code 1 in .hwp, not fall to the Square default (#802).
    let input = tmp("equation-top-and-bottom.hwpx");
    write_equation_hwpx(&input, Some("TOP_AND_BOTTOM"));
    let output = tmp("equation-top-and-bottom.hwp");
    convert(&input, &output);
    assert_eq!(
        (first_attr_of(&output, "equation") >> 21) & 0x7,
        1,
        "hp:equation textWrap=TOP_AND_BOTTOM must keep bits 21-23 = 1"
    );
}

#[test]
fn tight_table_to_hwp_reports_text_wrap_unrepresentable() {
    let input = tmp("tight-loss.hwpx");
    write_hwpx(&input, Some("TIGHT"));
    let output = tmp("tight-loss.hwp");
    let report_path = tmp("tight-loss.json");
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["convert"])
        .arg(&input)
        .arg("-o")
        .arg(&output)
        .args(["--loss-report"])
        .arg(&report_path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "convert failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&report_path).unwrap()).unwrap();
    assert!(
        report["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "text_wrap_unrepresentable" && e["count"] == 1),
        "TIGHT table to .hwp must report text_wrap_unrepresentable: {report}"
    );
    assert_eq!(hwp_wrap_code(&output), 0, "TIGHT stores as SQUARE code 0");
}

#[test]
fn hwp5_code_table_to_hwpx_reports_text_wrap_unrepresentable() {
    let mut doc = hwp_convert::from_markdown("| A |\n| --- |\n| 1 |\n");
    for paragraph in &mut doc.sections[0].paragraphs {
        for control in &mut paragraph.controls {
            if let hwp_model::Control::Table(table) = control {
                table.placement = Some(hwp_model::GsoPlacement {
                    text_wrap: hwp_model::TextWrap::Hwp5Code(5),
                    ..Default::default()
                });
            }
        }
    }
    let output = tmp("hwp5-code-table.hwpx");
    let report = hwpx::write_document_with_report(&doc, &output).unwrap();
    assert_eq!(
        report
            .preservation
            .events
            .iter()
            .filter(|e| e.code == hwp_model::PreservationCode::TextWrapUnrepresentable)
            .map(|e| e.count)
            .sum::<usize>(),
        1,
        "Hwp5Code table to HWPX must report text_wrap_unrepresentable"
    );
}

/// A paper-build table's own `hp:tbl` start tag (the first one, as the manuscript below
/// generates exactly one).
fn first_table_head(path: &Path) -> String {
    let section = hwpx_section(path);
    let start = section.find("<hp:tbl").expect("no <hp:tbl> in paper build");
    let end = section[start..].find('>').unwrap() + start;
    section[start..=end].to_string()
}

/// The two-column variant: header, separator and one data row. With `single_column` the
// template's cold control is rewritten to one column, so the column width equals the full
// body width and an imported table fits without narrowing.
fn paper_build_wrap_two(prefix: &str, header: &str, single_column: bool) -> PathBuf {
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, true, move |document| {
            if single_column {
                for paragraph in document.sections.iter_mut().flat_map(|s| &mut s.paragraphs) {
                    for control in &mut paragraph.controls {
                        if let hwp_model::Control::Generic(generic) = control
                            && &generic.ctrl_id == b"cold"
                            && let Some(column_def) = &mut generic.column_def
                        {
                            column_def.count = 1;
                        }
                    }
                }
            }
        });
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        format!(
            "---\ntitle: Wrap\nauthors:\n  - name: Test Author\n---\n\n# Methods {{#sec:methods}}\n\nA citation [@alpha].\n\n![Mapped figure](figure.png){{#fig:one}}\n\n{header}\n| --- | --- |\n| A | 1 |\nTable: Mapped table {{#tbl:one}}\n\n$$x = 1$$ {{#eq:one}}\n"
        ),
    )
    .unwrap();
    let bibliography = assets.join("refs.bib");
    std::fs::write(
        &bibliography,
        "@article{alpha, author={Smith, Alice}, title={Alpha}, journal={Example Journal}, year={2024}}",
    )
    .unwrap();
    let output = tmp(&format!("{prefix}-paper.hwpx"));
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&manuscript)
        .arg("--bib")
        .arg(&bibliography)
        .args(["--math", "latex", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "paper build failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    output
}

fn paper_build_wrap(prefix: &str, header: &str) -> PathBuf {
    let (template, map) =
        paper_template::paper_build_reference_template(prefix, 1, false, true, |_| {});
    let assets = temp_path::TempPath::new(prefix, "assets");
    std::fs::create_dir(&*assets).unwrap();
    image::RgbaImage::from_pixel(1, 1, image::Rgba([240, 30, 30, 255]))
        .save(assets.join("figure.png"))
        .unwrap();
    let manuscript = assets.join("manuscript.md");
    std::fs::write(
        &manuscript,
        format!(
            "---\ntitle: Wrap\nauthors:\n  - name: Test Author\n---\n\n# Methods {{#sec:methods}}\n\nA citation [@alpha].\n\n![Mapped figure](figure.png){{#fig:one}}\n\n{header}\n| --- | --- | --- | --- | --- |\n| A | 1 | 2 | 3 | 4 |\nTable: Mapped table {{#tbl:one}}\n\n$$x = 1$$ {{#eq:one}}\n"
        ),
    )
    .unwrap();
    let bibliography = assets.join("refs.bib");
    std::fs::write(
        &bibliography,
        "@article{alpha, author={Smith, Alice}, title={Alpha}, journal={Example Journal}, year={2024}}",
    )
    .unwrap();
    let output = tmp(&format!("{prefix}-paper.hwpx"));
    let run = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(["paper", "build", "--template"])
        .arg(&*template)
        .arg("--map")
        .arg(&*map)
        .arg("--from")
        .arg(&manuscript)
        .arg("--bib")
        .arg(&bibliography)
        .args(["--math", "latex", "-o"])
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "paper build failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    output
}

#[test]
fn paper_build_hwpx_keeps_top_and_bottom_on_narrowed_generated_table() {
    // The reference template has two equal columns with a 2268 gap, so the column width is
    // (42520 - 2268) / 2 = 20126. Markdown import always sizes a table to the full body
    // width (42520, see from_markdown::table_paragraph), so every paper-build table is
    // narrowed to the column. fit_generated_table therefore takes the narrowed branch and
    // writes its own placement; the assertions read that table's own tags.
    let output = paper_build_wrap("wrap-narrow", "| A | B | C | TWENTY_CHARACTERS_XX | MW |");
    let head = first_table_head(&output);
    assert!(
        head.contains(r#"textWrap="TOP_AND_BOTTOM""#),
        "narrowed generated table must carry TOP_AND_BOTTOM; head: {head}"
    );
    assert!(
        head.contains(r#"colCnt="5""#),
        "the five-column fixture is the narrowed table; head: {head}"
    );
    let section = hwpx_section(&output);
    let tail = &section[section.find("<hp:tbl").unwrap()..];
    let pos_start = tail.find("<hp:pos").unwrap();
    let pos_head = &tail[pos_start..pos_start + tail[pos_start..].find('>').unwrap()];
    assert!(
        pos_head.contains(r#"treatAsChar="1""#),
        "narrowed generated table is inline; pos: {pos_head}"
    );
    let sz_start = tail.find("<hp:sz").unwrap();
    let sz_head = &tail[sz_start..sz_start + tail[sz_start..].find('>').unwrap()];
    let written_width: i64 = sz_head
        .split_once(r#"width=""#)
        .and_then(|(_, rest)| rest.split_once('"'))
        .and_then(|(value, _)| value.parse().ok())
        .expect("hp:sz width");
    assert!(
        written_width < 42520,
        "the table was really narrowed below the 42520 generated width; sz: {sz_head}"
    );
    assert_eq!(
        written_width, 20126,
        "narrowed table takes the 20126 column width; sz: {sz_head}"
    );
    let om_start = tail.find("<hp:outMargin").unwrap();
    let om_head = &tail[om_start..om_start + tail[om_start..].find('>').unwrap()];
    assert!(
        om_head.contains(r#"left="0" right="0""#),
        "narrowed table zeroes the left and right outer margins; outMargin: {om_head}"
    );
}

#[test]
fn paper_build_hwpx_keeps_top_and_bottom_on_unnarrowed_generated_table() {
    // The control: a one-column template makes the column width the full body width
    // (42520), which equals the table's import width, so fit_table_to_width does not
    // narrow and fit_generated_table returns before adding a placement; the writer
    // synthesizes the wrap. Its own start tag must still carry TOP_AND_BOTTOM, with
    // the synthesized 283 outer margins rather than the narrowed branch's zeroing.
    let output = paper_build_wrap_two("wrap-fit", "| Item | Value |", true);
    let head = first_table_head(&output);
    assert!(
        head.contains(r#"textWrap="TOP_AND_BOTTOM""#),
        "unnarrowed generated table must keep TOP_AND_BOTTOM; head: {head}"
    );
    assert!(
        head.contains(r#"colCnt="2""#),
        "the two-column fixture is the unnarrowed table; head: {head}"
    );
    let section = hwpx_section(&output);
    let tail = &section[section.find("<hp:tbl").unwrap()..];
    let om_start = tail.find("<hp:outMargin").unwrap();
    let om_head = &tail[om_start..om_start + tail[om_start..].find('>').unwrap()];
    assert!(
        om_head.contains(r#"left="283" right="283""#),
        "unnarrowed table keeps the writer's 283 outer margins, not the narrowed zeroing; outMargin: {om_head}"
    );
}

fn run_ok(args: &[&std::ffi::OsStr]) {
    let result = Command::new(env!("CARGO_BIN_EXE_ahwp"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "ahwp {:?} failed: {}",
        args,
        String::from_utf8_lossy(&result.stderr)
    );
}

fn all_tables_hwpx_have_top_and_bottom(path: &Path) {
    let section = hwpx_section(path);
    let tbls: Vec<&str> = section.split("<hp:tbl").skip(1).collect();
    assert!(!tbls.is_empty(), "no <hp:tbl> in {section}");
    for tbl in tbls {
        let head = &tbl[..tbl.find('>').unwrap()];
        assert!(
            head.contains(r#"textWrap="TOP_AND_BOTTOM""#),
            "generated table must keep TOP_AND_BOTTOM; head: {head}"
        );
    }
}

fn all_tables_hwp_wrap_code_is_one(path: &Path) {
    let result = hwp5::read_document(path).expect("read generated .hwp");
    let mut count = 0;
    for section in &result.document.sections {
        for paragraph in &section.paragraphs {
            for control in &paragraph.controls {
                if let hwp_model::Control::Table(table) = control {
                    count += 1;
                    assert!(table.common_data.len() >= 4);
                    let attr = u32::from_le_bytes(table.common_data[..4].try_into().unwrap());
                    assert_eq!(
                        (attr >> 21) & 0x7,
                        1,
                        "generated table must keep wrap code 1"
                    );
                }
            }
        }
    }
    assert!(count > 0, "no tables in generated .hwp");
}

#[test]
fn generated_report_tables_keep_top_and_bottom_in_both_containers() {
    let mut md = String::from("# 보고서\n\n");
    for (c, roman) in ["Ⅰ", "Ⅱ"].iter().enumerate() {
        md.push_str(&format!("## {roman}. 장 {}\n\n", c + 1));
        for s in 1..=3 {
            md.push_str(&format!("### {s}. 절 {}-{s}\n\n", c + 1));
            md.push_str("본문 문단입니다.\n\n");
        }
    }
    let src = tmp("generated-report.md");
    std::fs::write(&src, md).unwrap();
    for flag in ["--toc", "--section-strips"] {
        for ext in ["hwpx", "hwp"] {
            let out = tmp(&format!("generated-{flag}.{ext}"));
            run_ok(&[
                "new".as_ref(),
                "-o".as_ref(),
                out.as_os_str(),
                "--from".as_ref(),
                src.as_os_str(),
                "--preset".as_ref(),
                "report".as_ref(),
                std::ffi::OsStr::new(flag),
            ]);
            if ext == "hwpx" {
                all_tables_hwpx_have_top_and_bottom(&out);
            } else {
                all_tables_hwp_wrap_code_is_one(&out);
            }
        }
    }
}

#[test]
fn compose_table_keeps_top_and_bottom_in_both_containers() {
    let spec = serde_json::json!({
        "version": "1.0",
        "sections": [{"blocks": [
            {"type": "table", "columns": [{"width_mm": 40}, {"width_mm": 40}],
             "rows": [{"cells": [{"blocks": [{"type": "paragraph", "runs": [{"type": "text", "text": "A"}]}]}, {"blocks": []}]}]}
        ]}]
    });
    let spec_path = tmp("compose-table.json");
    std::fs::write(&spec_path, spec.to_string()).unwrap();
    for ext in ["hwpx", "hwp"] {
        let out = tmp(&format!("compose-table.{ext}"));
        run_ok(&[
            "compose".as_ref(),
            spec_path.as_os_str(),
            "-o".as_ref(),
            out.as_os_str(),
        ]);
        if ext == "hwpx" {
            all_tables_hwpx_have_top_and_bottom(&out);
        } else {
            all_tables_hwp_wrap_code_is_one(&out);
        }
    }
}

#[test]
fn legacy_json_without_text_wrap_writes_top_and_bottom() {
    let input = tmp("legacy.hwpx");
    write_hwpx(&input, Some("TOP_AND_BOTTOM"));
    let json_path = tmp("legacy.json");
    convert(&input, &json_path);
    let mut ir: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
    let mut stripped = false;
    for paragraph in ir["sections"][0]["paragraphs"].as_array_mut().unwrap() {
        for control in paragraph["controls"].as_array_mut().unwrap() {
            if let Some(table) = control
                .get_mut("Table")
                .and_then(|t| t.get_mut("placement"))
                .and_then(|p| p.as_object_mut())
            {
                stripped |= table.remove("text_wrap").is_some();
            }
        }
    }
    assert!(stripped, "TOP_AND_BOTTOM table JSON must carry text_wrap");
    std::fs::write(&json_path, ir.to_string()).unwrap();
    let output = tmp("legacy-out.hwp");
    run_ok(&[
        "new".as_ref(),
        "--from".as_ref(),
        json_path.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
    ]);
    assert_eq!(
        hwp_wrap_code(&output),
        1,
        "legacy JSON without text_wrap must write as TOP_AND_BOTTOM"
    );
    let hwpx_out = tmp("legacy-out.hwpx");
    run_ok(&[
        "new".as_ref(),
        "--from".as_ref(),
        json_path.as_os_str(),
        "-o".as_ref(),
        hwpx_out.as_os_str(),
    ]);
    assert!(
        hwpx_section(&hwpx_out).contains(r#"textWrap="TOP_AND_BOTTOM""#),
        "legacy JSON must write TOP_AND_BOTTOM to HWPX"
    );
}

/// SQUARE table HWPX -> JSON -> HWPX/HWP keeps SQUARE (#802): a table placement always
/// writes `text_wrap`, so the JSON round trip does not read it back as the table default.
#[test]
fn square_table_json_round_trip_keeps_square() {
    let input = tmp("square-json.hwpx");
    write_hwpx(&input, Some("SQUARE"));
    let json_path = tmp("square.json");
    convert(&input, &json_path);
    let ir: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
    assert!(
        ir["sections"][0]["paragraphs"][0]["controls"][0]["Table"]["placement"]["text_wrap"]
            == "Square",
        "a SQUARE table placement must carry text_wrap in JSON IR: {ir}"
    );
    for ext in ["hwpx", "hwp"] {
        let output = tmp(&format!("square-json-out.{ext}"));
        run_ok(&[
            "new".as_ref(),
            "--from".as_ref(),
            json_path.as_os_str(),
            "-o".as_ref(),
            output.as_os_str(),
        ]);
        if ext == "hwpx" {
            assert!(
                hwpx_section(&output).contains(r#"textWrap="SQUARE""#),
                "SQUARE table JSON round trip must write SQUARE to HWPX"
            );
        } else {
            assert_eq!(
                hwp_wrap_code(&output),
                0,
                "SQUARE table JSON round trip must write wrap code 0"
            );
        }
    }
}

/// A SQUARE table read from .hwp JSON -> .hwp keeps wrap code 0 (#802).
#[test]
fn square_table_hwp_json_round_trip_keeps_square() {
    let input = tmp("square-hwp.hwpx");
    write_hwpx(&input, Some("SQUARE"));
    let hwp_path = tmp("square-hwp.hwp");
    convert(&input, &hwp_path);
    let json_path = tmp("square-hwp.json");
    convert(&hwp_path, &json_path);
    let output = tmp("square-hwp-out.hwp");
    run_ok(&[
        "new".as_ref(),
        "--from".as_ref(),
        json_path.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
    ]);
    assert_eq!(
        hwp_wrap_code(&output),
        0,
        "SQUARE table .hwp JSON round trip must keep wrap code 0"
    );
}

/// Legacy JSON IR exported by 2.8.0 omitted `text_wrap` from an equation placement written
/// for a TOP_AND_BOTTOM equation, so `ahwp new --from` to .hwp must still write wrap code 1
/// (#802).
#[test]
fn legacy_json_equation_without_text_wrap_writes_top_and_bottom() {
    let input = tmp("legacy-equation.hwpx");
    write_equation_hwpx(&input, Some("TOP_AND_BOTTOM"));
    let json_path = tmp("legacy-equation.json");
    convert(&input, &json_path);
    let mut ir: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json_path).unwrap()).unwrap();
    let mut stripped = false;
    for paragraph in ir["sections"][0]["paragraphs"].as_array_mut().unwrap() {
        for control in paragraph["controls"].as_array_mut().unwrap() {
            if let Some(equation) = control
                .get_mut("Generic")
                .and_then(|g| g.get_mut("equation"))
                .and_then(|e| e.get_mut("placement"))
                .and_then(|p| p.as_object_mut())
            {
                stripped |= equation.remove("text_wrap").is_some();
            }
        }
    }
    assert!(
        stripped,
        "TOP_AND_BOTTOM equation JSON must carry text_wrap"
    );
    std::fs::write(&json_path, ir.to_string()).unwrap();
    let output = tmp("legacy-equation-out.hwp");
    run_ok(&[
        "new".as_ref(),
        "--from".as_ref(),
        json_path.as_os_str(),
        "-o".as_ref(),
        output.as_os_str(),
    ]);
    assert_eq!(
        (first_attr_of(&output, "equation") >> 21) & 0x7,
        1,
        "legacy JSON without text_wrap must write the equation as TOP_AND_BOTTOM"
    );
}

/// A raw `Hwp5Code` above 7 in a table placement is not a code any reader produces, so
/// writing it to .hwp must report `text_wrap_unrepresentable` instead of masking it into a
/// different code (#802). Code 7 stays representable.
#[test]
fn raw_hwp5_code_above_7_table_to_hwp_reports_text_wrap_unrepresentable() {
    for (code, reported) in [(7u8, false), (8, true)] {
        let mut doc = hwp_convert::from_markdown("| A |\n| --- |\n| 1 |\n");
        for paragraph in &mut doc.sections[0].paragraphs {
            for control in &mut paragraph.controls {
                if let hwp_model::Control::Table(table) = control {
                    table.placement = Some(hwp_model::GsoPlacement {
                        text_wrap: hwp_model::TextWrap::Hwp5Code(code),
                        ..Default::default()
                    });
                }
            }
        }
        let output = tmp(&format!("raw-code-{code}.hwp"));
        let report =
            hwp5::write_document_with_report(&doc, &output, &hwp5::WriteOptions::default())
                .unwrap();
        let unrepresentable = report
            .preservation
            .events
            .iter()
            .filter(|e| e.code == hwp_model::PreservationCode::TextWrapUnrepresentable)
            .map(|e| e.count)
            .sum::<usize>();
        assert_eq!(
            unrepresentable,
            usize::from(reported),
            "Hwp5Code({code}) to .hwp must {}report text_wrap_unrepresentable",
            if reported { "" } else { "not " }
        );
        if reported {
            assert_eq!(
                hwp_wrap_code(&output),
                0,
                "Hwp5Code(8) must not mask into a named code"
            );
        } else {
            assert_eq!(hwp_wrap_code(&output), 7, "Hwp5Code(7) keeps its code");
        }
    }
}

/// A table carrying nonempty `common_data` (HWP5 origin) whose placement wrap was edited
/// after the read: the writer must patch bits 21-23 of the stored attr instead of writing
/// the stale common_data verbatim. An unedited table keeps its bytes; a TIGHT wrap in
/// this branch reports `text_wrap_unrepresentable` like the synthesized branch (#802).
#[test]
fn changed_wrap_on_common_data_table_patches_attr_bits() {
    for (wrap, code, reported) in [
        (hwp_model::TextWrap::BehindText, 2u32, false),
        (hwp_model::TextWrap::Tight, 0u32, true),
    ] {
        let input = tmp("stale-wrap.hwpx");
        write_hwpx(&input, Some("TOP_AND_BOTTOM"));
        let hwp_path = tmp("stale-wrap.hwp");
        convert(&input, &hwp_path);
        let mut doc = hwp5::read_document(&hwp_path).unwrap().document;
        let mut seeded = false;
        for paragraph in &mut doc.sections[0].paragraphs {
            for control in &mut paragraph.controls {
                if let hwp_model::Control::Table(table) = control {
                    assert!(
                        !table.common_data.is_empty(),
                        "seeded table must carry nonempty common_data"
                    );
                    let attr = u32::from_le_bytes(table.common_data[..4].try_into().unwrap());
                    assert_eq!(
                        (attr >> 21) & 0x7,
                        1,
                        "seeded common_data carries the stale TOP_AND_BOTTOM bits"
                    );
                    table.placement = Some(hwp_model::GsoPlacement {
                        text_wrap: wrap.clone(),
                        ..hwp_model::GsoPlacement::default()
                    });
                    seeded = true;
                }
            }
        }
        assert!(seeded, "seeded table not found");
        let output = tmp("stale-wrap-out.hwp");
        let report =
            hwp5::write_document_with_report(&doc, &output, &hwp5::WriteOptions::default())
                .unwrap();
        assert_eq!(
            hwp_wrap_code(&output),
            code,
            "edited wrap {wrap:?} must patch bits 21-23 of the stored common_data"
        );
        let unrepresentable = report
            .preservation
            .events
            .iter()
            .filter(|e| e.code == hwp_model::PreservationCode::TextWrapUnrepresentable)
            .map(|e| e.count)
            .sum::<usize>();
        assert_eq!(
            unrepresentable,
            usize::from(reported),
            "wrap {wrap:?} on a common_data table must {}report text_wrap_unrepresentable",
            if reported { "" } else { "not " }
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
