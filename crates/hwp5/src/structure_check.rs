//! Record-tree structure rules the IR reader tolerates but Hangul rejects.
//!
//! Genuine Hangul-saved streams write a control's CTRL_DATA as the first child of its
//! CTRL_HEADER (observed in the #610 genuine form and the local ground-truth corpus). A
//! CTRL_DATA found later among the children, for example after a table's
//! last cell paragraph, is detached from its control: the reader still parses the file but
//! Hangul reports corruption (#610).

use std::path::Path;

use crate::record::{RecordNode, ScanMode, scan_stream, tag};

/// Per-section decompressed size cap for this scan, the same 64 MiB per-stream cap the
/// bounded (password and certification) read paths use. A larger section is reported as
/// unchecked, never as clean.
pub const MAX_SCAN_STREAM_BYTES: u64 = 64 * 1024 * 1024;

/// Recovery advice for a captioned object that lacks a required flag (#842). The HWPX round trip
/// rewrites both flags for a table or a picture. For any other object it can lose the object, the
/// caption or both, depending on the placement, the object and the caption record. The text names
/// what is at risk and does not predict which case applies.
fn caption_flag_recovery(object: &str) -> &'static str {
    match object {
        "표" | "그림" => {
            "수정된 ahwp로 다시 빌드하거나, ahwp convert로 .hwpx로 변환한 뒤 다시 .hwp로 변환하세요"
        }
        _ => {
            "수정된 ahwp로 다시 빌드하세요. .hwpx로 변환한 뒤 다시 .hwp로 변환하면 오류는 없어지지만, 개체나 캡션이 사라지거나 캡션이 본문으로 옮겨질 수 있습니다"
        }
    }
}

/// Why a body section was not checked. An unchecked section is never reported as clean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UncheckedReason {
    /// The document is protected (encrypted, certificate, DRM, signed) or could not be opened.
    Unreadable,
    /// A distribution document: the body lives encrypted under /ViewText.
    Distribution,
    /// The decompressed section exceeds [`MAX_SCAN_STREAM_BYTES`].
    OverLimit,
    /// The section could not be decompressed or its record stream could not be scanned.
    Damaged,
}

impl UncheckedReason {
    /// A short Korean label for user-facing messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::Unreadable => "보호되었거나 열 수 없는 문서",
            Self::Distribution => "배포용 문서",
            Self::OverLimit => "검사 한도(64 MiB) 초과",
            Self::Damaged => "압축 해제 또는 레코드 스캔 실패",
        }
    }
}

/// Result of the CTRL_DATA placement scan. `unchecked` lists what the scan could not inspect,
/// so a caller can tell "no detached CTRL_DATA" apart from "not verified".
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CtrlDataScan {
    /// `(stream path, detached CTRL_DATA count)` for each section that has any.
    pub detached: Vec<(String, usize)>,
    /// `(stream path or "document", reason)` for each part that was not checked.
    pub unchecked: Vec<(String, UncheckedReason)>,
}

impl CtrlDataScan {
    /// True only when every body section was scanned and none had a detached CTRL_DATA.
    pub fn is_verified_clean(&self) -> bool {
        self.detached.is_empty() && self.unchecked.is_empty()
    }
}

/// `validate` errors, one per section with a detached CTRL_DATA.
pub fn detached_ctrl_data_errors(scan: &CtrlDataScan) -> Vec<String> {
    scan.detached
        .iter()
        .map(|(stream, count)| {
            format!(
                "{stream}: CTRL_DATA {count}개가 소유 CTRL_HEADER 바로 뒤에 있지 않습니다 \
                 (한글이 손상 파일로 판정). 이 파일을 만든 ahwp를 최신 버전으로 올린 뒤 \
                 원본 파일에서 같은 편집을 다시 실행하거나, 출력을 .hwpx로 저장하세요"
            )
        })
        .collect()
}

/// `validate` warnings, one per part the scan could not inspect.
pub fn unchecked_warnings(scan: &CtrlDataScan) -> Vec<String> {
    scan.unchecked
        .iter()
        .map(|(part, reason)| {
            format!(
                "{part}: CTRL_DATA 배치 검사를 하지 못했습니다 ({}). 이 부분은 검증되지 \
                 않았으니 한글에서 파일을 열어 확인하세요",
                reason.label()
            )
        })
        .collect()
}

