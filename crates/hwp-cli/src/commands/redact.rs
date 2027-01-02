//! `ahwp redact`: format-preserving PII masking with a content-free report (#617, GM-10).
//!
//! The run is one atomic transaction on the native edit pipeline:
//!
//! 1. load the input and mask it in the IR ([`hwp_convert::redact::redact_document`]);
//! 2. write a staged output through the same source-preserving writers `ahwp edit` uses
//!    (HWP5 rewrite from the source container, HWPX package surgery), then regenerate the
//!    preview text and image from the masked document so neither keeps a masked value. An HWP5
//!    output is then compacted into a fresh container, so no freed sector keeps old bytes. A run
//!    with nothing to mask stages a plain copy of the input instead, so `-o` is always published;
//! 3. re-read the staged output, rescan its body and its `PrvText` with the same detectors, and
//!    sweep the whole file, every HWP5 stream (stored and inflated) and every HWPX entry for each
//!    masked original value in UTF-8 and UTF-16LE. Any remaining hit refuses the run, nothing is
//!    published, and the error names `--report`, `--exclude` and `--strict-accounts`.
//!
//! `--metadata` (#694) also clears the author and last saver and masks the free-text document
//! properties. `--metadata-only` does that alone and leaves the content and previews as they are.
//! Both change only those values in the stored metadata part, after any content is masked. The
//! document writers would rebuild the part from the model. Both refuse a part in a form that is
//! not recognized, because the model reader could miss a value there. They also refuse a file
//! with memos, change-tracking authors or document history, which hold names this command cannot
//! clear yet, and a file that cannot be read to the end to look for them. The output's stored
//! part must hold exactly the planned bytes, with nothing left to clear or mask.
//!
//! Privacy: stderr, the report and every error message carry counts, categories and addresses
//! only. No matched value, no prefix of one and no document text is ever printed.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Context as _;
use hwp_convert::redact::{
    Category, MetadataOutcome, RedactOptions, RedactOutcome, redact_document, redact_metadata,
    scan_document,
};
use serde_json::{Value, json};

use crate::format::{FileFormat, detect};

/// Largest preview stream read back for verification.
const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;

/// Whether a run touches the document properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataMode {
    /// Content only; the properties stay as they are.
    Off,
    /// Content and properties (`--metadata`).
    WithContent,
    /// Properties only (`--metadata-only`).
    Only,
}

impl MetadataMode {
    pub fn from_flags(metadata: bool, metadata_only: bool) -> anyhow::Result<Self> {
        match (metadata, metadata_only) {
            (true, true) => anyhow::bail!(
                "metadata와 metadata_only는 함께 쓸 수 없습니다. 본문도 마스킹하려면 metadata, 문서 정보만 지우려면 metadata_only를 쓰세요"
            ),
            (true, false) => Ok(Self::WithContent),
            (false, true) => Ok(Self::Only),
            (false, false) => Ok(Self::Off),
        }
    }
}

/// What one run asks for.
pub struct RedactRequest<'a> {
    pub input: &'a Path,
    pub output: &'a Path,
    pub options: RedactOptions,
    pub metadata: MetadataMode,
    pub report: Option<&'a Path>,
    pub dry_run: bool,
    /// Also run the semantic `--verify` re-read `ahwp edit` uses.
    pub verify: bool,
    /// Print the report to stdout on a dry run without `report` (CLI only: stdout is the
    /// protocol channel under MCP).
    pub print_dry_run_report: bool,
}

#[derive(Debug)]
struct RedactDiagnostic(String);

impl std::fmt::Display for RedactDiagnostic {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for RedactDiagnostic {}

fn safe_diagnostic(message: impl Into<String>) -> anyhow::Error {
    RedactDiagnostic(message.into()).into()
}

macro_rules! bail_safe {
    ($($arg:tt)*) => {
        return Err(safe_diagnostic(format!($($arg)*)))
    };
}

#[derive(Clone, Copy)]
enum DocumentPhase {
    Boundary,
    Read,
    Write,
    Verify,
}

impl DocumentPhase {
    fn refusal(self, error: anyhow::Error) -> anyhow::Error {
        if let Some(hwp5::Hwp5Error::DocumentReadPolicyLimit { message }) =
            error.downcast_ref::<hwp5::Hwp5Error>()
        {
            return safe_diagnostic(message.clone());
        }
        if let Some(path_failure) = error.downcast_ref::<super::output::PathOutputFailure>() {
            let mut message = path_failure.diagnostic();
            if super::output::staging_name_too_long(&error) {
                // The text alone goes on, so the advice of `runtime::report_failure` is added here.
                message.push_str(". 더 짧은 파일 이름이나 디렉터리를 쓰세요");
            }
            return safe_diagnostic(message);
        }
        if let Some(refusal) = error.downcast_ref::<super::output::InPlaceProtectionRefusal>() {
            return safe_diagnostic(refusal.to_string());
        }
        // #877: content-free (table locations and the repair only).
        if let Some(refusal) = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<super::output::CoveredRowRefusal>())
        {
            return safe_diagnostic(refusal.to_string());
        }
        if let Some(message) = error.downcast_ref::<RedactDiagnostic>() {
            return safe_diagnostic(message.0.clone());
        }
        let error = match error.downcast::<ProtectionRefusal>() {
            Ok(refusal) => return refusal.into(),
            Err(error) => error,
        };
        if let Some(mismatch) = error.downcast_ref::<super::edit::SemanticVerificationMismatch>() {
            return safe_diagnostic(mismatch.to_string());
        }
        if super::output::staging_name_too_long(&error) {
            return safe_diagnostic(
                "redact: 파일 경로가 너무 깁니다. 더 짧은 파일 이름이나 디렉터리를 쓰세요",
            );
        }
        if let Some(kind) = filesystem_error_kind(&error) {
            use std::io::ErrorKind;
            let advice = match kind {
                ErrorKind::PermissionDenied => Some(
                    "파일이나 디렉터리에 접근할 권한이 없습니다. 읽기와 쓰기 권한을 확인하세요",
                ),
                ErrorKind::StorageFull => {
                    Some("저장 공간이 부족합니다. 공간을 확보한 뒤 다시 실행하세요")
                }
                ErrorKind::ReadOnlyFilesystem => {
                    Some("파일시스템이 읽기 전용입니다. 쓸 수 있는 출력 경로를 지정하세요")
                }
                ErrorKind::AlreadyExists => {
                    Some("출력 경로에 파일이 이미 있습니다. 다른 출력 경로를 지정하세요")
                }
                ErrorKind::NotFound => {
                    Some("입력 파일이나 출력 디렉터리가 없습니다. 지정한 경로를 확인하세요")
                }
                _ => None,
            };
            if let Some(advice) = advice {
                return std::io::Error::new(kind, format!("redact: {advice}")).into();
            }
        }
        if matches!(
            error.downcast_ref::<hwp5::Hwp5Error>(),
            Some(hwp5::Hwp5Error::Encrypted)
        ) || matches!(
            error.downcast_ref::<hwpx::HwpxError>(),
            Some(hwpx::HwpxError::Encrypted)
        ) {
            return safe_diagnostic(
                "암호가 필요하거나 올바르지 않습니다. 한컴에서 보호되지 않은 사본을 저장한 뒤 다시 실행하세요",
            );
        }
        let reason = match self {
            Self::Boundary => {
                return safe_diagnostic(
                    "redact: 출력 또는 임시 작업 중 문제가 발생했습니다. 문서 내용이 포함될 수 있어 오류 세부 정보는 표시하지 않습니다. -o와 --report에 쓰기 가능한 파일 경로를 지정한 뒤 다시 실행하세요.",
                );
            }
            Self::Read => "입력 문서를 읽을 수 없습니다",
            Self::Write => "마스킹한 문서를 저장할 수 없습니다",
            Self::Verify => "출력 문서를 읽거나 검증할 수 없습니다",
        };
        // Parser and writer causes can include text, package parts or stream names.
        safe_diagnostic(format!(
            "redact: {reason}. 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
        ))
    }
}

