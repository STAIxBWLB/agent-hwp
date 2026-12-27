//! `hwp validate`: structural validation.
//!
//! Checks the mimetype, required entries and XML parsing (body and header) for HWPX, and the
//! reader plus record-structure rules for HWP5. XSD schema validation is out of scope. Any hard
//! error yields a non-zero exit code (consumers judge by the exit code).

use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel as Label};
use hwp_cli::terminal_output::{Marker, OutputPolicy};
use serde_json::{Value, json};

use crate::commands::covered_row_repair::{
    Language, RepairFacts, RepairOperation, covered_row_repair,
};
use crate::format::{FileFormat, detect};

/// Builds the structural validation result as a JSON object (shared by the CLI and MCP; no
/// `process::exit`).
/// `{file, format, valid, errors, warnings}`.
pub fn validate_json(path: &Path) -> Value {
    validate_json_with(path, false)
}

/// [`validate_json`] plus the #877 covered-row finding: the `ahwp validate` command and MCP
/// `hwp_validate`. The commands that validate a file before publishing it (`fill`, `template`,
/// `paper build`, `paper anonymize`) keep [`validate_json`]. They need no second finding (#904):
/// the input guard refuses a covered row in an existing document, `paper build` brings one from a
/// manuscript to the native form, and the staged-output check refuses any that is left.
/// `corpus` keeps it too, and does not count covered rows.
pub(crate) fn validate_report(path: &Path) -> Value {
    validate_json_with(path, true)
}