/// Scans every `/BodyText` section for CTRL_DATA records that are not the first child of a
/// CTRL_HEADER. Applies the reader's gates first and reads each section with a bound;
/// everything it does not inspect is listed in [`CtrlDataScan::unchecked`].
pub fn scan_ctrl_data(path: &Path) -> CtrlDataScan {
    let mut result = CtrlDataScan::default();
    let Ok(mut container) = crate::Hwp5Container::open(path) else {
        result
            .unchecked
            .push(("document".to_string(), UncheckedReason::Unreadable));
        return result;
    };
    // The same gates the reader applies before it touches a body stream: a protected
    // (encrypted, certificate, DRM, signed) document is never decompressed here, and a
    // distribution document keeps its body under /ViewText, so its /BodyText stub is a decoy.
    if container.check_body_readable().is_err() {
        result
            .unchecked
            .push(("document".to_string(), UncheckedReason::Unreadable));
        return result;
    }
    if container.file_header().is_distribution() {
        result
            .unchecked
            .push(("document".to_string(), UncheckedReason::Distribution));
        return result;
    }
    for stream in container.body_sections() {
        // Bounded: a small raw-DEFLATE stream can expand without limit.
        let bytes = match container.read_record_stream_bounded(&stream, MAX_SCAN_STREAM_BYTES) {
            Ok(bytes) => bytes,
            Err(crate::Hwp5Error::ResourceLimitExceeded { .. }) => {
                result.unchecked.push((stream, UncheckedReason::OverLimit));
                continue;
            }
            Err(_) => {
                result.unchecked.push((stream, UncheckedReason::Damaged));
                continue;
            }
        };
        let Ok(scan) = scan_stream(&bytes, ScanMode::Tolerant) else {
            result.unchecked.push((stream, UncheckedReason::Damaged));
            continue;
        };
        let mut count = 0usize;
        count_detached(&scan.roots, false, &mut count);
        if count > 0 {
            result.detached.push((stream, count));
        }
    }
    result
}

/// Where a paragraph sits, for messages: `구역 0 문단 2`, `구역 0 문단 1 표 셀 문단 0`.
fn paragraph_where(section: usize, path: &[String], index: usize) -> String {
    let mut text = format!("구역 {section}");
    for step in path {
        text.push(' ');
        text.push_str(step);
    }
    format!("{text} 문단 {index}")
}

/// Paragraphs with text whose last character is not the paragraph end (char 13), with where they
/// sit (#660).
///
/// Hancom rejects such a paragraph as damaged or tampered: the #660 probe changed only that
/// character on an otherwise identical file, and only the file with char 13 opened. In 242 local
/// Hancom-saved `.hwp` files every one of 18,073 body and table-cell paragraphs with text ends
/// with it. An empty paragraph (no PARA_TEXT, the implicit end) is valid and not reported.
pub fn unterminated_paragraphs(doc: &hwp_model::Document) -> Vec<String> {
    use hwp_model::{Control, HwpChar, Paragraph};
    fn visit(
        paragraphs: &[Paragraph],
        section: usize,
        path: &mut Vec<String>,
        out: &mut Vec<String>,
    ) {
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if !paragraph.chars.is_empty() && paragraph.chars.last() != Some(&HwpChar::CharCtrl(13))
            {
                out.push(paragraph_where(section, path, index));
            }
            for control in &paragraph.controls {
                let mut nested = |label: &str, lists: &[&[Paragraph]]| {
                    for list in lists {
                        path.push(format!("문단 {index} {label}"));
                        visit(list, section, path, out);
                        path.pop();
                    }
                };
                match control {
                    Control::Table(table) => {
                        if let Some(caption) = &table.caption {
                            nested("표 캡션", &[&caption.paragraphs]);
                        }
                        let cells: Vec<&[Paragraph]> = table
                            .cells
                            .iter()
                            .map(|c| c.paragraphs.as_slice())
                            .collect();
                        nested("표 셀", &cells);
                    }
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            nested("그림 캡션", &[&caption.paragraphs]);
                        }
                    }
                    Control::Generic(generic) => {
                        if let Some(caption) = &generic.caption {
                            nested("개체 캡션", &[&caption.paragraphs]);
                        }
                        let lists: Vec<&[Paragraph]> = generic
                            .paragraph_lists
                            .iter()
                            .map(|l| l.paragraphs.as_slice())
                            .collect();
                        nested("개체 목록", &lists);
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
    }
    let mut out = Vec::new();
    for (section, body) in doc.sections.iter().enumerate() {
        visit(&body.paragraphs, section, &mut Vec::new(), &mut out);
    }
    out
}

/// The `validate` error for [`unterminated_paragraphs`], naming the cause and the fix, or `None`.
pub fn unterminated_paragraph_error(places: &[String]) -> Option<String> {
    let first = places.first()?;
    let more = if places.len() > 1 {
        format!(" 외 {}개", places.len() - 1)
    } else {
        String::new()
    };
    Some(format!(
        "문단 끝 문자(13)가 없는 문단 {}개: {first}{more} (한글이 손상 파일로 판정). \
         글자가 있는 문단은 마지막 문자가 문단 끝(13)이어야 합니다. 이 파일을 만든 도구에서 \
         문단마다 문단 끝 문자를 넣어 다시 저장하거나, ahwp convert로 .hwpx로 바꾼 뒤 다시 .hwp로 저장하세요",
        places.len()
    ))
}

/// A cell that does not fit the rows of its table (#913).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellOutsideRows {
    /// Content-free location of the paragraph that holds the table.
    pub place: String,
    pub row: u16,
    pub col: u16,
    pub row_span: u16,
    pub rows: u16,
}