fn filesystem_error_kind(error: &anyhow::Error) -> Option<std::io::ErrorKind> {
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<hwp5::Hwp5Error>() {
            return match error {
                hwp5::Hwp5Error::Io(io) => Some(io.kind()),
                _ => None,
            };
        }
        if let Some(error) = cause.downcast_ref::<hwpx::HwpxError>() {
            return match error {
                hwpx::HwpxError::Io(io) => Some(io.kind()),
                _ => None,
            };
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            return Some(io.kind());
        }
    }
    None
}

fn read_document(
    path: &Path,
    format: FileFormat,
    label: &'static str,
) -> anyhow::Result<hwp_model::Document> {
    let (document, warnings) = match format {
        FileFormat::Hwp5 => {
            let read = hwp5::read_document(path)?;
            (read.document, read.warnings.len())
        }
        FileFormat::Hwpx => {
            let read = hwpx::read_document(path)?;
            (read.document, read.warnings.len())
        }
    };
    if warnings != 0 {
        eprintln!("경고: redact {label} 읽기 경고 {warnings}건");
    }
    Ok(document)
}

/// The `hwp-redact-report-v1` value of a run.
pub fn execute(request: &RedactRequest<'_>) -> anyhow::Result<Value> {
    execute_inner(request).map_err(|error| DocumentPhase::Boundary.refusal(error))
}

// The MCP response cannot rely on a stderr warning. Keep file names and
// raw I/O errors out of the content-free refusal report.
const REPORT_WRITE_HINT: &str =
    "보고서를 저장하지 못했습니다. --report에 -o와 다른 쓰기 가능한 경로를 지정하세요.";

