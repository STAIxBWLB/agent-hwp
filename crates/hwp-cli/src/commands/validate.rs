//! `hwp validate`: structural validation.
//!
//! Checks the mimetype, required entries and XML parsing (body and header) for HWPX, and the
//! reader plus record-structure rules for HWP5. XSD schema validation is out of scope. Any hard
//! error yields a non-zero exit code (consumers judge by the exit code).

use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::terminal_output::{Marker, OutputPolicy};
use serde_json::{Value, json};

use crate::format::{FileFormat, detect};

/// Builds the structural validation result as a JSON object (shared by the CLI and MCP; no
/// `process::exit`).
/// `{file, format, valid, errors, warnings}`.
pub fn validate_json(path: &Path) -> Value {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut format = "unknown";
    let mut package_limits = None;

    match detect(path) {
        Ok(FileFormat::Hwpx) => {
            format = "hwpx";
            package_limits = Some(json!(hwpx::NATIVE_PACKAGE_LIMITS_PROFILE));
            validate_hwpx(path, &mut errors, &mut warnings);
        }
        Ok(FileFormat::Hwp5) => {
            format = "hwp5";
            match hwp5::read_document(path) {
                Ok(r) => {
                    warnings.extend(r.warnings);
                    // #610: the reader accepts a detached CTRL_DATA, Hangul does not. Only a
                    // document the reader accepted is scanned, so protected or damaged files
                    // keep their single read error. A section the scan could not inspect is a
                    // warning, never a silent pass.
                    let scan = hwp5::structure_check::scan_ctrl_data(path);
                    errors.extend(hwp5::structure_check::detached_ctrl_data_errors(&scan));
                    warnings.extend(hwp5::structure_check::unchecked_warnings(&scan));
                    // #660: a paragraph with text but no paragraph end (char 13) reads fine
                    // but Hangul rejects the file as damaged.
                    errors.extend(hwp5::structure_check::unterminated_paragraph_error(
                        &hwp5::structure_check::unterminated_paragraphs(&r.document),
                    ));
                    // #830: captioned HWP5 objects need both the common-header caption bit and
                    // the last caption paragraph flag for Hancom to open them.
                    errors.extend(hwp5::structure_check::caption_flag_errors(&r.document));
                }
                Err(e) => errors.push(format!("파싱 실패: {e}")),
            }
        }
        Err(e) => errors.push(format!("포맷 감지 실패: {e}")),
    }

    json!({
        "file": path.display().to_string(),
        "format": format,
        "valid": errors.is_empty(),
        "errors": errors,
        "warnings": warnings,
        "package_limits": package_limits,
    })
}

pub fn run(path: &Path, json: bool, output: &OutputPolicy) -> anyhow::Result<()> {
    let result = validate_json(path);
    let valid = result["valid"].as_bool().unwrap_or(false);

    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        let lang = output.language();
        let status = if valid { Label::Valid } else { Label::Invalid };
        let facts = [
            (Label::File, path.display().to_string()),
            (
                Label::Format,
                result["format"].as_str().unwrap_or("unknown").to_owned(),
            ),
            (Label::Status, status.text(lang).to_owned()),
        ];
        let findings: Vec<_> = [("errors", Marker::Fail), ("warnings", Marker::Warn)]
            .into_iter()
            .flat_map(|(key, marker)| {
                result[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(move |message| (marker, human_validation_message(message, lang)))
            })
            .collect();
        output.check_report(Label::Validation, &facts, &findings)?;
    }

    if valid {
        Ok(())
    } else {
        std::process::exit(1);
    }
}

/// Localizes the report's diagnostic prefixes. The reader's original reason follows the prefix.
fn human_validation_message(message: &str, lang: Lang) -> String {
    if lang == Lang::Ko {
        return message.to_owned();
    }
    for (korean, english) in [
        ("파싱 실패: ", "Parsing failed: "),
        ("포맷 감지 실패: ", "Format detection failed: "),
        ("패키지/mimetype 오류: ", "Package or mimetype error: "),
        ("엔트리 목록 실패: ", "Could not list package entries: "),
        ("필수 엔트리 누락: ", "Missing required entry: "),
        ("XML 파싱 실패: ", "XML parsing failed: "),
    ] {
        if let Some(reason) = message.strip_prefix(korean) {
            return format!("{english}{reason}");
        }
    }
    match message {
        "본문 섹션(Contents/section*.xml) 없음" => {
            "No body sections (Contents/section*.xml)".to_owned()
        }
        "mimetype이 첫 엔트리가 아님 (패키징 규칙 위반)" => {
            "mimetype is not the first package entry".to_owned()
        }
        _ => message.to_owned(),
    }
}