impl CellOutsideRows {
    /// The cell starts past the last row; otherwise only its span reaches past it.
    pub fn is_stray(&self) -> bool {
        self.row >= self.rows
    }

    /// Where the cell is and what is wrong with it, without what Hancom does with it.
    pub fn korean(&self) -> String {
        let Self {
            place,
            row,
            col,
            row_span,
            rows,
        } = self;
        if self.is_stray() {
            format!("{place} 표 셀(행 {row}, 열 {col}): 행이 {rows}개인 표의 밖에서 시작합니다")
        } else {
            format!(
                "{place} 표 셀(행 {row}, 열 {col}): 행 병합 {row_span}이 행이 {rows}개인 표의 마지막 행을 넘습니다"
            )
        }
    }
}

/// Every cell of `doc` that starts, or whose row span ends, past the last row of its table.
pub fn cells_outside_rows(doc: &hwp_model::Document) -> Vec<CellOutsideRows> {
    use hwp_model::{Caption, Control, Paragraph};

    struct Walk {
        section: usize,
        path: Vec<String>,
        out: Vec<CellOutsideRows>,
    }

    impl Walk {
        fn below(&mut self, step: String, paragraphs: &[Paragraph]) {
            self.path.push(step);
            self.visit(paragraphs);
            self.path.pop();
        }

        fn caption(&mut self, index: usize, caption: Option<&Caption>) {
            if let Some(caption) = caption {
                self.below(format!("문단 {index} 캡션"), &caption.paragraphs);
            }
        }

        fn visit(&mut self, paragraphs: &[Paragraph]) {
            for (index, paragraph) in paragraphs.iter().enumerate() {
                for control in &paragraph.controls {
                    match control {
                        Control::Table(table) => {
                            for cell in &table.cells {
                                let end = u32::from(cell.row) + u32::from(cell.row_span);
                                if cell.row >= table.rows || end > u32::from(table.rows) {
                                    self.out.push(CellOutsideRows {
                                        place: paragraph_where(self.section, &self.path, index),
                                        row: cell.row,
                                        col: cell.col,
                                        row_span: cell.row_span,
                                        rows: table.rows,
                                    });
                                }
                            }
                            self.caption(index, table.caption.as_ref());
                            for (number, cell) in table.cells.iter().enumerate() {
                                self.below(
                                    format!("문단 {index} 표 셀 {number}"),
                                    &cell.paragraphs,
                                );
                            }
                        }
                        Control::Picture(picture) => self.caption(index, picture.caption.as_ref()),
                        Control::Generic(generic) => {
                            self.caption(index, generic.caption.as_ref());
                            for (number, list) in generic.paragraph_lists.iter().enumerate() {
                                self.below(
                                    format!("문단 {index} 개체 목록 {number}"),
                                    &list.paragraphs,
                                );
                            }
                        }
                        Control::SectionDef(_) => {}
                    }
                }
            }
        }
    }

    let mut walk = Walk {
        section: 0,
        path: Vec::new(),
        out: Vec::new(),
    };
    for (section, body) in doc.sections.iter().enumerate() {
        walk.section = section;
        walk.visit(&body.paragraphs);
    }
    walk.out
}