fn execute_inner(request: &RedactRequest<'_>) -> anyhow::Result<Value> {
    let input_format =
        detect(request.input).map_err(|error| safe_diagnostic(format!("{error:#}")))?;
    let output_format = output_format_of(request.output)?;
    if input_format != output_format {
        bail_safe!(
            "redact는 입력과 같은 형식으로만 출력합니다 (입력 .{} → 출력 .{})",
            ext(input_format),
            ext(output_format)
        );
    }
    if let Some(report) = request.report {
        crate::commands::output::reject_report_aliases(
            "--report",
            report,
            &[("INPUT", request.input), ("-o", request.output)],
        )
        .map_err(|error| safe_diagnostic(format!("redact 출력 경로를 확인하세요: {error:#}")))?;
    }
    let verdict = super::protection::read(request.input, input_format)
        .map_err(|error| DocumentPhase::Read.refusal(error))?;
    let protection = super::protection::json(&verdict);
    if !verdict.writable() {
        let mut report = report_json(
            request,
            input_format,
            &RedactOutcome::default(),
            None,
            &NameLocations::new(),
            &Verification::default(),
        );
        report["protection"] = protection;
        report["refusal"] = json!({
            "code": super::protection::REFUSAL_CODE,
            "message": super::protection::refusal(&verdict),
        });
        if let Err(error) = emit(request, &report) {
            eprintln!("경고: redact 보고서를 쓰지 못했습니다: {error:#}");
            report["refusal"]["message"] = json!(format!(
                "{} {REPORT_WRITE_HINT}",
                super::protection::refusal(&verdict)
            ));
        }
        return Err(ProtectionRefusal(report).into());
    }
    let original = read_document(request.input, input_format, "입력")
        .map_err(|error| DocumentPhase::Read.refusal(error))?;
    // #877: before any hit is computed or any report is written.
    crate::commands::output::refuse_covered_row_document(
        &original,
        output_format == FileFormat::Hwpx,
        request.input,
        crate::commands::covered_row_repair::RepairOperation::Rerun,
        None,
    )?;
    let mut doc = original.clone();
    let content = request.metadata != MetadataMode::Only;
    let outcome = if content {
        redact_document(&mut doc, &request.options)
    } else {
        RedactOutcome::default()
    };
    // `doc` keeps its properties, so the writers leave the stored metadata part alone. This
    // outcome is for a refused run's report; `write_staged` replaces it with the stored part's.
    let scrub = request.metadata != MetadataMode::Off;
    let metadata = std::cell::RefCell::new(
        scrub.then(|| redact_metadata(&mut original.metadata.clone(), &request.options)),
    );
    let planned_part = std::cell::RefCell::new(Vec::new());

    let verification = std::cell::Cell::new(Verification::default());
    let locations = std::cell::RefCell::new(NameLocations::new());
    // Nothing to mask: the output is still published (a verified copy of the input), so a
    // pipeline that uploads `-o` never picks up a stale or missing file.
    let content_clean = outcome.counts().is_empty() && outcome.raw_counts.is_empty();
    let is_clean = || {
        content_clean
            && metadata
                .borrow()
                .as_ref()
                .is_none_or(|outcome| *outcome == MetadataOutcome::default())
    };

    let opts = &request.options;
    let verify_staged = |staged: &Path, _: &()| -> anyhow::Result<()> {
        let reread = read_document(staged, input_format, "출력")
            .map_err(|error| DocumentPhase::Verify.refusal(error))?;
        let verify_semantics = || -> anyhow::Result<()> {
            if request.verify && !is_clean() {
                let mut expected = doc.clone();
                if scrub {
                    redact_metadata(&mut expected.metadata, opts);
                }
                crate::commands::edit::verify_loaded_output(
                    staged,
                    &reread,
                    &expected,
                    Some(&original),
                )
                .map_err(|error| DocumentPhase::Verify.refusal(error))?;
            }
            Ok(())
        };
        if scrub {
            let none = MetadataOutcome::default();
            let part = read_metadata_part(staged, input_format)
                .map_err(|error| DocumentPhase::Verify.refusal(error))?;
            let verified = part == *planned_part.borrow()
                && redact_metadata_part(&part, input_format, opts)
                    .is_some_and(|(again, left)| again == part && left == none)
                && redact_metadata(&mut reread.metadata.clone(), opts) == none;
            verification.set(Verification {
                metadata: Some(verified),
                ..Verification::default()
            });
            if !verified {
                bail_safe!(
                    "redact 검증 실패: 출력의 문서 정보에 지우거나 마스킹할 값이 남아 있어 게시하지 않습니다. \
                     한컴에서 사본을 다시 저장한 뒤 다시 실행하세요. 계속 실패하면 파일을 보내지 말고 --report 보고서(값 없음)와 함께 이슈로 알려 주세요"
                );
            }
        }
        if !content {
            return verify_semantics();
        }
        let body: usize = scan_document(&reread, opts).values().sum();
        let preview = read_preview(staged, input_format)
            .map_err(|error| DocumentPhase::Verify.refusal(error))?;
        let preview_hits: usize = hwp_convert::redact::scan_text(&preview, opts)
            .values()
            .sum();
        // Every stream (inflated as well as stored) or package entry, and the file bytes
        // themselves, in UTF-16LE and UTF-8: no masked value may survive anywhere, including
        // streams the model does not read (master pages, document history, raw records).
        let leaked = originals_in_file(staged, input_format, &outcome)
            .map_err(|error| DocumentPhase::Verify.refusal(error))?;
        verification.set(Verification {
            body: Some(body),
            preview: Some(preview_hits),
            originals_absent: Some(leaked == 0),
            ..verification.get()
        });
        if body > 0 || preview_hits > 0 || leaked > 0 {
            bail_safe!(
                "redact 검증 실패: 출력에 남은 검출 본문 {body}건, 미리보기 {preview_hits}건, 원래 값 {leaked}건 — 출력을 게시하지 않습니다. \
                 위치는 --report <경로>의 hits로 확인하고, 마스킹할 수 없는 범주는 --exclude <범주>로 빼거나 \
                 계좌 오검출이면 --strict-accounts true로 다시 실행하세요"
            );
        }
        verify_semantics()
    };
    let write_staged = |source: &Path, staged: &Path| -> anyhow::Result<()> {
        let mut edited = None;
        if scrub {
            // The cause is dropped: it can hold a stream or part name, or other document text.
            let mut found = name_locations(source, &original, input_format).map_err(|_| {
                safe_diagnostic(
                    "redact: HWP 레코드나 HWPX XML을 끝까지 읽을 수 없거나 너무 커서 메모·변경 추적 작성자·문서 이력이 있는지 확인하지 못했습니다. 출력을 게시하지 않습니다. \
                     한컴에서 사본을 다시 저장하거나 나눠 저장한 뒤 다시 실행하세요"
                )
            })?;
            if is_only_metadata_part(source, input_format)
                .map_err(|error| DocumentPhase::Read.refusal(error))?
            {
                let part = read_metadata_part(source, input_format)
                    .map_err(|error| DocumentPhase::Read.refusal(error))?;
                edited = redact_metadata_part(&part, input_format, opts)
                    .map(|(new, outcome)| (part, new, outcome));
            }
            if edited.is_none() {
                found.insert("unrecognized_metadata", 1);
            }
            let refusal = (!found.is_empty()).then(|| {
                found
                    .iter()
                    .map(|(kind, n)| format!("{kind} {n}건"))
                    .collect::<Vec<_>>()
                    .join(", ")
            });
            *locations.borrow_mut() = found;
            if let Some(refusal) = refusal {
                bail_safe!(
                    "redact: 사람 이름이 남을 수 있지만 이 명령으로 지울 수 없는 위치가 있어 출력을 게시하지 않습니다 ({refusal}). \
                     한컴에서 사본의 메모(memos)·변경 추적(track_change_authors)·문서 이력(document_history)을 지운 뒤 다시 실행하세요. \
                     문서 정보 형식을 확인할 수 없으면(unrecognized_metadata) 한컴에서 사본을 다시 저장한 뒤 다시 실행하세요"
                );
            }
        }
        if content_clean {
            std::fs::copy(source, staged).context("redact 출력 복사 실패")?;
        } else {
            write_masked(source, &original, &doc, staged, input_format)?;
        }
        if let Some((part, new, outcome)) = edited {
            if read_metadata_part(staged, input_format)
                .map_err(|error| DocumentPhase::Write.refusal(error))?
                != part
            {
                bail_safe!(
                    "redact: 본문을 마스킹하면서 저장된 문서 정보가 바뀌어 출력을 게시하지 않습니다. \
                     한컴에서 사본을 다시 저장한 뒤 다시 실행하세요. 계속 실패하면 본문과 문서 정보를 따로 처리하세요 \
                     (옵션 없이 실행한 뒤 그 출력에 --metadata-only)"
                );
            }
            if new != part {
                match input_format {
                    FileFormat::Hwp5 => {
                        hwp5::container::replace_stream(staged, HWP5_METADATA, &new)
                            .map_err(|error| DocumentPhase::Write.refusal(error.into()))?;
                    }
                    FileFormat::Hwpx => {
                        hwpx::patch::replace_entry(staged, HWPX_METADATA, &new)
                            .map_err(|error| DocumentPhase::Write.refusal(error.into()))?;
                    }
                }
            }
            *planned_part.borrow_mut() = new;
            *metadata.borrow_mut() = Some(outcome);
        }
        if input_format == FileFormat::Hwp5 {
            // The in-place stream rewrite frees old sectors without clearing them; a compacted
            // copy drops every free sector, so no unmasked section or preview stays in the file.
            hwp5::container::compact_in_place(staged)
                .map_err(|error| DocumentPhase::Write.refusal(error.into()))?;
        }
        Ok(())
    };

    let result = match input_format {
        FileFormat::Hwp5 => crate::commands::output::write_with_private_input_snapshot(
            crate::commands::output::Emitted::Other,
            request.output,
            request.input,
            hwp_cli::certification::MAX_INPUT_BYTES,
            if request.dry_run {
                crate::commands::output::SnapshotOutputMode::ValidateOnly
            } else {
                crate::commands::output::SnapshotOutputMode::Publish
            },
            |snapshot, staged, _| write_staged(snapshot, staged),
            verify_staged,
        )
        .map(|_| ()),
        FileFormat::Hwpx if request.dry_run => crate::commands::output::validate_without_publish(
            crate::commands::output::Emitted::Hwpx,
            request.output,
            Some(request.input),
            |staged| write_staged(request.input, staged),
            verify_staged,
        ),
        FileFormat::Hwpx => crate::commands::output::write_validated(
            crate::commands::output::Emitted::Hwpx,
            request.output,
            Some(request.input),
            |staged| write_staged(request.input, staged),
            verify_staged,
        ),
    };
    let mut report = report_json(
        request,
        input_format,
        &outcome,
        metadata.borrow().as_ref(),
        &locations.borrow(),
        &verification.get(),
    );
    report["protection"] = protection;
    if let Err(error) = result {
        // A refused run still leaves its content-free report when one was asked for.
        let report_error = emit(request, &report).err();
        // In-place staging rechecks protection before it invokes our writer.
        let error = if error
            .chain()
            .any(|cause| cause.is::<hwp5::Hwp5Error>() || cause.is::<hwpx::HwpxError>())
        {
            DocumentPhase::Write.refusal(error)
        } else {
            error
        };
        if let Some(write_error) = report_error {
            eprintln!("경고: redact 보고서를 쓰지 못했습니다: {write_error:#}");
            let original = DocumentPhase::Boundary.refusal(error);
            return Err(safe_diagnostic(format!("{original} {REPORT_WRITE_HINT}")));
        }
        return Err(error);
    }
    emit(request, &report).map_err(|error| {
        let outcome = if request.dry_run {
            "dry-run 검증을 마쳤지만 보고서를 쓰지 못했습니다"
        } else {
            "출력 파일은 이미 게시했습니다. 보고서를 쓰지 못했습니다"
        };
        safe_diagnostic(format!(
            "redact: {outcome}. --report 경로를 확인하세요: {error:#}"
        ))
    })?;
    Ok(report)
}

#[derive(Debug)]
pub(super) struct ProtectionRefusal(pub Value);

impl std::fmt::Display for ProtectionRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0["refusal"]["message"].as_str().unwrap_or_default())
    }
}

impl std::error::Error for ProtectionRefusal {}