fn validate_json_with(path: &Path, covered_rows: bool) -> Value {
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut format = "unknown";
    let mut package_limits = None;

    match detect(path) {
        Ok(FileFormat::Hwpx) => {
            format = "hwpx";
            package_limits = Some(json!(hwpx::NATIVE_PACKAGE_LIMITS_PROFILE));
            validate_hwpx(path, &mut errors, &mut warnings, covered_rows);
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
                    // #913: Hancom refuses a cell whose row span ends past the last row, and
                    // drops a cell that starts past it.
                    errors.extend(hwp5::structure_check::cell_row_errors(&r.document));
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
    let result = validate_report(path);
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

fn validate_hwpx(
    path: &Path,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
    covered_rows: bool,
) {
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
            if covered_rows {
                errors.extend(covered_row_errors(&r.document, path));
                warnings.extend(long_row_span_warnings(&r.document));
            }
        }
        Err(e) => errors.push(format!("XML 파싱 실패: {e}")),
    }
}

/// #913: Hancom opens an HWPX table with a cell whose `rowSpan` reaches past `rowCnt`, and refuses
/// the `.hwp` of the same table, so this is a warning here and an error for `.hwp`. The `.hwp`
/// writer cuts the span. A cell that starts past the last row is not named here.
fn long_row_span_warnings(doc: &hwp_model::Document) -> Vec<String> {
    hwp5::structure_check::cells_outside_rows(doc)
        .iter()
        .filter(|cell| !cell.is_stray())
        .map(|cell| {
            format!(
                "{} (한글은 이 .hwpx 파일을 엽니다. ahwp는 .hwp로 저장할 때 병합을 마지막 행까지로 줄입니다)",
                cell.korean()
            )
        })
        .collect()
}

/// #877: Hancom refuses an HWPX table whose `rowCnt` is larger than the number of rows in which a
/// cell starts (a row covered completely by row-spanning cells, or missing). Reports each such
/// table with the repair that works for it: `ahwp convert` for a table it brings to the native
/// form (`covered_rows::projects`); for such a table holding a formula field, which `convert`
/// refuses, the `.hwp` route; a rebuild at the source for a table inside captured XML (the writer
/// copies that XML as is) and for any other grid (no cells, or a cell at or beyond `rowCnt`), which
/// `convert` leaves as it is. The wording of all of them is in `covered_row_repair`. `convert` refuses the whole document when any table
/// it would change holds a formula (`hwpx::check_covered_row_formulas`, the check `convert` runs),
/// so in that document no table gets the direct convert repair: each is pointed at the formula
/// table and the `.hwp` route, which repairs every table at once.
fn covered_row_errors(doc: &hwp_model::Document, path: &Path) -> Vec<String> {
    let locations = covered_row_locations(doc);
    if locations.is_empty() {
        return Vec::new();
    }
    let facts = RepairFacts::new(doc, path, RepairOperation::Validate);
    let route = covered_row_repair(&facts).render(Language::Korean);
    let unconvertible = |captured_xml| {
        covered_row_repair(&RepairFacts {
            operation: RepairOperation::ValidateUnconvertible { captured_xml },
            ..facts
        })
        .render(Language::Korean)
    };
    let blocker = locations
        .iter()
        .find(|table| table.formula)
        .map(CoveredRowTable::place);
    locations
        .into_iter()
        .map(|table| {
            let repair = if table.in_captured_xml {
                unconvertible(true)
            } else if table.formula {
                route.clone()
            } else if table.convertible
                && let Some(place) = &blocker
            {
                format!("변환은 {place}에 계산식 필드가 있어 이 문서 전체를 거부합니다. {route}")
            } else if table.convertible {
                route.clone()
            } else {
                unconvertible(false)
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
    /// The body paragraph that owns the table, directly or through cells, captions and objects.
    pub(crate) paragraph: usize,
    /// Content-free path from that body paragraph to a nested table; empty for a body table.
    pub(crate) path: String,
    /// The table's place among the objects of its own paragraph, from 0, as in `path`.
    pub(crate) object: usize,
    pub(crate) rows: u16,
    pub(crate) owned: usize,
    /// `covered_rows::projects` holds: `ahwp convert` brings this table to the native form.
    pub(crate) convertible: bool,
    /// Convert would bring it to the native form but refuses: a cell holds a formula field
    /// (`covered_rows::holds_formula`), whose row addresses renumbering would break.
    pub(crate) formula: bool,
    /// Inside captured XML the writer copies as is: no repair reaches the table.
    pub(crate) in_captured_xml: bool,
}

impl CoveredRowTable {
    /// Where the table is, in Korean, without what is wrong with it.
    pub(crate) fn place(&self) -> String {
        format!(
            "구역 {} 문단 {}{} > 개체 {} 표",
            self.section, self.paragraph, self.path, self.object
        )
    }

    pub(crate) fn korean(&self) -> String {
        format!(
            "{}: rowCnt {}이 셀이 시작하는 행 수 {}보다 큽니다",
            self.place(),
            self.rows,
            self.owned
        )
    }

    /// The location in English, for diagnostics that are English (template reports). The nested
    /// path stays in its Korean form, as `korean` writes it.
    pub(crate) fn english(&self) -> String {
        format!(
            "section {} paragraph {}{} > object {} table: rowCnt {} exceeds the {} rows in which a cell starts",
            self.section, self.paragraph, self.path, self.object, self.rows, self.owned
        )
    }
}

/// #904: the [`covered_row_locations`] tables the output guards act on, as Korean locations:
/// those `covered_rows::projects` accepts outside captured XML (`convertible`), so a guard refuses
/// exactly what `ahwp convert` brings to the native form, or what it refuses for a formula field.
pub(crate) fn covered_row_tables(doc: &hwp_model::Document) -> Vec<String> {
    covered_row_locations(doc)
        .iter()
        .filter(|table| table.convertible)
        .map(CoveredRowTable::korean)
        .collect()
}

/// Every table of `doc` whose `rowCnt` is larger than the number of rows in which a cell starts,
/// walking nested tables, captions and object paragraph lists, captured XML included. Each table
/// is located by its owning body paragraph and a content-free path below it.
pub(crate) fn covered_row_locations(doc: &hwp_model::Document) -> Vec<CoveredRowTable> {
    use hwp_model::{Control, Paragraph};

    struct Walk<'o> {
        section: usize,
        out: &'o mut Vec<CoveredRowTable>,
    }

    fn visit(
        paragraphs: &[Paragraph],
        walk: &mut Walk<'_>,
        host: Option<usize>,
        path: &str,
        inside_raw: bool,
    ) {
        for (index, paragraph) in paragraphs.iter().enumerate() {
            let body = host.unwrap_or(index);
            let here = if host.is_some() {
                format!("{path} 문단 {index}")
            } else {
                String::new()
            };
            for (ordinal, control) in paragraph.controls.iter().enumerate() {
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
                            walk.out.push(CoveredRowTable {
                                section: walk.section,
                                paragraph: body,
                                path: here.clone(),
                                object: ordinal,
                                rows: table.rows,
                                owned,
                                // Captured XML is copied as is: convert cannot repair it.
                                convertible: !inside_raw
                                    && hwpx::write::covered_rows::projects(table),
                                formula: !inside_raw
                                    && hwpx::write::covered_rows::projects(table)
                                    && hwpx::write::covered_rows::holds_formula(table),
                                in_captured_xml: inside_raw,
                            });
                        }
                        if let Some(caption) = &table.caption {
                            let below = format!("{here} > 개체 {ordinal} 캡션");
                            visit(&caption.paragraphs, walk, Some(body), &below, inside_raw);
                        }
                        for cell in &table.cells {
                            let below = format!(
                                "{here} > 개체 {ordinal} 셀(행 {}, 열 {})",
                                cell.row, cell.col
                            );
                            visit(&cell.paragraphs, walk, Some(body), &below, inside_raw);
                        }
                    }
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            let below = format!("{here} > 개체 {ordinal} 캡션");
                            visit(&caption.paragraphs, walk, Some(body), &below, inside_raw);
                        }
                    }
                    Control::Generic(generic) => {
                        let inside_raw = inside_raw
                            || hwpx::write::section::writes_hwpx_raw_xml(generic).is_some();
                        if let Some(caption) = &generic.caption {
                            let below = format!("{here} > 개체 {ordinal} 캡션");
                            visit(&caption.paragraphs, walk, Some(body), &below, inside_raw);
                        }
                        for (list_index, list) in generic.paragraph_lists.iter().enumerate() {
                            let below = format!("{here} > 개체 {ordinal} 목록 {list_index}");
                            visit(&list.paragraphs, walk, Some(body), &below, inside_raw);
                        }
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
    }

    let mut out = Vec::new();
    for (section, body) in doc.sections.iter().enumerate() {
        let mut walk = Walk {
            section,
            out: &mut out,
        };
        visit(&body.paragraphs, &mut walk, None, "", false);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #904: two tables in one paragraph are told apart by their place among its objects.
    #[test]
    fn sibling_covered_row_tables_get_different_locations() {
        let mut doc = hwp_convert::from_markdown("Body.\n\n| A |\n|---|\n| b |\n");
        let controls = doc.sections[0]
            .paragraphs
            .iter_mut()
            .map(|para| &mut para.controls)
            .find(|controls| {
                controls
                    .iter()
                    .any(|control| matches!(control, hwp_model::Control::Table(_)))
            })
            .expect("a table");
        let mut table = controls.last().unwrap().clone();
        if let hwp_model::Control::Table(table) = &mut table {
            table.rows += 1;
        }
        let first = controls.len() - 1;
        controls[first] = table.clone();
        controls.push(table);
        let tables = covered_row_locations(&doc);
        assert_eq!(tables.len(), 2);
        for (ordinal, table) in (first..).zip(&tables) {
            let (korean, english) = (table.korean(), table.english());
            assert!(
                korean.contains(&format!(" > 개체 {ordinal} 표: ")),
                "{korean}"
            );
            assert!(
                english.contains(&format!(" > object {ordinal} table: ")),
                "{english}"
            );
        }
    }

    /// Writes `doc` as raw HWP5 records with paragraph 0's trailing char 13 removed, bypassing
    /// the writer's own repair, so the file carries the #660 b2-marker defect.
    fn write_unterminated_fixture(path: &Path) {
        let document = hwp_convert::from_markdown("MARKER after table\n");
        hwp5::write_document(&document, path, &hwp5::WriteOptions::default()).unwrap();
        patch_section0(path, |roots| {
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
        });
    }

    /// Edits the records of the first section in place, bypassing the writer's own repairs.
    fn patch_section0(path: &Path, edit: impl FnOnce(&mut Vec<hwp5::record::RecordNode>)) {
        use std::io::Write as _;
        let mut container = hwp5::Hwp5Container::open(path).unwrap();
        let compressed = container.file_header().is_compressed();
        let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
        drop(container);
        let mut roots = hwp5::record::scan_stream(&bytes, hwp5::record::ScanMode::Strict)
            .unwrap()
            .roots;
        edit(&mut roots);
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

    /// #913: Hangul refuses a `.hwp` whose cell spans past the last row. `validate` fails it, and
    /// an edit elsewhere in the document repairs the table it copies from the source.
    #[test]
    fn row_span_past_the_last_row_is_a_validate_error_in_hwp() {
        fn last_cell(nodes: &mut [hwp5::record::RecordNode]) -> Option<&mut Vec<u8>> {
            nodes.iter_mut().rev().find_map(|node| {
                if node.tag == hwp5::record::tag::LIST_HEADER {
                    Some(&mut node.data)
                } else {
                    last_cell(&mut node.children)
                }
            })
        }
        let dir = std::env::temp_dir();
        let path = dir.join(format!("hwp913-overlong-{}.hwp", std::process::id()));
        let edited_path = dir.join(format!("hwp913-edited-{}.hwp", std::process::id()));
        let options = hwp5::WriteOptions::default();
        let document = hwp_convert::from_markdown("Body.\n\n| A |\n|---|\n| b |\n");
        hwp5::write_document(&document, &path, &options).unwrap();
        patch_section0(&path, |roots| {
            let cell = last_cell(roots).expect("a cell");
            assert_eq!(cell[10..16], [1, 0, 1, 0, 1, 0], "fixture: row 1, spans 1");
            cell[14] = 3;
        });
        let result = validate_json(&path);
        let original = hwp5::read_document(&path).unwrap().document;
        let mut edited = original.clone();
        edited.sections[0].paragraphs[0].para_shape.0 += 1;
        hwp5::rewrite_document_with_report(&path, &original, &edited, &edited_path, &options)
            .unwrap();
        let repaired = validate_json(&edited_path);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&edited_path).unwrap();
        assert_eq!(result["valid"], false, "{result}");
        assert!(result["errors"].to_string().contains("행 병합"), "{result}");
        assert_eq!(repaired["valid"], true, "{repaired}");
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
