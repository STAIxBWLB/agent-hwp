//! hwpx 크레이트 오류 타입.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum HwpxError {
    #[error("입출력 오류: {0}")]
    Io(#[from] std::io::Error),

    #[error("HWPX 파일이 아닙니다 (ZIP 열기 실패): {0}")]
    NotZip(#[from] zip::result::ZipError),

    #[error("HWPX 파일이 아닙니다 (mimetype이 `application/hwp+zip`이 아님: {0:?})")]
    BadMimetype(String),

    #[error("엔트리가 없습니다: {0}")]
    EntryNotFound(String),

    #[error("HWPX 패키지 제한 위반: {0}")]
    PackageLimit(String),

    #[error("HWPX 패키지 무결성 오류: {0}")]
    PackageIntegrity(String),

    // A row of a table may hold at most u16::MAX cells: row_cell_counts is u16 per row.
    // `count` is the number of cells starting in `row` when the limit was passed.
    // `location` names the owning body paragraph on the write side (구역 N 문단 M) and, on the
    // read side, the section entry that holds the table, filled in by `read_document_impl`
    // once the error escapes the nested paragraph readers. The remedy tells the user what
    // to do with the input either way: the HWPX field is `rowAddr`, the JSON IR field is
    // `row` (#901).
    #[error(
        "표의 행 {row}에 셀 {count}개가 있어 u16 상한(65535)을 넘습니다{location} (해결: 행이나 표를 나누거나, 입력의 rowAddr(HWPX) 또는 row(JSON IR)를 고치세요)"
    )]
    TableRowCellCountOverflow {
        row: u16,
        count: u64,
        location: String,
    },

    #[error("HWPX 보호 프로필은 지원하지 않습니다.")]
    UnsupportedEncryptionProfile,

    #[error("XML 파싱 오류 ({entry}): {message}")]
    Xml { entry: String, message: String },

    // Same opening sentence as `hwp5::Hwp5Error::Encrypted` — it states the same
    // user-facing fact about a sibling format. Independent variant on purpose:
    // the hub-and-spoke invariant forbids hwpx from depending on hwp5, so this
    // is a sibling implementation, not a shared type (D-08: no typed error code).
    #[error(
        "암호가 필요하거나 올바르지 않습니다. 암호를 받는 cat·convert·render로 암호를 전달하세요."
    )]
    Encrypted,
}

pub type Result<T> = std::result::Result<T, HwpxError>;