/// CLI entry.
pub fn run(
    request: &RedactRequest<'_>,
    output: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    use hwp_cli::i18n::{Lang, ReportLabel as Label};

    let report = execute(request)?;
    let total = report["total"].as_u64().unwrap_or(0);
    let raw = report["raw_record_hits"].as_u64().unwrap_or(0);
    let cleared = report["metadata"]["cleared"].as_array().map_or(0, Vec::len);
    let masked: u64 = report["metadata"]["masked"]
        .as_object()
        .into_iter()
        .flat_map(|props| props.values())
        .filter_map(Value::as_object)
        .flat_map(|counts| counts.values())
        .filter_map(Value::as_u64)
        .sum();
    let lang = output.language();
    if request.metadata != MetadataMode::Off {
        let detail = match lang {
            Lang::En => format!("{cleared} cleared properties, {masked} masked values"),
            Lang::Ko => format!("{}개 속성 삭제, {}건 마스킹", cleared, masked),
        };
        output.diagnostic(Label::RedactionMetadata, &detail);
    }

    let detail = match (
        lang,
        request.metadata == MetadataMode::Only,
        request.dry_run,
        total + raw + masked + cleared as u64,
    ) {
        (Lang::En, true, true, _) => "Metadata-only dry run completed".to_owned(),
        (Lang::Ko, true, true, _) => "문서 정보 전용 사전 검사 완료".to_owned(),
        (Lang::En, true, false, _) => "Completed metadata-only redaction".to_owned(),
        (Lang::Ko, true, false, _) => "문서 정보 가리기 완료".to_owned(),
        (Lang::En, false, true, _) => format!("Dry run found {total} matches"),
        (Lang::Ko, false, true, _) => format!("사전 검사에서 {total}건 검출"),
        (Lang::En, false, false, 0) => "Published a verified copy".to_owned(),
        (Lang::Ko, false, false, 0) => "검증된 사본 게시 완료".to_owned(),
        (Lang::En, false, false, _) => format!("Masked {total} matches"),
        (Lang::Ko, false, false, _) => format!("{total}건 마스킹 완료"),
    };
    if request.dry_run {
        output.diagnostic(Label::Redaction, &detail);
    } else {
        output.confirmation(&format!("{detail}: {}", request.output.display()))?;
    }
    Ok(())
}

fn ext(format: FileFormat) -> &'static str {
    match format {
        FileFormat::Hwp5 => "hwp",
        FileFormat::Hwpx => "hwpx",
    }
}

fn output_format_of(output: &Path) -> anyhow::Result<FileFormat> {
    match output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("hwp") => Ok(FileFormat::Hwp5),
        Some("hwpx") => Ok(FileFormat::Hwpx),
        _ => bail_safe!(
            "redact 출력은 .hwp 또는 .hwpx 여야 합니다: {}",
            output.display()
        ),
    }
}

/// The preview image of the masked document, rendered at the writer's preview size.
pub(crate) fn preview_image(doc: &hwp_model::Document) -> Option<Vec<u8>> {
    let font_dir =
        std::path::PathBuf::from(std::env::var("HWP_FONT_DIR").unwrap_or_else(|_| "fonts".into()));
    let options = hwp_render::RenderOptions {
        dpi: 48.0,
        font_dirs: vec![font_dir],
    };
    hwp_render::render_document_pages(doc, &options, Some(&[1]))
        .ok()
        .and_then(|out| out.pages.first().and_then(|page| page.encode_png().ok()))
}

const HWP5_METADATA: &str = "/\u{5}HwpSummaryInformation";
const HWPX_METADATA: &str = "Contents/content.hpf";

/// The stored metadata part, or no bytes (an unrecognized form) when the file has none.
fn read_metadata_part(path: &Path, format: FileFormat) -> anyhow::Result<Vec<u8>> {
    Ok(match format {
        FileFormat::Hwp5 => {
            let mut container = hwp5::Hwp5Container::open(path)?;
            if !container
                .list_streams()
                .iter()
                .any(|stream| stream.path == HWP5_METADATA)
            {
                return Ok(Vec::new());
            }
            container.read_stream_raw_bounded(HWP5_METADATA, MAX_SWEEP_BYTES)?
        }
        FileFormat::Hwpx => {
            hwpx::HwpxPackage::open(path)?.read_entry_bounded(HWPX_METADATA, MAX_SWEEP_BYTES)?
        }
    })
}

/// Clears and masks the values in a stored metadata part, and returns the new part and what
/// changed. `None` when the part isn't in an accepted form.
fn redact_metadata_part(
    part: &[u8],
    format: FileFormat,
    opts: &RedactOptions,
) -> Option<(Vec<u8>, MetadataOutcome)> {
    let mut outcome = MetadataOutcome::default();
    let edit = |meta: &mut hwp_model::Metadata| outcome = redact_metadata(meta, opts);
    let new = match format {
        FileFormat::Hwp5 => hwp5::summary::edit_stored(part, edit),
        FileFormat::Hwpx => hwpx::stored_meta::edit_stored(part, edit),
    }?;
    Some((new, outcome))
}

/// False when an HWPX package has no `Contents/content.hpf` or no `META-INF/container.xml`, or
/// names or holds another package document. That document could hold its own properties.
/// `BinData/` holds the user's own files, so a file there counts only when `container.xml`
/// names it.
fn is_only_metadata_part(path: &Path, format: FileFormat) -> anyhow::Result<bool> {
    const CONTAINER: &str = "META-INF/container.xml";
    if format == FileFormat::Hwp5 {
        return Ok(true);
    }
    let mut package = hwpx::HwpxPackage::open(path)?;
    let entries = package.entries()?;
    let other = entries.iter().any(|entry| {
        let name = entry.name.to_ascii_lowercase();
        (name.ends_with(".hpf") || name.ends_with(".opf"))
            && !name.starts_with("bindata/")
            && entry.name != HWPX_METADATA
    });
    let missing = [CONTAINER, HWPX_METADATA]
        .iter()
        .any(|part| !entries.iter().any(|entry| entry.name == *part));
    if other || missing {
        return Ok(false);
    }
    let container = package.read_entry_bounded(CONTAINER, MAX_SWEEP_BYTES)?;
    Ok(hwpx::stored_meta::is_only_package_document(&container))
}

/// How many places of each kind can hold a person's name that this command cannot clear.
pub(crate) type NameLocations = BTreeMap<&'static str, usize>;