/// #913: the [`cells_outside_rows`] of a `.hwp`, as errors. Hancom refuses the file for a span past
/// the last row. For a cell that starts past it, Hancom opens the file and drops the cell.
pub fn cell_row_errors(doc: &hwp_model::Document) -> Vec<String> {
    cells_outside_rows(doc)
        .iter()
        .map(|cell| {
            let effect = if cell.is_stray() {
                "(한글은 파일을 열지만 이 셀을 버립니다). 이 파일을 만든 원본에서 셀의 행 번호를 고쳐 \
                 다시 저장하세요"
            } else {
                "(한글이 파일을 열지 못함). ahwp convert로 .hwpx로 바꾼 뒤 다시 .hwp로 저장하면 병합을 \
                 마지막 행까지로 줄입니다"
            };
            format!("{} {effect}", cell.korean())
        })
        .collect()
}

/// Finds captioned HWP5 objects missing the common-object caption bit or the final caption
/// paragraph flag. The HWP5 reader keeps both values in the semantic IR, including nested lists.
pub fn caption_flag_errors(doc: &hwp_model::Document) -> Vec<String> {
    use hwp_model::{Caption, Control, Paragraph};

    const CAPTION_OBJECT_BIT: u32 = 0x2000_0000;
    fn check_caption_object_bit(
        common_data: &[u8],
        object: &str,
        location: &str,
        out: &mut Vec<String>,
    ) {
        let attr = common_data
            .get(..4)
            .and_then(|bytes| bytes.try_into().ok())
            .map(u32::from_le_bytes)
            .unwrap_or(0);
        if attr & CAPTION_OBJECT_BIT == 0 {
            let recovery = caption_flag_recovery(object);
            out.push(format!(
                "{location} {object}: 캡션 개체 공통 속성 bit 29(0x20000000)가 없습니다 (한글이 손상 파일로 판정). {recovery}"
            ));
        }
    }

    fn check_caption_paragraphs(
        paragraphs: &[Paragraph],
        object: &str,
        location: &str,
        out: &mut Vec<String>,
    ) {
        if let Some((index, last)) = paragraphs.iter().enumerate().next_back()
            && last.header.chars_flags & 0x80 == 0
        {
            let recovery = caption_flag_recovery(object);
            out.push(format!(
                "{location} {object} 캡션 문단 {index}: 마지막 문단 bit 31(nchars)이 없습니다 (한글이 손상 파일로 판정). {recovery}"
            ));
        }
    }

    fn check_caption(
        common_data: &[u8],
        caption: &Caption,
        object: &str,
        location: &str,
        out: &mut Vec<String>,
    ) {
        check_caption_object_bit(common_data, object, location, out);
        check_caption_paragraphs(&caption.paragraphs, object, location, out);
    }

    fn visit(
        paragraphs: &[Paragraph],
        section: usize,
        path: &mut Vec<String>,
        out: &mut Vec<String>,
    ) {
        for (index, paragraph) in paragraphs.iter().enumerate() {
            let location = paragraph_where(section, path, index);
            for control in &paragraph.controls {
                match control {
                    Control::Table(table) => {
                        if let Some(caption) = &table.caption {
                            check_caption(&table.common_data, caption, "표", &location, out);
                            path.push(format!("문단 {index} 표 캡션"));
                            visit(&caption.paragraphs, section, path, out);
                            path.pop();
                        }
                        for (cell_index, cell) in table.cells.iter().enumerate() {
                            path.push(format!("문단 {index} 표 셀 {cell_index}"));
                            visit(&cell.paragraphs, section, path, out);
                            path.pop();
                        }
                    }
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            check_caption(&picture.common_data, caption, "그림", &location, out);
                            path.push(format!("문단 {index} 그림 캡션"));
                            visit(&caption.paragraphs, section, path, out);
                            path.pop();
                        }
                    }
                    Control::Generic(generic) => {
                        if let Some(caption) = &generic.caption {
                            // The reader keeps an equation caption here since #831.
                            let kind = if generic.ctrl_id == *b"eqed" {
                                "수식"
                            } else {
                                "개체"
                            };
                            check_caption(&generic.data, caption, kind, &location, out);
                            path.push(format!("문단 {index} {kind} 캡션"));
                            visit(&caption.paragraphs, section, path, out);
                            path.pop();
                        } else if generic.ctrl_id == *b"eqed" && !generic.paragraph_lists.is_empty()
                        {
                            check_caption_object_bit(&generic.data, "수식", &location, out);
                            for (list_index, list) in generic.paragraph_lists.iter().enumerate() {
                                let caption_location =
                                    format!("{location} 수식 캡션 목록 {list_index}");
                                check_caption_paragraphs(
                                    &list.paragraphs,
                                    "수식",
                                    &caption_location,
                                    out,
                                );
                            }
                        }
                        for (list_index, list) in generic.paragraph_lists.iter().enumerate() {
                            path.push(format!("문단 {index} 개체 목록 {list_index}"));
                            visit(&list.paragraphs, section, path, out);
                            path.pop();
                        }
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
    }

    let mut out = Vec::new();
    for (section, body) in doc.sections.iter().enumerate() {
        visit(&body.paragraphs, section, &mut Vec::new(), &mut out);
    }
    out
}

/// Counts CTRL_DATA nodes that are not the first child of a CTRL_HEADER.
fn count_detached(nodes: &[RecordNode], parent_is_control: bool, count: &mut usize) {
    for (index, node) in nodes.iter().enumerate() {
        if node.tag == tag::CTRL_DATA && !(parent_is_control && index == 0) {
            *count += 1;
        }
        count_detached(&node.children, node.tag == tag::CTRL_HEADER, count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(tag: u16, children: Vec<RecordNode>) -> RecordNode {
        RecordNode {
            tag,
            data: Vec::new(),
            children,
        }
    }

    /// Writes a small HWP5 file whose table CTRL_DATA sits after the cells, the #610 shape.
    fn write_detached_table_ctrl_data_fixture(path: &Path) {
        use std::io::Write as _;
        let document = hwp_convert::from_markdown("| a |\n|---|\n| b |\n");
        crate::write_document(&document, path, &crate::WriteOptions::default()).unwrap();
        let mut container = crate::Hwp5Container::open(path).unwrap();
        let compressed = container.file_header().is_compressed();
        let bytes = container.read_record_stream("/BodyText/Section0").unwrap();
        drop(container);
        let mut roots = scan_stream(&bytes, ScanMode::Strict).unwrap().roots;
        fn append(nodes: &mut [RecordNode]) -> bool {
            for node in nodes {
                if node.tag == tag::CTRL_HEADER && node.data.get(..4) == Some(b" lbt") {
                    node.children.push(RecordNode {
                        tag: tag::CTRL_DATA,
                        data: b"detached".to_vec(),
                        children: Vec::new(),
                    });
                    return true;
                }
                if append(&mut node.children) {
                    return true;
                }
            }
            false
        }
        assert!(append(&mut roots));
        let raw = RecordNode::serialize_forest(&roots);
        let encoded = if compressed {
            crate::codec::compress(&raw)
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

    #[test]
    fn validate_message_names_cause_and_next_step() {
        let path = std::env::temp_dir().join(format!(
            "hwp5-detached-ctrl-data-{}.hwp",
            std::process::id()
        ));
        write_detached_table_ctrl_data_fixture(&path);
        let messages = detached_ctrl_data_errors(&scan_ctrl_data(&path));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(messages.len(), 1, "{messages:?}");
        let message = &messages[0];
        // Cause: which record, where, and why it matters.
        assert!(message.contains("/BodyText/Section0") && message.contains("CTRL_DATA 1개"));
        assert!(message.contains("손상 파일"), "{message}");
        // Next step: re-run the edit on the original with a fixed ahwp, or write .hwpx.
        assert!(
            message.contains("원본 파일에서 같은 편집을 다시 실행") && message.contains(".hwpx"),
            "{message}"
        );
    }

    /// Sets FileHeader attribute bits (UINT32 at offset 36) in place.
    fn set_header_attributes(path: &Path, bits: u32) {
        use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
        let mut cfb = cfb::open_rw(path).unwrap();
        let mut header = Vec::new();
        cfb.open_stream("/FileHeader")
            .unwrap()
            .read_to_end(&mut header)
            .unwrap();
        let attributes = u32::from_le_bytes(header[36..40].try_into().unwrap()) | bits;
        header[36..40].copy_from_slice(&attributes.to_le_bytes());
        let mut stream = cfb.open_stream("/FileHeader").unwrap();
        stream.seek(SeekFrom::Start(0)).unwrap();
        stream.write_all(&header).unwrap();
        drop(stream);
        cfb.flush().unwrap();
    }

    /// Review of #611: the scan must apply the reader's gates. A protected or distribution
    /// document is never decompressed, so even a detached CTRL_DATA in it is not reported
    /// (the reader refuses those files itself).
    #[test]
    fn protected_and_distribution_documents_are_not_scanned() {
        // FileHeader attribute bits: ENCRYPTED 1, DISTRIBUTION 2, DRM 4.
        for (label, bits) in [
            ("encrypted", 1u32 << 1),
            ("drm", 1 << 4),
            ("distribution", 1 << 2),
        ] {
            let path = std::env::temp_dir().join(format!(
                "hwp5-ctrl-data-gate-{label}-{}.hwp",
                std::process::id()
            ));
            write_detached_table_ctrl_data_fixture(&path);
            assert_eq!(scan_ctrl_data(&path).detached.len(), 1, "{label}: premise");
            set_header_attributes(&path, bits);
            let scan = scan_ctrl_data(&path);
            std::fs::remove_file(&path).unwrap();
            assert!(
                scan.detached.is_empty(),
                "{label}: scanned a gated document: {scan:?}"
            );
            // Not scanned is not the same as clean: the gate is reported as unchecked.
            let reason = if label == "distribution" {
                UncheckedReason::Distribution
            } else {
                UncheckedReason::Unreadable
            };
            assert_eq!(
                scan.unchecked,
                vec![("document".to_string(), reason)],
                "{label}"
            );
            assert!(!scan.is_verified_clean(), "{label}");
        }
    }

    /// A body section that decompresses past the cap is not materialized, and is reported as
    /// unchecked rather than clean.
    #[test]
    fn section_over_the_scan_cap_is_reported_unchecked() {
        use std::io::Write as _;
        let path =
            std::env::temp_dir().join(format!("hwp5-ctrl-data-cap-{}.hwp", std::process::id()));
        write_detached_table_ctrl_data_fixture(&path);
        let compressed = crate::Hwp5Container::open(&path)
            .unwrap()
            .file_header()
            .is_compressed();
        assert!(compressed, "premise: the writer compresses record streams");
        // The real section (with its detached CTRL_DATA) followed by zero padding past the cap.
        // Zero bytes scan as empty records, so an unbounded read would still report the
        // detached CTRL_DATA; only the bounded read skips it. The padding deflates to a few KiB.
        let mut container = crate::Hwp5Container::open(&path).unwrap();
        let mut body = container.read_record_stream("/BodyText/Section0").unwrap();
        drop(container);
        body.resize(body.len() + (MAX_SCAN_STREAM_BYTES as usize), 0);
        let bomb = crate::codec::compress(&body);
        let mut cfb = cfb::open_rw(&path).unwrap();
        cfb.create_stream("/BodyText/Section0")
            .unwrap()
            .write_all(&bomb)
            .unwrap();
        cfb.flush().unwrap();
        drop(cfb);
        let scan = scan_ctrl_data(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(scan.detached.is_empty(), "{scan:?}");
        assert_eq!(
            scan.unchecked,
            vec![("/BodyText/Section0".to_string(), UncheckedReason::OverLimit)]
        );
        assert!(!scan.is_verified_clean());
        let warnings = unchecked_warnings(&scan);
        assert!(
            warnings[0].contains("/BodyText/Section0")
                && warnings[0].contains("64 MiB")
                && warnings[0].contains("한글에서 파일을 열어 확인"),
            "{warnings:?}"
        );
    }

    #[test]
    fn ctrl_data_must_lead_its_control_header() {
        let attached = node(
            tag::CTRL_HEADER,
            vec![node(tag::CTRL_DATA, vec![]), node(tag::TABLE, vec![])],
        );
        let mut count = 0;
        count_detached(&[attached], false, &mut count);
        assert_eq!(count, 0);

        let detached = node(
            tag::CTRL_HEADER,
            vec![node(tag::TABLE, vec![]), node(tag::CTRL_DATA, vec![])],
        );
        let orphan = node(tag::PARA_HEADER, vec![node(tag::CTRL_DATA, vec![])]);
        let mut count = 0;
        count_detached(&[detached, orphan], false, &mut count);
        assert_eq!(count, 2);
    }
}
