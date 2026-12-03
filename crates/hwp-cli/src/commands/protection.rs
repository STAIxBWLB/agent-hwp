//! Shared container-level rewrite policy.

use std::path::Path;

use hwp_model::protection::Protection;
use serde_json::{Value, json};

use crate::format::FileFormat;

pub(super) use hwp_cli::refusal::DOCUMENT_NOT_WRITABLE as REFUSAL_CODE;

pub(super) fn read(path: &Path, format: FileFormat) -> anyhow::Result<Protection> {
    Ok(match format {
        FileFormat::Hwp5 => hwp5::Hwp5Container::open(path)?.file_header().protection(),
        FileFormat::Hwpx => hwpx::HwpxPackage::open(path)?.protection()?,
    })
}

pub(super) fn json(verdict: &Protection) -> Value {
    json!({
        "writable": verdict.writable(),
        "reasons": verdict.reasons,
        "unclassified": verdict.unclassified,
    })
}

pub(super) fn refusal(verdict: &Protection) -> String {
    let signals = verdict
        .reasons
        .iter()
        .chain(&verdict.unclassified)
        .copied()
        .collect::<Vec<_>>();
    format!(
        "{REFUSAL_CODE}: 문서 보호 신호({})로 다시 쓰기를 거부했습니다. 원본을 보존하고 보호되지 않은 사본을 받아 다시 실행하세요",
        signals.join(", ")
    )
}