/// Finds those places (#694). How Hancom stores them once cleared is not established, so they
/// are refused rather than rewritten. Memos are counted in the stored sections as well as the
/// model, because the model reader skips memos in raw-backed lists and memos it cannot parse.
/// Anything this check cannot read to the end is an error, because a name could be in the rest.
/// The caller must not show that error, which can hold document text.
///
/// No genuine file with HWPX history is available. An element in a history namespace counts
/// whatever its prefix. So does a package part with `history` in its name, in case history is
/// stored in another form; `BinData/` holds the user's own files and is skipped.
pub(crate) fn name_locations(
    source: &Path,
    doc: &hwp_model::Document,
    format: FileFormat,
) -> anyhow::Result<NameLocations> {
    let (mut memos, mut authors, mut history) = (0, 0, 0);
    match format {
        FileFormat::Hwp5 => {
            let mut container = hwp5::Hwp5Container::open(source)?;
            history = container
                .list_streams()
                .iter()
                .filter(|s| s.path.to_ascii_lowercase().starts_with("/dochistory"))
                .count();
            (memos, authors) = stored_names(&mut container, MAX_SWEEP_BYTES)?;
        }
        FileFormat::Hwpx => {
            let mut package = hwpx::HwpxPackage::open(source)?;
            for entry in package.entries()? {
                let name = entry.name.to_ascii_lowercase();
                if name.contains("history") && !name.starts_with("bindata/") {
                    history += 1;
                }
                if !(name.ends_with(".xml") || name.ends_with(".hpf")) {
                    continue;
                }
                let xml = package.read_entry_bounded(&entry.name, MAX_SWEEP_BYTES)?;
                let found = xml_name_locations(&xml)?;
                memos += found.0;
                authors += found.1;
                history += found.2;
            }
        }
    }
    memos = memos.max(hwp_model::memo::memos(doc).len());
    Ok([
        ("memos", memos),
        ("track_change_authors", authors),
        ("document_history", history),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .collect())
}

/// `(memos, change-tracking authors)` in the stored records of `/DocInfo` and the body sections,
/// whose names match in any letter case. Every byte must belong to a complete record, and
/// compressed data must end as [`inflate_to_end`] expects. `limit` bounds the total size. The
/// `/ViewText/` sections of a distribution document are decrypted first.
///
/// The memo count is the largest of three counts, so a memo counts when part of it is missing or
/// cannot be decoded: memo commands, `%%me` controls and `MEMO_LIST` bodies. Genuine memo files
/// hold one body per command.
fn stored_names(
    container: &mut hwp5::Hwp5Container,
    limit: u64,
) -> hwp5::error::Result<(usize, usize)> {
    use hwp5::record::tag;
    let distribution = container.file_header().is_distribution();
    let compressed = container.file_header().is_compressed();
    let (mut remaining, mut commands, mut controls) = (limit, 0, 0);
    let (mut bodies, mut authors) = (0, 0);
    for stream in container.list_streams() {
        let path = stream.path;
        let name = path.to_ascii_lowercase();
        if name != "/docinfo" && !name.starts_with("/bodytext/") && !name.starts_with("/viewtext/")
        {
            continue;
        }
        let mut records = container.read_stream_raw_bounded(&path, remaining)?;
        let mut block = 1;
        if distribution && name.starts_with("/viewtext/") {
            records = hwp5::distdoc::decrypt_view_text_section_bounded(&records, false, remaining)?;
            block = 16;
        }
        if compressed {
            records = inflate_to_end(&records, &path, block, remaining)?;
        }
        remaining = remaining.saturating_sub(records.len() as u64);
        commands += stored_memo_fields(&records);
        let mut reader = hwp5::codec::ByteReader::new(&records);
        while !reader.is_empty() {
            let header = hwp5::record::RecordHeader::decode(&mut reader)?;
            let data = reader.read_bytes(header.size as usize)?;
            match header.tag {
                tag::CTRL_HEADER if data.starts_with(b"em%%") => controls += 1,
                tag::MEMO_LIST => bodies += 1,
                tag::TRACK_CHANGE_AUTHOR => authors += 1,
                _ => {}
            }
        }
    }
    Ok((commands.max(controls).max(bodies), authors))
}

/// Inflates a record stream. The decoder refuses data without a final block but ignores what
/// follows one, so anything there that genuine files do not have is refused: they have nothing,
/// the CRC-32 and size of the records, or zeros. The CRC-32 and the size each start at a multiple
/// of `block`, after zeros: 16 in a decrypted `/ViewText/` section, otherwise 1.
fn inflate_to_end(
    raw: &[u8],
    path: &str,
    block: usize,
    limit: u64,
) -> hwp5::error::Result<Vec<u8>> {
    let records = hwp5::codec::decompress_bounded(raw, path, limit)?;
    let mut decoder = flate2::bufread::DeflateDecoder::new(raw);
    std::io::copy(&mut decoder, &mut std::io::sink())?;
    let rest = decoder.into_inner();
    let mut crc = flate2::Crc::new();
    crc.update(&records);
    let start = raw.len() - rest.len();
    let mut end = Vec::new();
    for value in [crc.sum(), crc.amount()] {
        end.resize((start + end.len()).next_multiple_of(block) - start, 0);
        end.extend(value.to_le_bytes());
    }
    let rest = rest.strip_prefix(&end[..]).unwrap_or(rest);
    if rest.iter().any(|byte| *byte != 0) {
        return Err(hwp5::Hwp5Error::MalformedRecord(format!(
            "{path} 압축 데이터 뒤에 알 수 없는 바이트가 있습니다"
        )));
    }
    Ok(records)
}

/// Memo fields in stored HWP5 record bytes: a `%unk` or `%%me` control id (stored reversed),
/// attributes (4), extra (1), length (2), then a Command that starts with `MEMO/`.
fn stored_memo_fields(bytes: &[u8]) -> usize {
    let command: Vec<u8> = "MEMO/".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let field = 11 + command.len();
    bytes
        .windows(field)
        .filter(|w| matches!(&w[..4], b"knu%" | b"em%%") && w[11..] == command[..])
        .count()
}

/// Most `<` and `=` bytes in one part, together: about three times the largest count in local
/// files. roxmltree reserves memory for a node for each `<` and an attribute for each `=` before
/// it parses, so its own node limit comes too late.
const MAX_XML_MARKUP: usize = 4_000_000;

pub(crate) fn parse_bounded_hwpx_xml(
    xml: &[u8],
) -> anyhow::Result<resvg::usvg::roxmltree::Document<'_>> {
    let markup = xml.iter().filter(|byte| b"<=".contains(byte)).count();
    anyhow::ensure!(markup <= MAX_XML_MARKUP, "too much markup");
    hwp_cli::certification::preflight_hwpx_xml("", xml, &mut 0)?;
    Ok(resvg::usvg::roxmltree::Document::parse(
        std::str::from_utf8(xml)?,
    )?)
}

/// `(memo fields, change-tracking authors, history elements)` in one package XML part. The
/// author name also matches Hancom's `trackchage` spelling of its change-tracking settings.
/// History elements are matched by namespace. Hancom files declare
/// `http://www.hancom.co.kr/hwpml/2011/history`; any namespace ending in `/history` counts, so
/// an unknown version is refused rather than missed.
///
/// The part must be one complete UTF-8 document. A strict parser checks that, not the tolerant
/// one the document reader uses, because in an incomplete or malformed document the two can
/// disagree about which elements and values there are. It also resolves character references and
/// namespaces, and refuses a DTD. It accepts a misplaced XML declaration with a line break or tab
/// after `<?xml` as a processing instruction, so that is refused here. It also recurses into each
/// nested element without a limit, so the preflight bounds the depth first; every thread that
/// runs this command has a `WORKER_STACK_BYTES` stack, which is enough. Both parsers end every
/// tag, comment, CDATA section and processing instruction at the same byte up to the first error
/// in the strict one, so they see the same depth.
fn xml_name_locations(xml: &[u8]) -> anyhow::Result<(usize, usize, usize)> {
    let document = parse_bounded_hwpx_xml(xml)?;
    let mut found = (0, 0, 0);
    for node in document.descendants() {
        let declaration = node
            .pi()
            .is_some_and(|pi| pi.target.eq_ignore_ascii_case("xml"));
        anyhow::ensure!(!declaration, "misplaced declaration");
        if !node.is_element() {
            continue;
        }
        let name = node.tag_name();
        let local = name.name().to_ascii_lowercase();
        let memo = node
            .attributes()
            .any(|a| a.name() == "type" && a.value().eq_ignore_ascii_case("MEMO"));
        found.0 += usize::from(memo && local == "fieldbegin");
        found.1 += usize::from(local.starts_with("trackch") && local.ends_with("author"));
        found.2 += usize::from(name.namespace().is_some_and(|ns| ns.ends_with("/history")));
    }
    Ok(found)
}