fn validate_hwpx(path: &Path, errors: &mut Vec<String>, warnings: &mut Vec<String>) {
    let mut pkg = match hwpx::HwpxPackage::open(path) {
        Ok(p) => p,
        Err(e) => {
            errors.push(format!("패키지/mimetype 오류: {e}"));
            return;
        }
    };

    let names: Vec<String> = match pkg.entries() {
        Ok(es) => es.into_iter().map(|e| e.name).collect(),
        Err(e) => {
            errors.push(format!("엔트리 목록 실패: {e}"));
            return;
        }
    };
    for req in [
        "mimetype",
        "version.xml",
        "Contents/header.xml",
        "META-INF/container.xml",
    ] {
        if !names.iter().any(|n| n == req) {
            errors.push(format!("필수 엔트리 누락: {req}"));
        }
    }
    if !names.iter().any(|n| n.starts_with("Contents/section")) {
        errors.push("본문 섹션(Contents/section*.xml) 없음".to_string());
    }
    // Packaging rule: mimetype must be the first entry (an invariant the write path enforces).
    // The reader opens by name, so a wrong order still opens; surface it as a warning only.
    if names.first().map(String::as_str) != Some("mimetype") {
        warnings.push("mimetype이 첫 엔트리가 아님 (패키징 규칙 위반)".to_string());
    }

    // Structural validation does not load BinData into memory, but it streams every
    // non-directory entry to EOF, so CRC/deflate damage in raw-copied entries is caught too.
    match hwpx::read_structure(path) {
        Ok(r) => {
            warnings.extend(r.warnings);
            errors.extend(covered_row_errors(&r.document));
        }
        Err(e) => errors.push(format!("XML 파싱 실패: {e}")),
    }
}

/// #877: Hancom refuses an HWPX table whose `rowCnt` is larger than the number of rows in which a
/// cell starts (a row covered completely by row-spanning cells, or missing). Reports each such
/// table with the repair that works for it: `ahwp convert` for a table it brings to the native
/// form (`covered_rows::projects`), a rebuild at the source for any other grid (no cells, or a cell
/// at or beyond `rowCnt`), which `convert` leaves as it is.
fn covered_row_errors(doc: &hwp_model::Document) -> Vec<String> {
    covered_row_locations(doc, true)
        .into_iter()
        .map(|table| {
            let repair = if table.in_captured_xml {
                "이 표는 원본 XML로 보존된 개체(hp:container 등) 안에 있어 writer가 그 XML을 그대로 복사하므로 변환으로도 고칠 수 없습니다. 그 개체를 만든 원본에서 표를 고쳐 다시 내보내세요"
            } else if table.convertible {
                "`ahwp convert <입력> -o <출력>.hwpx`로 표 전체(셀 안의 중첩 표 포함)를 다시 쓴 뒤 `ahwp validate <출력>.hwpx`로 확인하세요. 다른 명령은 이런 표가 있는 .hwpx를 쓰지 않습니다. 원본 XML로 보존된 개체(hp:container) 안의 표는 변환해도 그대로 남아 ahwp로 고칠 수 없으니, 그 개체를 만든 원본에서 고쳐 다시 내보내세요"
            } else {
                "이 표는 셀이 없거나 rowCnt 밖에서 시작하는 셀이 있어 변환으로도 고칠 수 없습니다. 표를 만든 원본에서 다시 만들어 내보내세요"
            };
            format!(
                "{} (셀이 시작하지 않는 행이 있으면 한글이 파일을 열지 않음). 한글은 이 파일을 열지 못하므로 한글에서 다시 저장할 수 없습니다. {repair}",
                table.korean()
            )
        })
        .collect()
}

/// One table found by [`covered_row_locations`], content-free.
pub(crate) struct CoveredRowTable {
    pub(crate) section: usize,
    pub(crate) paragraph: usize,
    pub(crate) rows: u16,
    pub(crate) owned: usize,
    /// `covered_rows::projects` holds: `ahwp convert` brings this table to the native form.
    pub(crate) convertible: bool,
    /// Inside captured XML the writer copies as is: no repair reaches the table.
    pub(crate) in_captured_xml: bool,
}