pub(crate) fn write_masked(
    source: &Path,
    original: &hwp_model::Document,
    doc: &hwp_model::Document,
    staged: &Path,
    format: FileFormat,
) -> anyhow::Result<()> {
    match format {
        FileFormat::Hwp5 => {
            // The source-preserving HWP5 rewrite regenerates /PrvText (and /PrvImage when it can
            // render) whenever a section changed, which masking always does.
            let report = crate::commands::convert::write_hwp_preserving_source(
                source, original, doc, staged, true, false,
            )
            .map_err(|error| DocumentPhase::Write.refusal(error))?;
            crate::commands::reject_preservation_loss("redact", &report.preservation)
                .map_err(|error| safe_diagnostic(error.to_string()))?;
            reject_stale_hwp_preview_image(source, staged)?;
        }
        FileFormat::Hwpx => {
            let parent = staged.parent().context("임시 출력 작업공간이 없습니다")?;
            let body = parent.join(".hwp-redact-body.hwpx");
            let result = (|| -> anyhow::Result<()> {
                let report =
                    crate::commands::edit::write_hwpx_surgical(source, original, doc, &body, None)
                        .map_err(|error| DocumentPhase::Write.refusal(error))?;
                crate::commands::reject_preservation_loss("redact", &report.preservation)
                    .map_err(|error| safe_diagnostic(error.to_string()))?;
                // Package surgery raw-copies Preview/, so both previews are regenerated here.
                let image = preview_image(doc);
                let done = hwpx::patch::replace_previews(
                    &body,
                    staged,
                    &doc.plain_text(),
                    image.as_deref(),
                )
                .map_err(|error| DocumentPhase::Write.refusal(error.into()))?;
                if original.hwpx_preview_image.is_some() && !done.image {
                    bail_safe!(
                        "redact: 미리보기 이미지(Preview/PrvImage.png)를 다시 만들 수 없어 출력을 게시하지 않습니다 (HWP_FONT_DIR 확인)"
                    );
                }
                Ok(())
            })();
            let _ = std::fs::remove_file(&body);
            result?;
        }
    }
    Ok(())
}

/// An HWP5 `/PrvImage` copied unchanged from the source still shows the unmasked first page.
fn reject_stale_hwp_preview_image(source: &Path, staged: &Path) -> anyhow::Result<()> {
    let read = |path: &Path| -> anyhow::Result<Option<Vec<u8>>> {
        let mut container = hwp5::Hwp5Container::open(path)?;
        if !container
            .list_streams()
            .iter()
            .any(|stream| stream.path == "/PrvImage")
        {
            return Ok(None);
        }
        Ok(Some(container.read_stream_raw_bounded(
            "/PrvImage",
            MAX_PREVIEW_BYTES * 4,
        )?))
    };
    let before = read(source).map_err(|error| DocumentPhase::Read.refusal(error))?;
    let after = read(staged).map_err(|error| DocumentPhase::Verify.refusal(error))?;
    if let (Some(before), Some(after)) = (before, after)
        && before == after
    {
        bail_safe!(
            "redact: 미리보기 이미지(/PrvImage)를 다시 만들 수 없어 출력을 게시하지 않습니다 (HWP_FONT_DIR 확인)"
        );
    }
    Ok(())
}

/// Largest single stream or entry the final sweep inflates.
pub(crate) const MAX_SWEEP_BYTES: u64 = hwp_cli::certification::MAX_INPUT_BYTES;

/// How many masked original values survive anywhere in a staged output: every HWP5 stream (as
/// stored and inflated), every HWPX package entry (inflated by the zip reader) and the raw file
/// bytes, which for HWP5 include any unallocated sector. UTF-8 and UTF-16LE are both searched.
fn originals_in_file(
    staged: &Path,
    format: FileFormat,
    outcome: &RedactOutcome,
) -> anyhow::Result<usize> {
    let mut blobs: Vec<Vec<u8>> = vec![std::fs::read(staged)?];
    match format {
        FileFormat::Hwp5 => {
            for (_, bytes) in hwp5::container::all_stream_bytes(staged, MAX_SWEEP_BYTES)? {
                blobs.push(bytes);
            }
        }
        FileFormat::Hwpx => {
            let mut package = hwpx::HwpxPackage::open(staged)?;
            for entry in package.entries()? {
                blobs.push(package.read_entry_bounded(&entry.name, MAX_SWEEP_BYTES)?);
            }
        }
    }
    let views: Vec<&[u8]> = blobs.iter().map(Vec::as_slice).collect();
    Ok(outcome.originals_present_in_bytes(&views))
}

fn decode_utf16le(raw: &[u8]) -> String {
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

/// The preview text of a written file, decoded as the readers do.
pub(crate) fn read_preview(path: &Path, format: FileFormat) -> anyhow::Result<String> {
    Ok(match format {
        FileFormat::Hwp5 => {
            let mut container = hwp5::Hwp5Container::open(path)?;
            if !container
                .list_streams()
                .iter()
                .any(|stream| stream.path == "/PrvText")
            {
                return Ok(String::new());
            }
            decode_utf16le(&container.read_stream_raw_bounded("/PrvText", MAX_PREVIEW_BYTES)?)
        }
        FileFormat::Hwpx => {
            let mut package = hwpx::HwpxPackage::open(path)?;
            if !package
                .entries()?
                .iter()
                .any(|entry| entry.name == "Preview/PrvText.txt")
            {
                return Ok(String::new());
            }
            let raw = package.read_entry_bounded("Preview/PrvText.txt", MAX_PREVIEW_BYTES)?;
            match String::from_utf8(raw) {
                Ok(text) => text,
                Err(error) => decode_utf16le(error.as_bytes()),
            }
        }
    })
}

/// Verification results, filled by the staged verifier.
#[derive(Default, Clone, Copy)]
struct Verification {
    body: Option<usize>,
    preview: Option<usize>,
    originals_absent: Option<bool>,
    metadata: Option<bool>,
}

fn report_json(
    request: &RedactRequest<'_>,
    format: FileFormat,
    outcome: &RedactOutcome,
    metadata: Option<&MetadataOutcome>,
    locations: &NameLocations,
    verification: &Verification,
) -> Value {
    let counts: BTreeMap<&'static str, usize> = outcome
        .counts()
        .into_iter()
        .map(|(category, n)| (category.as_str(), n))
        .collect();
    let total: usize = counts.values().sum();
    let hits: Vec<Value> = outcome
        .hits
        .iter()
        .map(|hit| {
            let mut value = json!({
                "category": hit.category.as_str(),
                "kind": hit.segment.kind.as_str(),
                "path": hit.segment.path,
                "paragraph_id": hit.segment.paragraph_id,
                "start": hit.start,
                "end": hit.end,
            });
            if let Some(index) = hit.segment.table_index {
                value["table_index"] = json!(index);
            }
            if let Some(row) = hit.segment.row {
                value["row"] = json!(row);
            }
            if let Some(col) = hit.segment.col {
                value["col"] = json!(col);
            }
            value
        })
        .collect();
    let mut notes = Vec::new();
    if outcome.has_images {
        notes.push("images_not_inspected");
    }
    if request.metadata == MetadataMode::Only {
        notes.push("content_not_scanned");
    }
    if metadata.is_none() {
        notes.push("metadata_not_scrubbed");
    }
    let detectors: Vec<&'static str> = request
        .options
        .detectors
        .categories()
        .iter()
        .map(|category: &Category| category.as_str())
        .collect();
    let mut report = json!({
        "schema_version": "1.0",
        "contract": "hwp-redact-report-v1",
        "input_format": ext(format),
        "output_format": ext(format),
        "dry_run": request.dry_run,
        "detectors": detectors,
        "strict_accounts": request.options.strict_accounts,
        "counts": counts,
        "total": total,
        "hits": hits,
        "raw_record_hits": outcome.raw_counts.values().sum::<usize>(),
        "verification": {
            "body_rescan": verification.body,
            "preview_rescan": verification.preview,
            "originals_absent": verification.originals_absent,
        },
        "notes": notes,
    });
    if let Some(metadata) = metadata {
        let masked: BTreeMap<_, BTreeMap<_, _>> = metadata
            .masked
            .iter()
            .map(|(property, counts)| {
                let counts = counts.iter().map(|(c, n)| (c.as_str(), n)).collect();
                (property, counts)
            })
            .collect();
        report["metadata"] = json!({
            "cleared": metadata.cleared,
            "masked": masked,
            "refused_locations": locations,
            "verified": verification.metadata,
        });
    }
    report
}

/// Writes `--report`, or prints the report to stdout on `--dry-run` without `--report`. The callers
/// keep the text of a failure only, so the advice for a path that is too long is part of it (#1072).
fn emit(request: &RedactRequest<'_>, report: &Value) -> anyhow::Result<()> {
    write_report(request, report).map_err(|error| {
        if super::output::staging_name_too_long(&error) {
            return error.context(
                "경로가 너무 깁니다. --report에 더 짧은 파일 이름이나 디렉터리를 지정하세요",
            );
        }
        error
    })
}

fn write_report(request: &RedactRequest<'_>, report: &Value) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec_pretty(report)?;
    if let Some(path) = request.report {
        crate::commands::output::reject_report_over_published(
            "--report",
            path,
            &[("-o", request.output)],
        )?;
        crate::commands::output::write_validated(
            crate::commands::output::Emitted::Other,
            path,
            None,
            |staged| {
                std::fs::write(staged, &bytes)?;
                Ok(())
            },
            |staged, _| {
                if std::fs::read(staged)? != bytes {
                    anyhow::bail!("redact 보고서 검증 중 바이트 불일치");
                }
                Ok(())
            },
        )?;
        // The pre-write check protects an already published document. A dry
        // run or refusal can instead create the first file under both names.
        crate::commands::output::withdraw_report_on_output(
            ("--report", "-o"),
            path,
            request.output,
        )?;
    } else if request.dry_run && request.print_dry_run_report {
        println!("{}", String::from_utf8(bytes)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn redact_verify_retains_the_bounded_semantic_counts() {
        let expected = hwp_convert::from_markdown(
            "Private first paragraph

Other paragraph",
        );
        let actual = hwp_convert::from_markdown("One paragraph");
        let mismatch = super::super::edit::verify_loaded_output(
            std::path::Path::new("staged.hwpx"),
            &actual,
            &expected,
            None,
        )
        .unwrap_err();
        let diagnostic = super::DocumentPhase::Verify.refusal(mismatch).to_string();
        assert!(diagnostic.contains("paragraphs"), "{diagnostic}");
        assert!(!diagnostic.contains("Private"), "{diagnostic}");
    }

    /// #1072: a file in the private directory has a longer path than the directory.
    #[test]
    fn redact_says_that_a_path_is_too_long_wherever_it_fails() {
        let io = || std::fs::metadata("n".repeat(300)).unwrap_err();
        for error in [anyhow::Error::from(io()), hwpx::HwpxError::Io(io()).into()] {
            if !super::super::output::staging_name_too_long(&error) {
                continue; // Windows can report such a name as another error.
            }
            for phase in [super::DocumentPhase::Boundary, super::DocumentPhase::Write] {
                let error = error
                    .chain()
                    .last()
                    .unwrap()
                    .downcast_ref::<std::io::Error>();
                let code = error.unwrap().raw_os_error().unwrap();
                let error = std::io::Error::from_raw_os_error(code);
                let diagnostic = phase.refusal(hwpx::HwpxError::Io(error).into()).to_string();
                assert!(
                    diagnostic.contains("더 짧은 파일 이름이나 디렉터리"),
                    "{diagnostic}"
                );
            }
        }
    }

    #[test]
    fn redact_decoder_io_cause_keeps_the_document_diagnostic() {
        let decoder_error = hwp5::Hwp5Error::Decompress {
            stream: "/PrivatePart".into(),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        };
        let diagnostic = super::DocumentPhase::Read
            .refusal(decoder_error.into())
            .to_string();
        assert!(
            diagnostic.contains("입력 문서를 읽을 수 없습니다"),
            "{diagnostic}"
        );
        assert!(!diagnostic.contains("PrivatePart"), "{diagnostic}");
    }

    #[test]
    fn redact_writer_diagnostic_keeps_the_io_kind_without_the_path() {
        use std::io::{Error, ErrorKind};

        let cause = Error::new(ErrorKind::StorageFull, "Custom/PrivatePart.xml");
        let error = super::DocumentPhase::Write.refusal(cause.into());
        assert_eq!(
            error.downcast_ref::<Error>().map(Error::kind),
            Some(ErrorKind::StorageFull)
        );
        assert!(error.to_string().contains("공간을 확보한 뒤"));
        assert!(!error.to_string().contains("PrivatePart"));
    }

    #[test]
    fn redact_keeps_the_mcp_read_limit_message_through_the_boundary() {
        let limit = hwp5::Hwp5Error::DocumentReadPolicyLimit {
            message: "MCP 서비스의 HWP5 읽기 한도".into(),
        };
        let read = super::DocumentPhase::Read.refusal(anyhow::Error::new(limit));
        let message = super::DocumentPhase::Boundary.refusal(read).to_string();
        assert_eq!(message, "MCP 서비스의 HWP5 읽기 한도");
    }

    #[test]
    fn redact_sanitizer_drops_hwp_stream_and_unknown_error_text() {
        let stream = hwp5::Hwp5Error::StreamNotFound("/Custom/PrivatePart".into());
        for (phase, error) in [
            (super::DocumentPhase::Read, anyhow::Error::new(stream)),
            (super::DocumentPhase::Verify, anyhow::anyhow!("PrivatePart")),
        ] {
            let message = format!("{:#}", phase.refusal(error));
            assert!(message.contains("한컴에서 사본을 다시 저장"), "{message}");
            assert!(!message.contains("PrivatePart"), "{message}");
        }
    }

    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn memo_field(id: &[u8; 4]) -> Vec<u8> {
        let mut record = vec![0xff; 3];
        record.extend_from_slice(id);
        record.extend_from_slice(&[0; 5]);
        record.extend_from_slice(&9u16.to_le_bytes());
        record.extend(utf16("MEMO/1/2/"));
        record
    }

    #[test]
    fn a_stored_memo_field_counts_and_the_same_text_does_not() {
        for id in [b"knu%", b"em%%"] {
            assert_eq!(stored_memo_fields(&memo_field(id)), 1);
        }
        assert_eq!(stored_memo_fields(&utf16("knu% 본문의 MEMO/1/2/")), 0);
    }

    /// Guards what the decoder already does: this data holds every byte but has no final block.
    #[test]
    fn compressed_records_without_a_final_block_are_refused() {
        let stored = |last: u8| [&[last, 3, 0, 0xfc, 0xff], &b"abc"[..]].concat();
        assert_eq!(inflate_to_end(&stored(1), "", 1, 3).unwrap(), b"abc");
        assert!(inflate_to_end(&stored(0), "", 1, 3).is_err());
    }

    #[test]
    fn stored_names_bounds_the_record_streams_together_and_reads_nothing_else() {
        let path = std::env::temp_dir().join(format!(
            "hwp-cli-redact-stored-names-{}.hwp",
            std::process::id()
        ));
        let mut doc = hwp_convert::from_markdown("본문 문단");
        let mut second = doc.sections[0].clone();
        let memo = |data: &[u8]| hwp_model::OpaqueRecord {
            tag: hwp5::record::tag::MEMO_LIST,
            data: data.to_vec(),
            children: Vec::new(),
        };
        // A memo body in each section, and three fields in a record the model does not parse:
        // the larger count is the number of memos.
        for section in [&mut doc.sections[0], &mut second] {
            let last = section.paragraphs.last_mut().unwrap();
            last.extras.push(memo(&1u32.to_le_bytes()));
        }
        let last = second.paragraphs.last_mut().unwrap();
        last.extras.push(hwp_model::OpaqueRecord {
            tag: 0x3fe,
            data: memo_field(b"knu%").repeat(3),
            children: Vec::new(),
        });
        doc.sections.push(second);
        hwp5::write_document(&doc, &path, &hwp5::WriteOptions::default()).unwrap();

        let mut container = hwp5::Hwp5Container::open(&path).unwrap();
        let sizes: Vec<u64> = container
            .body_sections()
            .iter()
            .chain([&"/DocInfo".to_string()])
            .map(|section| container.read_record_stream(section).unwrap().len() as u64)
            .collect();
        drop(container);
        let total: u64 = sizes.iter().sum();
        assert!(sizes.len() == 3 && sizes.iter().all(|size| *size < total - 1));
        // Larger than the whole limit, so reading it would fail.
        let mut cfb = cfb::open_rw(&path).unwrap();
        if !cfb.exists("/BinData") {
            cfb.create_storage("/BinData").unwrap();
        }
        let unrelated = vec![0u8; total as usize * 2];
        std::io::Write::write_all(
            &mut cfb.create_stream("/BinData/BIN9999.png").unwrap(),
            &unrelated,
        )
        .unwrap();
        cfb.flush().unwrap();
        drop(cfb);

        let mut container = hwp5::Hwp5Container::open(&path).unwrap();
        let within = stored_names(&mut container, total);
        let over = stored_names(&mut container, total - 1);
        drop(container);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(within.unwrap(), (3, 0));
        assert!(matches!(
            over,
            Err(hwp5::Hwp5Error::ResourceLimitExceeded { .. })
        ));
    }

    #[test]
    fn package_name_locations_come_from_elements_not_text() {
        let found = |xml: &str| xml_name_locations(xml.as_bytes()).unwrap();
        assert_eq!(
            found(
                r#"<a xmlns:hp="urn:p"><hp:fieldBegin id="1" type="MEMO"/><hp:fieldBegin type='MEMO'></hp:fieldBegin></a>"#
            ),
            (2, 0, 0)
        );
        assert_eq!(
            found(
                r#"<a xmlns:hh="urn:h"><hh:trackChangeAuthor name="x"/><hh:trackchageAuthor/></a>"#
            ),
            (0, 2, 0)
        );
        // History is matched by namespace, whatever the prefix. A declaration alone is not
        // history: genuine files declare the namespace without using it.
        for (xml, history) in [
            (
                r#"<a xmlns:hhs="http://www.hancom.co.kr/hwpml/2011/history"><hhs:entry/></a>"#,
                1,
            ),
            (
                r#"<a xmlns:x="http://www.hancom.co.kr/hwpml/2011/history"><x:entry/></a>"#,
                1,
            ),
            (
                r#"<entry xmlns="http://www.hancom.co.kr/hwpml/2011/history"/>"#,
                1,
            ),
            (r#"<a xmlns:hhs="urn:other"><hhs:entry/></a>"#, 0),
            (
                r#"<a xmlns:hhs="http://www.hancom.co.kr/hwpml/2011/history"><b/></a>"#,
                0,
            ),
        ] {
            assert_eq!(found(xml), (0, 0, history), "{xml}");
        }
        // Genuine files hold this settings element without any author.
        assert_eq!(
            found(
                r#"<a xmlns:hh="urn:h" xmlns:hp="urn:p"><hh:trackchageConfig flags="56"/><hh:trackChangeAuthors itemCnt="0"/><hp:fieldBegin type="HYPERLINK"/>type="MEMO" trackChangeAuthor</a>"#
            ),
            (0, 0, 0)
        );
        assert!(xml_name_locations(b"<a></b>").is_err());
        // Allowed around and inside the root element.
        assert_eq!(
            found(
                "\u{feff}<?xml version=\"1.0\"?>\n<!--c--><a b=\"&lt;&#65;\">&amp;&#x41;<![CDATA[<]]></a>\n<?p i?>"
            ),
            (0, 0, 0)
        );
        // Each of these alone is not one complete document.
        for xml in [
            "",
            "<!--c-->",
            "<a><b/>",
            "<a/><a/>",
            "<a/><a></a>",
            "<a></a>x",
            "x<a/>",
            "<a/><![CDATA[x]]>",
            "<a/>&amp;",
            "<a>&m;</a>",
            r#"<a b="&m;"/>"#,
            r#"<a b="<"/>"#,
            "<!DOCTYPE a><a/>",
            "<a>\0</a>",
        ] {
            assert!(xml_name_locations(xml.as_bytes()).is_err(), "{xml:?}");
        }
        let accepted: Vec<&str> = [
            "<a/><?xml version=\"1.0\"?>",
            "<a/><?xml\nversion=\"1.0\"?>",
            "<a><?xml version=\"1.0\"?></a>",
            "<?xml version=\"1.0\"?><?xml version=\"1.0\"?><a/>",
            "<!--c--><?xml version=\"1.0\"?><a/>",
            "<a>]]></a>",
            "<a>\u{1}</a>",
            "<a>&#1;</a>",
            "<a p:b=\"\"/>",
            "<a b=\"\"c=\"\"/>",
            "<1/>",
            "<!-- -- --><a/>",
        ]
        .into_iter()
        .filter(|xml| xml_name_locations(xml.as_bytes()).is_ok())
        .collect();
        assert_eq!(accepted, Vec::<&str>::new());
        assert!(xml_name_locations(b"<a>\xb0\xa1</a>").is_err());
        // A debug build needs more stack for this than a test thread has.
        let deepest = || {
            let nested = |n| "<a>".repeat(n) + &"</a>".repeat(n);
            assert_eq!(found(&nested(128)), (0, 0, 0));
            assert!(xml_name_locations(nested(129).as_bytes()).is_err());
        };
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(crate::WORKER_STACK_BYTES)
                .spawn_scoped(scope, deepest)
                .unwrap();
        });
        // The two tags hold a `<` each.
        let markup = |n| format!("<a>{}</a>", "=".repeat(n));
        assert_eq!(found(&markup(MAX_XML_MARKUP - 2)), (0, 0, 0));
        assert!(xml_name_locations(markup(MAX_XML_MARKUP - 1).as_bytes()).is_err());
    }
}