impl CoveredRowTable {
    pub(crate) fn korean(&self) -> String {
        format!(
            "구역 {} 문단 {} 표: rowCnt {}이 셀이 시작하는 행 수 {}보다 큽니다",
            self.section, self.paragraph, self.rows, self.owned
        )
    }

    pub(crate) fn english(&self) -> String {
        format!(
            "section {} paragraph {} table: rowCnt {} exceeds the {} rows in which a cell starts",
            self.section, self.paragraph, self.rows, self.owned
        )
    }
}

/// [`covered_row_locations`] as Korean location strings (the output guards' form).
pub(crate) fn covered_row_tables(doc: &hwp_model::Document, include_verbatim: bool) -> Vec<String> {
    covered_row_locations(doc, include_verbatim)
        .iter()
        .filter(|table| include_verbatim || table.convertible)
        .map(CoveredRowTable::korean)
        .collect()
}

/// Every table of `doc` whose `rowCnt` is larger than the number of rows in which a cell starts,
/// walking nested tables, captions and object paragraph lists. `validate` passes
/// `include_verbatim` true. The guards pass false, which skips a Generic whose captured XML the
/// writer copies as is (`hp:container` and the like), and keep only `convertible` tables
/// ([`covered_row_tables`]), so they refuse exactly what `ahwp convert` repairs.
pub(crate) fn covered_row_locations(
    doc: &hwp_model::Document,
    include_verbatim: bool,
) -> Vec<CoveredRowTable> {
    use hwp_model::{Control, Paragraph};

    fn visit(
        paragraphs: &[Paragraph],
        section: usize,
        verbatim: bool,
        inside_raw: bool,
        out: &mut Vec<CoveredRowTable>,
    ) {
        for (index, paragraph) in paragraphs.iter().enumerate() {
            for control in &paragraph.controls {
                match control {
                    Control::Table(table) => {
                        let mut starts = vec![false; usize::from(table.rows)];
                        for cell in &table.cells {
                            if let Some(slot) = starts.get_mut(usize::from(cell.row)) {
                                *slot = true;
                            }
                        }
                        let owned = starts.iter().filter(|&&s| s).count();
                        if owned < usize::from(table.rows) {
                            out.push(CoveredRowTable {
                                section,
                                paragraph: index,
                                rows: table.rows,
                                owned,
                                // Captured XML is copied as is: convert cannot repair it.
                                convertible: !inside_raw
                                    && hwpx::write::covered_rows::projects(table),
                                in_captured_xml: inside_raw,
                            });
                        }
                        if let Some(caption) = &table.caption {
                            visit(&caption.paragraphs, section, verbatim, inside_raw, out);
                        }
                        for cell in &table.cells {
                            visit(&cell.paragraphs, section, verbatim, inside_raw, out);
                        }
                    }
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            visit(&caption.paragraphs, section, verbatim, inside_raw, out);
                        }
                    }
                    Control::Generic(generic) => {
                        let raw = hwpx::write::section::writes_hwpx_raw_xml(generic).is_some();
                        if !verbatim && raw {
                            continue;
                        }
                        let inside_raw = inside_raw || raw;
                        if let Some(caption) = &generic.caption {
                            visit(&caption.paragraphs, section, verbatim, inside_raw, out);
                        }
                        for list in &generic.paragraph_lists {
                            visit(&list.paragraphs, section, verbatim, inside_raw, out);
                        }
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
    }

    let mut out = Vec::new();
    for (section, body) in doc.sections.iter().enumerate() {
        visit(&body.paragraphs, section, include_verbatim, false, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `doc` as raw HWP5 records with paragraph 0's trailing char 13 removed, bypassing
    /// the writer's own repair, so the file carries the #660 b2-marker defect.
    fn write_unterminated_fixture(path: &Path) {
        use std::io::Write as _;
        let document = hwp_convert::from_markdown("MARKER after table\n");
        hwp5::write_document(&document, path, &hwp5::WriteOptions::default()).unwrap();
        let mut container = hwp5::Hwp5Container::open(path).unwrap();
        let compressed = container.file_header().is_compressed();
        let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
        drop(container);
        let mut roots = hwp5::record::scan_stream(&bytes, hwp5::record::ScanMode::Strict)
            .unwrap()
            .roots;
        let para = roots
            .iter_mut()
            .find(|n| n.tag == hwp5::record::tag::PARA_HEADER)
            .unwrap();
        let text = para
            .children
            .iter_mut()
            .find(|n| n.tag == hwp5::record::tag::PARA_TEXT)
            .unwrap();
        assert_eq!(
            text.data[text.data.len() - 2..],
            [13, 0],
            "fixture: text ends in 13"
        );
        text.data.truncate(text.data.len() - 2);
        let nchars = u32::from_le_bytes(para.data[0..4].try_into().unwrap()) - 1;
        para.data[0..4].copy_from_slice(&nchars.to_le_bytes());
        let raw = hwp5::record::RecordNode::serialize_forest(&roots);
        let encoded = if compressed {
            hwp5::codec::compress(&raw)
        } else {
            raw
        };
        let mut cfb = cfb::open_rw(path).unwrap();
        cfb.create_stream("/BodyText/Section0")
            .unwrap()
            .write_all(&encoded)
            .unwrap();
        cfb.flush().unwrap();
    }

    /// #660: a paragraph with text but no paragraph end reads fine but Hangul shows the
    /// damaged/tampered modal, so validate must fail it and say why and how to fix it.
    #[test]
    fn paragraph_without_end_char_is_a_validate_error() {
        let path = std::env::temp_dir().join(format!("hwp660-validate-{}.hwp", std::process::id()));
        write_unterminated_fixture(&path);
        let result = validate_json(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result["valid"], false, "{result}");
        let errors = result["errors"].as_array().unwrap();
        assert!(
            errors.iter().any(|e| {
                let text = e.as_str().unwrap();
                text.contains("문단 끝 문자(13)")
                    && text.contains("구역 0 문단 0")
                    && text.contains("손상 파일")
                    && text.contains(".hwpx")
            }),
            "{result}"
        );
    }

    /// A terminated document (the writer's normal output) stays valid.
    #[test]
    fn terminated_paragraphs_stay_valid() {
        let path = std::env::temp_dir().join(format!("hwp660-valid-{}.hwp", std::process::id()));
        let document = hwp_convert::from_markdown("MARKER after table\n\n| a |\n|---|\n| b |\n");
        hwp5::write_document(&document, &path, &hwp5::WriteOptions::default()).unwrap();
        let result = validate_json(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result["valid"], true, "{result}");
    }

    /// Review of #611: when the CTRL_DATA scan cannot inspect a section (here one that
    /// decompresses past its 64 MiB cap while the reader still accepts the file), `validate`
    /// must say the section was not verified rather than pass it silently.
    #[test]
    fn unchecked_section_is_a_validate_warning_not_a_silent_pass() {
        use std::io::Write as _;
        let path = std::env::temp_dir().join(format!(
            "hwp611-validate-unchecked-{}.hwp",
            std::process::id()
        ));
        let document = hwp_convert::from_markdown("| a |\n|---|\n| b |\n");
        hwp5::write_document(&document, &path, &hwp5::WriteOptions::default()).unwrap();
        let mut container = hwp5::Hwp5Container::open(&path).unwrap();
        let mut body = container.read_record_stream("/BodyText/Section0").unwrap();
        drop(container);
        // Zero padding scans as empty records, so the reader still accepts the section.
        body.resize(
            body.len() + hwp5::structure_check::MAX_SCAN_STREAM_BYTES as usize,
            0,
        );
        let mut cfb = cfb::open_rw(&path).unwrap();
        cfb.create_stream("/BodyText/Section0")
            .unwrap()
            .write_all(&hwp5::codec::compress(&body))
            .unwrap();
        cfb.flush().unwrap();
        drop(cfb);

        let result = validate_json(&path);
        std::fs::remove_file(&path).unwrap();
        let warnings = result["warnings"].as_array().unwrap();
        assert!(
            warnings.iter().any(|warning| {
                let text = warning.as_str().unwrap();
                text.contains("/BodyText/Section0")
                    && text.contains("검증되지")
                    && text.contains("64 MiB")
            }),
            "{result}"
        );
    }
}
