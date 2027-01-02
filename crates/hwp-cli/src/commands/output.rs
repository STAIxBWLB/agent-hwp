//! Shared transaction layer for CLI file output.
//!
//! Writers first write into a private workspace beside the final path. Only after writing
//! and verification both succeed is the final path replaced, preserving existing output on failure.

use std::fs;
use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use anyhow::Context as _;
use sha2::{Digest as _, Sha256};

use super::covered_row_repair::{
    Language, RepairFacts, RepairInput, RepairOperation, covered_row_repair,
};

static STAGING_SEQUENCE: AtomicU64 = AtomicU64::new(0);

const ALIAS_PROBE_CONTEXT: &str = "output_alias_probe 실패: 출력 별칭 검사에 필요한 파일 상태를 읽지 못했습니다. 출력을 게시하지 않았습니다. 출력 디렉터리의 읽기·쓰기 권한과 디스크 여유 공간을 확인한 뒤 다시 실행하세요";

/// A filesystem-only diagnostic from the staging transaction. Callback errors and the
/// in-place document protection probe do not receive this marker.
#[derive(Debug)]
pub(super) struct PathOutputFailure(anyhow::Error);

impl PathOutputFailure {
    pub(super) fn diagnostic(&self) -> String {
        format!("{:#}", self.0)
    }
}

impl std::fmt::Display for PathOutputFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, formatter)
    }
}

impl std::error::Error for PathOutputFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        // Display already writes the wrapped error's outer message.
        self.0.chain().nth(1)
    }
}

/// Whether a path was too long for the file system. `runtime::report_failure` gives the advice for
/// every command; a command that knows the option that took the name can add it.
pub(crate) fn staging_name_too_long(error: &anyhow::Error) -> bool {
    let error = error
        .downcast_ref::<PathOutputFailure>()
        .map_or(error, |failure| &failure.0);
    hwp_cli::path_length::caused(error)
}

pub(super) fn workspace_failure(error: std::io::Error, workspace: PathBuf) -> anyhow::Error {
    // Windows reports some paths that are too long as missing.
    let missing = cfg!(windows)
        && error.kind() == std::io::ErrorKind::NotFound
        && workspace.parent().is_some_and(Path::is_dir);
    let error = if missing {
        hwpx::long_name::mark(error)
    } else {
        hwpx::long_name::explain(error, &workspace)
    };
    let what = if hwp_cli::path_length::is_length_error(&error) {
        "출력 파일 옆에 만들 임시 작업공간의 이름이나 경로가 너무 깁니다"
    } else {
        "출력 파일 옆에 임시 작업공간을 만들 수 없습니다"
    };
    anyhow::Error::new(error).context(format!("{what}: {}", workspace.display()))
}

/// Writes a temporary file beside `destination`, retaining its extension, verifies it, then publishes.
///
/// `input` is used only to check safe in-place input/output use and aliases.
/// Direct paths to the same regular file (`file`, `./file`, absolute paths) are allowed, but
/// symlink and hard-link aliases are refused because the directory entry to replace is ambiguous.
pub(crate) fn write_validated<T>(
    emitted: Emitted,
    destination: &Path,
    input: Option<&Path>,
    writer: impl FnOnce(&Path) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<T> {
    let mut staged = StagedOutput::new(emitted, destination, input)?;
    let value = writer(staged.path())?;
    staged.sync_file().map_err(PathOutputFailure)?;
    verifier(staged.path(), &value)
        .with_context(|| format!("출력 검증 실패 (대상: {})", destination.display()))?;
    // The verifier is read-only by contract. Sync again immediately before publication so an
    // accidental violation still leaves every byte synchronized before rename.
    staged.sync_file().map_err(PathOutputFailure)?;
    if let Some(warning) = staged.publish().map_err(PathOutputFailure)? {
        eprintln!("경고: {warning}");
    }
    Ok(value)
}

/// Publish the paper and its optional caption record with one rollback boundary.
pub(super) fn write_paper<T>(
    emitted: Emitted,
    destination: &Path,
    record: Option<(&Path, super::paper_captions::Record)>,
    writer: impl FnOnce(&Path) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<T> {
    let Some((path, record)) = record else {
        return write_validated(emitted, destination, None, writer, verifier);
    };
    let mut staged = [
        StagedOutput::new(emitted, destination, None)?,
        StagedOutput::new(Emitted::Other, path, None)?,
    ];
    record.stage(path, staged[1].path())?;
    let value = writer(staged[0].path())?;
    staged[0].sync_file().map_err(PathOutputFailure)?;
    verifier(staged[0].path(), &value)
        .with_context(|| format!("출력 검증 실패 (대상: {})", destination.display()))?;
    if let Some(warning) = publish_output_set(&mut staged, &[], |_| Ok(()))? {
        eprintln!("경고: {warning}");
    }
    Ok(value)
}

/// Run the same private sibling staging and verification path as
/// [`write_validated`] but discard the verified stage instead of publishing it.
/// Used by dry-run commands that must prove the real writer/package path.
pub(crate) fn validate_without_publish<T>(
    emitted: Emitted,
    destination: &Path,
    input: Option<&Path>,
    writer: impl FnOnce(&Path) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<T> {
    let staged = StagedOutput::new(emitted, destination, input)?;
    let value = writer(staged.path())?;
    staged.sync_file().map_err(PathOutputFailure)?;
    verifier(staged.path(), &value)
        .with_context(|| format!("dry-run 출력 검증 실패 (대상: {})", destination.display()))?;
    staged.sync_file().map_err(PathOutputFailure)?;
    Ok(value)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SnapshotOutputMode {
    PlanOnly,
    ValidateOnly,
    Publish,
}

/// Copy an immutable command input into the same private transaction that owns
/// the final destination snapshot. `writer` sees only the copied input and the
/// private output path; hash, validation, and publish therefore share one
/// source snapshot and one command-start destination baseline.
pub(crate) fn write_with_private_input_snapshot<T>(
    emitted: Emitted,
    destination: &Path,
    input: &Path,
    max_bytes: u64,
    mode: SnapshotOutputMode,
    writer: impl FnOnce(&Path, &Path, &str) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<(String, T)> {
    write_with_checked_input_snapshot(
        emitted,
        destination,
        input,
        max_bytes,
        |_| Ok(()),
        mode,
        writer,
        verifier,
    )
}

/// [`write_with_private_input_snapshot`] that runs `check` on the opened input before any byte is
/// copied, so an input the command cannot take is refused without a private copy.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_with_checked_input_snapshot<T>(
    emitted: Emitted,
    destination: &Path,
    input: &Path,
    max_bytes: u64,
    check: impl FnOnce(&mut fs::File) -> anyhow::Result<()>,
    mode: SnapshotOutputMode,
    writer: impl FnOnce(&Path, &Path, &str) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<(String, T)> {
    let mut staged = StagedOutput::new(emitted, destination, Some(input))?;
    let (snapshot_path, hash) =
        copy_checked_input_snapshot(input, max_bytes, &staged.workspace, check)
            .map_err(PathOutputFailure)?;
    let value = writer(&snapshot_path, staged.path(), &hash)?;
    if mode != SnapshotOutputMode::PlanOnly {
        staged.sync_file().map_err(PathOutputFailure)?;
        verifier(staged.path(), &value).with_context(|| {
            format!(
                "snapshot 기반 출력 검증 실패 (대상: {})",
                destination.display()
            )
        })?;
        staged.sync_file().map_err(PathOutputFailure)?;
    }
    if mode == SnapshotOutputMode::Publish
        && let Some(warning) = staged.publish().map_err(PathOutputFailure)?
    {
        eprintln!("경고: {warning}");
    }
    Ok((hash, value))
}

/// Pass a read-only command one private snapshot and the digest of the same bytes.
pub(crate) fn read_private_input_snapshot<T>(
    input: &Path,
    reader: impl FnOnce(&Path, &str) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let workspace = StagedOutput::create_workspace(
        Emitted::Other,
        &std::env::temp_dir().join("ahwp-input"),
        DestinationSnapshot::Missing,
    )?;
    let (snapshot, hash) = copy_input_snapshot(input, u64::MAX, &workspace.workspace)?;
    reader(&snapshot, &hash)
}

/// Snapshot-bound multi-file counterpart of the single-output transaction.
/// `first` is the format of the first entry; the others are reports.
/// The first entry supplies the native stage; false entries are verified but not published.
/// Additional immutable inputs include reviewed operation files read before this transaction.
pub(crate) fn write_snapshot_output_set<T>(
    first: Emitted,
    input: &Path,
    additional_immutable_inputs: &[&Path],
    max_bytes: u64,
    destinations: &[(PathBuf, bool)],
    writer: impl FnOnce(&Path, &[PathBuf], &str) -> anyhow::Result<T>,
) -> anyhow::Result<(String, T)> {
    if destinations.is_empty() || !destinations.iter().any(|(_, publish)| *publish) {
        anyhow::bail!("게시할 출력이 없습니다. native 출력 또는 receipt 경로를 지정하세요");
    }
    for (index, (destination, _)) in destinations.iter().enumerate() {
        let mut inputs = vec![input];
        inputs.extend_from_slice(additional_immutable_inputs);
        inputs.extend(destinations[..index].iter().map(|(path, _)| path.as_path()));
        reject_output_aliases(destination, &inputs)?;
    }
    let mut staged = destinations
        .iter()
        .enumerate()
        .map(|(index, (destination, _))| {
            let emitted = if index == 0 { first } else { Emitted::Other };
            StagedOutput::new(emitted, destination, Some(input))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let (snapshot, hash) = copy_input_snapshot(input, max_bytes, &staged[0].workspace)?;
    let paths: Vec<_> = staged
        .iter()
        .map(|output| output.path().to_owned())
        .collect();
    let value = writer(&snapshot, &paths, &hash)?;
    for output in &staged {
        output.sync_file()?;
        recheck_destination(&output.destination, &output.snapshot)?;
    }
    // Probe spellings inside the existing private stages on the actual destination volume.
    // This reserves even a non-published dry-run native path against case/Unicode aliases;
    // publish_output_set's final identity checks still protect the real replacing renames.
    for (index, output) in staged.iter().enumerate() {
        let parent = output
            .destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent_identity = FileIdentity::from_metadata(
            &fs::metadata(parent).context(ALIAS_PROBE_CONTEXT)?,
            parent,
        )?;
        let stage_identity = FileIdentity::from_metadata(
            &fs::metadata(output.path()).context(ALIAS_PROBE_CONTEXT)?,
            output.path(),
        )?;
        for later in &staged[index + 1..] {
            let later_parent = later
                .destination
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            if !parent_identity.same_file(&FileIdentity::from_metadata(
                &fs::metadata(later_parent).context(ALIAS_PROBE_CONTEXT)?,
                later_parent,
            )?) {
                continue;
            }
            let probe = output.workspace.join(
                later
                    .destination
                    .file_name()
                    .context("출력 파일 이름이 없습니다. 파일 경로를 지정하세요")?,
            );
            match fs::metadata(&probe) {
                Ok(metadata)
                    if stage_identity
                        .same_file(&FileIdentity::from_metadata(&metadata, &probe)?) =>
                {
                    anyhow::bail!(
                        "출력 집합의 경로가 파일시스템에서 같은 이름입니다. native 출력, receipt, preview에 서로 다른 파일 이름을 지정하세요"
                    );
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).context(ALIAS_PROBE_CONTEXT);
                }
            }
        }
    }
    let mut index = 0;
    staged.retain(|_| {
        let publish = destinations[index].1;
        index += 1;
        publish
    });
    if let Some(warning) = publish_output_set(&mut staged, &[], |_| Ok(()))? {
        eprintln!("경고: {warning}");
    }
    Ok((hash, value))
}

fn copy_input_snapshot(
    input: &Path,
    max_bytes: u64,
    workspace: &Path,
) -> anyhow::Result<(PathBuf, String)> {
    copy_checked_input_snapshot(input, max_bytes, workspace, |_| Ok(()))
}

/// [`copy_input_snapshot`] with a check of the opened source before the copy is created. The copy
/// reads the same handle.
fn copy_checked_input_snapshot(
    input: &Path,
    max_bytes: u64,
    workspace: &Path,
    check: impl FnOnce(&mut fs::File) -> anyhow::Result<()>,
) -> anyhow::Result<(PathBuf, String)> {
    let mut source = fs::File::open(input)
        .with_context(|| format!("입력 snapshot을 열 수 없습니다: {}", input.display()))?;
    let opened = source
        .metadata()
        .with_context(|| format!("열린 입력 상태를 확인할 수 없습니다: {}", input.display()))?;
    let path_before = fs::symlink_metadata(input)
        .with_context(|| format!("입력 경로를 확인할 수 없습니다: {}", input.display()))?;
    if path_before.file_type().is_symlink() || !path_before.file_type().is_file() {
        anyhow::bail!(
            "입력 snapshot은 심볼릭 링크가 아닌 일반 파일만 허용합니다: {}",
            input.display()
        );
    }
    let opened_identity = FileIdentity::from_metadata(&opened, input)?;
    let path_identity = FileIdentity::from_metadata(&path_before, input)?;
    let opened_modified = opened
        .modified()
        .with_context(|| format!("입력 수정 시각을 확인할 수 없습니다: {}", input.display()))?;
    if opened_identity != path_identity
        || opened.len() != path_before.len()
        || opened_modified
            != path_before.modified().with_context(|| {
                format!("입력 수정 시각을 확인할 수 없습니다: {}", input.display())
            })?
    {
        anyhow::bail!(
            "입력 경로가 snapshot 준비 중 바뀌었습니다: {}",
            input.display()
        );
    }
    if opened.len() > max_bytes {
        anyhow::bail!(
            "입력 snapshot 크기가 제한을 초과합니다: {} > {} bytes",
            opened.len(),
            max_bytes
        );
    }

    check(&mut source)?;
    source
        .rewind()
        .with_context(|| format!("입력 snapshot을 읽을 수 없습니다: {}", input.display()))?;

    let snapshot_path = workspace.join("input.snapshot");
    let mut snapshot = fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&snapshot_path)
        .with_context(|| {
            format!(
                "비공개 입력 snapshot을 만들 수 없습니다: {}",
                snapshot_path.display()
            )
        })?;
    let mut hasher = Sha256::new();
    let mut copied = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = source
            .read(&mut buffer)
            .with_context(|| format!("입력 snapshot을 읽을 수 없습니다: {}", input.display()))?;
        if count == 0 {
            break;
        }
        copied = copied
            .checked_add(count as u64)
            .context("입력 snapshot 크기 overflow")?;
        if copied > max_bytes || copied > opened.len() {
            anyhow::bail!("입력 snapshot 중 파일 크기가 변경되었거나 제한을 초과했습니다");
        }
        snapshot.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
    }
    if copied != opened.len() {
        anyhow::bail!(
            "입력 snapshot 중 파일 크기가 변경되었습니다: {copied} != {} bytes",
            opened.len()
        );
    }

    let opened_after = source.metadata()?;
    let path_after = fs::symlink_metadata(input)?;
    if path_after.file_type().is_symlink()
        || !path_after.file_type().is_file()
        || FileIdentity::from_metadata(&opened_after, input)? != opened_identity
        || FileIdentity::from_metadata(&path_after, input)? != opened_identity
        || opened_after.len() != opened.len()
        || path_after.len() != opened.len()
        || opened_after.modified()? != opened_modified
        || path_after.modified()? != opened_modified
    {
        anyhow::bail!(
            "입력 경로 또는 내용이 snapshot 중 바뀌었습니다: {}",
            input.display()
        );
    }
    snapshot.flush()?;
    snapshot.sync_all()?;
    drop(snapshot);

    let hash = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok((snapshot_path, hash))
}

/// Reject an output that aliases any immutable command input. Unlike the
/// single-source edit path, no in-place spelling of the same file is permitted.
pub(crate) fn reject_output_aliases(destination: &Path, inputs: &[&Path]) -> anyhow::Result<()> {
    let snapshot = inspect_destination(destination)?;
    for input in inputs {
        reject_output_alias(destination, &snapshot, input)?;
    }
    Ok(())
}

/// One input of [`reject_output_aliases`], against a destination inspected once.
fn reject_output_alias(
    destination: &Path,
    snapshot: &DestinationSnapshot,
    input: &Path,
) -> anyhow::Result<()> {
    let same_file = if let DestinationSnapshot::Regular { identity, .. } = snapshot {
        match fs::metadata(input) {
            Ok(metadata) if metadata.is_file() => {
                FileIdentity::from_metadata(&metadata, input)?.same_file(identity)
            }
            Ok(_) => false,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).with_context(|| {
                format!("immutable 입력의 파일 identity를 확인할 수 없습니다: {}. 입력 경로와 읽기 권한을 확인하세요", input.display())
            }),
        }
    } else {
        false
    };
    if input == destination || same_file {
        anyhow::bail!(
            "출력이 immutable 입력과 같은 파일이어서 게시할 수 없습니다: {}. 다른 출력 경로를 지정하세요",
            destination.display()
        );
    }
    reject_unsafe_alias(Some(input), destination, snapshot.identity())?;
    Ok(())
}

/// Refuses a report path that names the same file as another path of the same run, before anything
/// is written (#900). A report is a second artifact: published over the input or the output, it
/// replaces a document with JSON.
///
/// `flag` is the argument that gave the report path; `others` pairs each argument it may not share
/// a file with (`-o`, `--ops`) with that argument's path, so the message names both. Paths are
/// compared after resolving dot segments, symlinks and case, including a destination that does not
/// exist yet, and then by file identity. Two names that only the volume folds (Unicode
/// normalization on APFS) are not one file until one of them exists, so a command that publishes
/// the document and the report separately also calls [`reject_report_over_published`] or
/// [`withdraw_report_on_output`].
pub(crate) fn reject_report_aliases(
    flag: &str,
    report_path: &Path,
    others: &[(&str, &Path)],
) -> anyhow::Result<()> {
    reject_same_name(flag, report_path, others)?;
    // A path that is too long to look up fails below for any pair it is in, so name it here.
    for (name, path) in [(flag, report_path)].iter().chain(others) {
        if let Err(error) =
            fs::symlink_metadata(path).map_err(|error| hwpx::long_name::explain(error, path))
            && hwp_cli::path_length::is_length_error(&error)
        {
            return Err(error).with_context(|| {
                format!(
                    "{name} 경로가 너무 깁니다. {name}에 더 짧은 파일 이름이나 디렉터리를 쓰세요"
                )
            });
        }
    }
    let refused = |names: &str| {
        format!("{flag} 경로를 {names} 경로와 함께 쓸 수 없습니다. {flag}에 다른 경로를 지정하세요")
    };
    // Inspecting hashes an existing report, so it is done once for all the other paths.
    let snapshot = inspect_destination(report_path).with_context(|| {
        let mut names: Vec<&str> = others.iter().map(|(name, _)| *name).collect();
        names.dedup();
        refused(&names.join(", "))
    })?;
    for (name, other) in others {
        reject_output_alias(report_path, &snapshot, other).with_context(|| refused(name))?;
    }
    Ok(())
}

/// The part of [`reject_report_aliases`] that compares names only and opens no file.
pub(crate) fn reject_same_name(
    flag: &str,
    path: &Path,
    others: &[(&str, &Path)],
) -> anyhow::Result<()> {
    let key = crate::commands::convert::normalize_for_alias_compare(path);
    for (name, other) in others {
        if key == crate::commands::convert::normalize_for_alias_compare(other) {
            anyhow::bail!(
                "{flag} 경로가 {name} 경로와 같은 파일입니다: {}. 아무 파일도 쓰지 않았습니다. {flag}에 다른 경로를 지정하세요",
                path.display()
            );
        }
    }
    Ok(())
}

/// Refuses to write a report over a file this run has just published (#900). Called after the
/// publication and before the report is written: only then can the file's own identity show that
/// the volume folds the two names into one. The published files stay as they are.
pub(crate) fn reject_report_over_published(
    flag: &str,
    report_path: &Path,
    published: &[(&str, &Path)],
) -> anyhow::Result<()> {
    for (name, path) in published {
        if reach_same_file(report_path, path)? {
            anyhow::bail!(
                "{flag} 경로가 {name} 경로와 같은 파일입니다 (파일시스템이 같은 이름으로 취급): {}. 게시한 {name} 파일은 그대로 두고 보고서는 쓰지 않았습니다. {flag}에 다른 경로를 지정하세요",
                report_path.display()
            );
        }
    }
    Ok(())
}

/// Check a report written before document publication (convert and merge) or
/// without it (edit and redact dry runs and refusals). If the output name reaches
/// the newly written report, remove it and return an error. Existing aliases
/// were rejected by [`reject_report_aliases`], so only this run's file is removed.
pub(crate) fn withdraw_report_on_output(
    (flag, output_name): (&str, &str),
    report_path: &Path,
    output: &Path,
) -> anyhow::Result<()> {
    if reach_same_file(report_path, output)? {
        fs::remove_file(report_path)
            .with_context(|| format!("보고서를 지우지 못했습니다: {}", report_path.display()))?;
        anyhow::bail!(
            "{flag} 경로가 {output_name} 경로와 같은 파일입니다 (파일시스템이 같은 이름으로 취급): {}. 아무 파일도 남기지 않았습니다. {flag}에 다른 경로를 지정하세요",
            report_path.display()
        );
    }
    Ok(())
}

/// Whether both paths reach one existing file.
fn reach_same_file(left: &Path, right: &Path) -> anyhow::Result<bool> {
    let identity = |path: &Path| match fs::symlink_metadata(path) {
        Ok(metadata) => FileIdentity::from_metadata(&metadata, path).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("출력 경로를 확인할 수 없습니다: {}", path.display())),
    };
    Ok(match (identity(left)?, identity(right)?) {
        (Some(left), Some(right)) => left.same_file(&right),
        _ => false,
    })
}

/// A file that is only ever created, never written over another one (`render --receipt`, #971).
///
/// The content is written and synchronized in a private directory beside the destination, and
/// appears there by a rename the file system refuses when the name is taken. Until then nothing is
/// at the destination, so a failed write leaves nothing there. Dropping it removes the private
/// directory.
pub(crate) struct NewFile(StagedOutput);

impl NewFile {
    /// Prepares the private directory, and checks there that the file system can publish without
    /// replacing. Call it before the other files of the run are published, so that a refusal
    /// leaves none of them.
    pub(crate) fn stage(destination: &Path) -> anyhow::Result<Self> {
        let staged = StagedOutput::create_workspace(
            Emitted::Other,
            destination,
            DestinationSnapshot::Missing,
        )?;
        let mut probe = staged.path().as_os_str().to_owned();
        probe.push(".probe");
        let probe = PathBuf::from(probe);
        fs::write(&probe, b"")
            .map_err(anyhow::Error::from)
            .and_then(|()| super::corpus::rename_noreplace(&probe, staged.path()))
            .context("기존 파일을 덮어쓰지 않고 새 파일을 만들 수 있는지 확인하지 못했습니다")?;
        Ok(Self(staged))
    }

    /// Whether the volume of this file takes `other` for the same name, although the spelling
    /// differs (case, Unicode normalization). Neither file has to exist.
    pub(crate) fn shares_name_with(&self, other: &Path) -> anyhow::Result<bool> {
        let parent = |path: &Path| {
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        };
        let identity = |path: &Path| {
            FileIdentity::from_metadata(&fs::metadata(path).context(ALIAS_PROBE_CONTEXT)?, path)
        };
        if !identity(&parent(&self.0.destination))?.same_file(&identity(&parent(other))?) {
            return Ok(false);
        }
        let name = other
            .file_name()
            .context("출력 파일 이름이 없습니다. 파일 경로를 지정하세요")?;
        reach_same_file(self.0.path(), &self.0.workspace.join(name))
    }

    /// Writes and synchronizes the content, then publishes it. An error means that nothing was
    /// published; `Some` is a warning about a file that was.
    pub(crate) fn publish(self, bytes: &[u8]) -> anyhow::Result<Option<String>> {
        // Discard only the private name probe. Write and sync the receipt on one handle
        // so a delayed write error stops publication before the exclusive rename.
        fs::remove_file(self.0.path())?;
        super::corpus::write_new(self.0.path(), bytes)?;
        #[cfg(windows)]
        windows_apply_parent_default_dacl(self.0.path(), &self.0.destination, false)?;
        super::corpus::rename_noreplace(self.0.path(), &self.0.destination)?;
        Ok(sync_parent_directory(&self.0.destination)
            .err()
            .map(|error| format!("{error:#}")))
    }
}

/// Prepares and verifies multiple files, then replaces them as one recoverable publication unit.
///
/// Used when a result set, such as multipage PNG/SVG output, must not expose only some new files.
/// Rechecks every destination immediately before publication, backs up existing files, then
/// publishes new ones. A later failure removes published new files and restores all originals.
pub(crate) fn write_validated_files(
    outputs: &[(PathBuf, Vec<u8>)],
    input: Option<&Path>,
) -> anyhow::Result<Option<String>> {
    write_validated_files_avoiding(|_| Emitted::Other, outputs, input, &[])
}

/// A file a command published EARLIER, in a transaction of its own, that a later output set must
/// not replace. Its identity is read from the file itself, so it holds whatever spelling of the
/// path reached it.
pub(crate) struct PublishedFile {
    path: PathBuf,
    identity: FileIdentity,
}

impl PublishedFile {
    /// Records the file now at `path`.
    pub(crate) fn record(path: &Path) -> anyhow::Result<Self> {
        let metadata = fs::symlink_metadata(path).with_context(|| {
            format!("게시한 출력 파일을 확인하지 못했습니다: {}", path.display())
        })?;
        Ok(Self {
            identity: FileIdentity::from_metadata(&metadata, path)?,
            path: path.to_path_buf(),
        })
    }
}

/// [`write_validated_files`] for a command that already published other files on its own
/// (`split` writes `--loss-report` before the fragments so a strict refusal still leaves it).
/// A destination in this set that turns out to be one of `already_published` is refused before
/// anything in the set replaces it, even when no name comparison could have told.
pub(crate) fn write_validated_files_avoiding(
    emitted: impl Fn(usize) -> Emitted,
    outputs: &[(PathBuf, Vec<u8>)],
    input: Option<&Path>,
    already_published: &[PublishedFile],
) -> anyhow::Result<Option<String>> {
    if outputs.is_empty() {
        anyhow::bail!("게시할 출력 파일이 없습니다");
    }
    let mut normalized = Vec::with_capacity(outputs.len());
    for (destination, _) in outputs {
        // `std::path::absolute` keeps `..`, so `out/../out/a` and `out/a` would be two files to
        // it. The alias normalizer resolves them to one, which is what the set must not hold
        // twice: the second write would replace the first and the publish would still succeed.
        std::path::absolute(destination).with_context(|| {
            format!(
                "출력 경로를 절대경로로 바꿀 수 없습니다: {}",
                destination.display()
            )
        })?;
        let absolute = crate::commands::convert::normalize_for_alias_compare(destination);
        if normalized.contains(&absolute) {
            anyhow::bail!(
                "출력 집합에 중복 경로가 있습니다: {}",
                destination.display()
            );
        }
        normalized.push(absolute);
    }

    let mut staged = outputs
        .iter()
        .enumerate()
        .map(|(index, (destination, _))| {
            StagedOutput::new(emitted(index), destination, input).map_err(|error| {
                // The message names the private directory; the caller knows the file by its path.
                if staging_name_too_long(&error) {
                    return error.context(format!(
                        "출력 파일을 쓰지 못했습니다: {}",
                        destination.display()
                    ));
                }
                error
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    for ((destination, bytes), output) in outputs.iter().zip(&staged) {
        fs::write(output.path(), bytes).with_context(|| {
            format!(
                "임시 렌더 출력을 쓸 수 없습니다: {} (대상: {})",
                output.path().display(),
                destination.display()
            )
        })?;
        output.sync_file()?;
        let written = fs::read(output.path()).with_context(|| {
            format!(
                "임시 렌더 출력을 검증할 수 없습니다: {}",
                output.path().display()
            )
        })?;
        if written != *bytes {
            anyhow::bail!(
                "렌더 출력 검증 중 바이트 불일치: {}",
                output.path().display()
            );
        }
    }
    publish_output_set(&mut staged, already_published, |_| Ok(()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SetPublishStep {
    Publish(usize),
    Restore(usize),
}

fn publish_output_set(
    outputs: &mut [StagedOutput],
    already_published: &[PublishedFile],
    mut hook: impl FnMut(SetPublishStep) -> anyhow::Result<()>,
) -> anyhow::Result<Option<String>> {
    // Establish race-free destination snapshots and staged-file readiness before any mutation.
    for output in outputs.iter() {
        recheck_destination(&output.destination, &output.snapshot)?;
        output.sync_file()?;
    }
    // A destination that already exists as one of the files this command published on its own
    // earlier is that file, however its path is spelled. The check reads the identity recorded in
    // the destination's snapshot, before anything is moved: once an existing destination has been
    // backed up the path no longer reaches the file, and the comparison would find nothing.
    for output in outputs.iter() {
        let DestinationSnapshot::Regular { identity, .. } = &output.snapshot else {
            continue;
        };
        if let Some(earlier) = already_published
            .iter()
            .find(|published| published.identity.same_file(identity))
        {
            anyhow::bail!(
                "출력 경로가 앞서 따로 게시한 파일과 같은 파일입니다 (파일시스템이 같은 이름으로 취급): {} 와 {} — 덮어쓰게 되어 게시하지 않습니다",
                earlier.path.display(),
                output.destination.display()
            );
        }
    }
    #[cfg(unix)]
    for output in outputs.iter() {
        if let DestinationSnapshot::Regular { permissions, .. } = &output.snapshot {
            fs::set_permissions(&output.staged, permissions.clone()).with_context(|| {
                format!(
                    "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                    output.destination.display()
                )
            })?;
        }
    }

    #[cfg(windows)]
    for output in outputs.iter() {
        match output.snapshot {
            DestinationSnapshot::Regular { .. } => {
                windows_copy_dacl(&output.destination, &output.staged)?;
            }
            DestinationSnapshot::Missing => {
                windows_apply_parent_default_dacl(&output.staged, &output.destination, false)?;
            }
        }
    }

    #[cfg(not(any(unix, windows)))]
    for output in outputs.iter() {
        if let DestinationSnapshot::Regular { permissions, .. } = &output.snapshot {
            fs::set_permissions(&output.staged, permissions.clone()).with_context(|| {
                format!(
                    "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                    output.destination.display()
                )
            })?;
        }
    }

    let backups = outputs
        .iter()
        .map(|output| output.workspace.join("destination.backup"))
        .collect::<Vec<_>>();
    let mut backed_up = vec![false; outputs.len()];
    let mut published = vec![false; outputs.len()];

    let result = (|| -> anyhow::Result<()> {
        for (index, output) in outputs.iter().enumerate() {
            if matches!(output.snapshot, DestinationSnapshot::Regular { .. }) {
                fs::rename(&output.destination, &backups[index]).with_context(|| {
                    format!(
                        "기존 출력 집합 항목을 백업하지 못했습니다: {}",
                        output.destination.display()
                    )
                })?;
                backed_up[index] = true;
            }
        }
        let mut published_identity: Vec<Option<FileIdentity>> = vec![None; outputs.len()];
        for (index, output) in outputs.iter().enumerate() {
            hook(SetPublishStep::Publish(index))?;
            // The rename below replaces whatever the destination path reaches. When that is a
            // file this transaction has already published, two outputs would be one file and
            // the later bytes would silently replace the earlier ones. Names cannot tell (case,
            // Unicode normalization, hard links, anything else the volume folds); the file's
            // own identity can, and it is compared here, before the replacing rename.
            if let Ok(metadata) = fs::symlink_metadata(&output.destination) {
                let reached = FileIdentity::from_metadata(&metadata, &output.destination)?;

                for (earlier, identity) in published_identity.iter().enumerate() {
                    if let Some(identity) = identity
                        && identity.same_file(&reached)
                    {
                        anyhow::bail!(
                            "출력 집합의 두 경로가 같은 파일입니다 (파일시스템이 같은 이름으로 취급): {} 와 {} — 나중 출력이 먼저 게시한 출력을 덮어쓰게 되어 게시하지 않습니다",
                            outputs[earlier].destination.display(),
                            output.destination.display()
                        );
                    }
                }
            }
            fs::rename(&output.staged, &output.destination).with_context(|| {
                format!(
                    "검증된 출력 집합 항목을 게시하지 못했습니다: {}",
                    output.destination.display()
                )
            })?;
            published[index] = true;
            let metadata = fs::symlink_metadata(&output.destination).with_context(|| {
                format!(
                    "게시한 출력 파일을 확인하지 못했습니다: {}",
                    output.destination.display()
                )
            })?;
            published_identity[index] =
                Some(FileIdentity::from_metadata(&metadata, &output.destination)?);
        }
        Ok(())
    })();

    if let Err(error) = result {
        let mut recovery_errors = Vec::new();
        for index in (0..outputs.len()).rev() {
            let output = &mut outputs[index];
            if published[index]
                && let Err(remove_error) = fs::remove_file(&output.destination)
            {
                recovery_errors.push(format!(
                    "새 출력 제거 실패 {}: {remove_error}",
                    output.destination.display()
                ));
            }
            if backed_up[index] {
                let restore = hook(SetPublishStep::Restore(index)).and_then(|()| {
                    fs::rename(&backups[index], &output.destination).with_context(|| {
                        format!(
                            "기존 출력 집합 항목 복원 실패: {}",
                            output.destination.display()
                        )
                    })
                });
                if let Err(restore_error) = restore {
                    output.preserve_workspace = true;
                    recovery_errors.push(format!("{restore_error:#}"));
                }
            }
        }
        if recovery_errors.is_empty() {
            return Err(error).context("출력 집합 게시 실패 후 기존 파일을 모두 복원했습니다");
        }
        anyhow::bail!(
            "{error:#}; 출력 집합 복구가 완전하지 않아 backup을 보존했습니다: {}",
            recovery_errors.join("; ")
        );
    }

    let mut warnings = Vec::new();
    for (index, output) in outputs.iter_mut().enumerate() {
        if backed_up[index]
            && let Err(error) = fs::remove_file(&backups[index])
        {
            output.preserve_workspace = true;
            warnings.push(format!(
                "새 출력은 게시했지만 기존 파일 backup을 정리하지 못했습니다: {} ({error})",
                backups[index].display()
            ));
        }
        if let Err(error) = sync_parent_directory(&output.destination) {
            warnings.push(format!("{error:#}"));
        }
        let _ = fs::remove_dir(&output.workspace);
    }
    Ok((!warnings.is_empty()).then(|| warnings.join("; ")))
}

/// Writes Markdown content and its image sidecar directory as one recoverable publication unit.
///
/// Completes the sidecar in a private workspace on the destination filesystem. An existing
/// sidecar is copied into the workspace first, retaining the exporter's collision contract
/// (reuse identical bytes, reject different bytes) and preserving unrelated files.
/// After verification, rechecks both destinations, backs up their existing entries and
/// publishes them. Failure on the second publication also rolls back the first.
pub(crate) fn write_validated_with_sidecar<T>(
    destination: &Path,
    input: Option<&Path>,
    sidecar_destination: &Path,
    writer: impl FnOnce(&Path, &Path) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<T> {
    reject_overlapping_outputs(destination, sidecar_destination, input)?;
    let mut staged = StagedOutputPair::new(destination, input, sidecar_destination)?;
    let value = writer(staged.file.path(), staged.sidecar.path())?;
    staged.file.sync_file()?;
    staged.sidecar.finish_write()?;
    verifier(staged.file.path(), staged.sidecar.path(), &value)
        .with_context(|| format!("출력 검증 실패 (대상: {})", destination.display()))?;
    staged.file.sync_file()?;
    staged.sidecar.finish_write()?;
    if let Some(warning) = staged.publish()? {
        eprintln!("경고: {warning}");
    }
    Ok(value)
}

/// Snapshot-bound variant of [`write_validated_with_sidecar`]. The document
/// body and media directory are generated from the immutable input copy owned
/// by the same private transaction and are published only after its hash and
/// both outputs validate.
pub(crate) fn write_with_private_input_snapshot_and_sidecar<T>(
    destination: &Path,
    input: &Path,
    max_bytes: u64,
    sidecar_destination: &Path,
    writer: impl FnOnce(&Path, &Path, &Path, &str) -> anyhow::Result<T>,
    verifier: impl FnOnce(&Path, &Path, &T) -> anyhow::Result<()>,
) -> anyhow::Result<(String, T)> {
    reject_overlapping_outputs(destination, sidecar_destination, Some(input))?;
    let mut staged = StagedOutputPair::new(destination, Some(input), sidecar_destination)?;
    let (snapshot_path, hash) = copy_input_snapshot(input, max_bytes, &staged.file.workspace)?;
    let value = writer(
        &snapshot_path,
        staged.file.path(),
        staged.sidecar.path(),
        &hash,
    )?;
    staged.file.sync_file()?;
    staged.sidecar.finish_write()?;
    verifier(staged.file.path(), staged.sidecar.path(), &value)
        .with_context(|| format!("출력 검증 실패 (대상: {})", destination.display()))?;
    staged.file.sync_file()?;
    staged.sidecar.finish_write()?;
    if let Some(warning) = staged.publish()? {
        eprintln!("경고: {warning}");
    }
    Ok((hash, value))
}

#[derive(Clone)]
enum DestinationSnapshot {
    Missing,
    Regular {
        identity: FileIdentity,
        content: FileContentState,
        permission_state: PermissionState,
        #[cfg(not(windows))]
        permissions: fs::Permissions,
        #[cfg(windows)]
        dacl: Vec<u8>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FileContentState {
    len: u64,
    modified: SystemTime,
    sha256: [u8; 32],
}

struct StagedOutput {
    destination: PathBuf,
    workspace: PathBuf,
    staged: PathBuf,
    snapshot: DestinationSnapshot,
    preserve_workspace: bool,
    emitted: Emitted,
    /// #877: set once the staged `.hwpx` passed [`refuse_covered_rows`].
    covered_rows_checked: std::cell::Cell<bool>,
}

pub(crate) fn is_hwpx_destination(destination: &Path) -> bool {
    destination
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("hwpx"))
}

/// #877: reads the document at `input` for the covered-row guard. The format is detected from the
/// bytes, not the suffix. `None` when the input is not an HWP or HWPX document or cannot be read
/// with default options (the command's own reader reports that, and an encrypted input is unlocked
/// and checked by the command).
pub(crate) fn read_guard_input(input: &Path) -> Option<hwp_model::Document> {
    Some(match crate::format::detect(input).ok()? {
        crate::format::FileFormat::Hwpx => hwpx::read_structure(input).ok()?.document,
        crate::format::FileFormat::Hwp5 => hwp5::read_document(input).ok()?.document,
    })
}

/// The tables of `doc` that `ahwp convert` would change (a row in which no cell starts,
/// `covered_rows::projects`, outside captured XML), as content-free locations; `None` when there
/// is none.
pub(crate) fn covered_row_document_locations(
    doc: &hwp_model::Document,
) -> Option<Vec<super::validate::CoveredRowTable>> {
    let tables: Vec<_> = super::validate::covered_row_locations(doc)
        .into_iter()
        .filter(|table| table.convertible)
        .collect();
    (!tables.is_empty()).then_some(tables)
}

/// #904: `convert` and `fill` load JSON IR but cannot write `.hwpx` from it: later they stop on its
/// signature. A covered-row refusal stops there first, with the same error, because the repair of a
/// document does not work for JSON IR. Legacy inputs (HWPML, HWP 3.x) are documents.
fn refuse_json_ir(content: &Path) -> anyhow::Result<()> {
    if crate::format::detect_legacy(content)?.is_none() {
        crate::format::detect(content)?;
    }
    Ok(())
}

/// #877 preflight: refuses, before the command resolves any address, writes any report or ledger
/// or changes the document, when `writes_hwpx` and the loaded source `doc` holds a table
/// `ahwp convert` repairs. `source` names the input when a command has several (merge).
/// Every command that writes `.hwpx` from an existing document calls it once, right after loading
/// its input, with the format its writer actually uses (not the output suffix); `edit` also checks
/// the path earlier, for its package patch and its order of refusals. `content` is the
/// file `doc` was read from: the input, or the private snapshot the command made of it.
pub(crate) fn refuse_covered_row_document(
    doc: &hwp_model::Document,
    writes_hwpx: bool,
    content: &Path,
    operation: RepairOperation,
    source: Option<&str>,
) -> anyhow::Result<()> {
    if !writes_hwpx {
        return Ok(());
    }
    let Some(tables) = covered_row_document_locations(doc) else {
        return Ok(());
    };
    let tables: Vec<String> = tables
        .iter()
        .map(|table| match source {
            Some(source) => format!("{source}: {}", table.korean()),
            None => table.korean(),
        })
        .collect();
    refuse_json_ir(content)?;
    let repair = covered_row_repair(&RepairFacts::new(doc, content, operation));
    Err(CoveredRowRefusal(format!(
        "입력의 표에 셀이 시작하지 않는 행이 있어 .hwpx 출력을 쓰지 않았습니다: {}. {}",
        tables.join("; "),
        repair.render(Language::Korean)
    ))
    .into())
}

/// [`refuse_covered_row_document`] for a command that has not loaded its input yet.
pub(crate) fn refuse_covered_row_path(
    content: &Path,
    writes_hwpx: bool,
    operation: RepairOperation,
) -> anyhow::Result<()> {
    if !writes_hwpx {
        return Ok(());
    }
    read_guard_input(content).map_or(Ok(()), |doc| {
        refuse_covered_row_document(&doc, true, content, operation, None)
    })
}

/// The refusal of a table `convert` and `new` cannot renumber for its formula field, with the
/// repair. The table is located as `validate` locates it.
fn covered_row_formula_refusal(doc: &hwp_model::Document, facts: &RepairFacts) -> anyhow::Error {
    let place = super::validate::covered_row_locations(doc)
        .iter()
        .find(|table| table.formula)
        .map(super::validate::CoveredRowTable::place)
        .unwrap_or_default();
    anyhow::anyhow!(
        "셀이 시작하지 않는 행이 있는 표에 계산식 필드가 있어 HWPX로 쓸 수 없습니다 ({place}): \
         행 번호를 당기면 계산식이 다른 셀을 가리킵니다\n{}",
        covered_row_repair(facts).render(Language::Korean)
    )
}

/// [`hwpx::check_covered_row_formulas`] with the repair for the document at `input`.
pub(crate) fn refuse_covered_row_formulas(
    doc: &hwp_model::Document,
    input: &Path,
) -> anyhow::Result<()> {
    if hwpx::check_covered_row_formulas(doc).is_ok() {
        return Ok(());
    }
    refuse_json_ir(input)?;
    let facts = RepairFacts::new(doc, input, RepairOperation::Create);
    Err(covered_row_formula_refusal(doc, &facts))
}

/// [`hwpx::project_covered_rows`] for the document at `input` (`convert`).
pub(crate) fn project_covered_rows(
    doc: &mut hwp_model::Document,
    input: &Path,
) -> anyhow::Result<usize> {
    refuse_covered_row_formulas(doc, input)?;
    Ok(hwpx::project_covered_rows(doc)?)
}

/// [`hwpx::project_covered_rows`] for a document built from text (`new`, `paper build`).
pub(crate) fn project_covered_rows_from(
    doc: &mut hwp_model::Document,
    input: RepairInput,
) -> anyhow::Result<usize> {
    hwpx::project_covered_rows(doc).map_err(|_| {
        // The refused document is unchanged.
        let facts = RepairFacts {
            input,
            protected: false,
            formula: true,
            operation: RepairOperation::Create,
            caller: super::covered_row_repair::caller(),
        };
        covered_row_formula_refusal(doc, &facts)
    })
}

/// #877: a covered-row refusal. Its text holds only table locations and the repair, never document
/// content, so commands that hide error details (redact) can show it as is.
#[derive(Debug)]
pub(crate) struct CoveredRowRefusal(pub(crate) String);

impl std::fmt::Display for CoveredRowRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for CoveredRowRefusal {}

/// The format of a staged file, as the caller's writer emitted it. The covered-row output guard
/// keys on this, never on the destination suffix or the staged bytes: `convert --to docx -o
/// out.hwpx` writes a ZIP that is not an HWPX package (#904).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Emitted {
    Hwpx,
    /// Any other format, and a byte copy no document writer made (MCP `hwp_put_file`): a damaged
    /// `.hwpx` upload must stay reachable for `hwp_validate` and `hwp_convert`.
    Other,
}

impl Emitted {
    pub(crate) fn hwpx_if(writes_hwpx: bool) -> Self {
        if writes_hwpx { Self::Hwpx } else { Self::Other }
    }
}

/// #877: the output guard, for a gap the operation itself creates (the input guard has already
/// refused an input that held one). It reads the staged HWPX after the writer and before any
/// verifier or publication, and lists only tables `covered_rows::projects` accepts. A staged
/// package it cannot read is an error, never a clean scan. Tables inside captured XML the writer
/// copies as is (`hp:container`) are not checked; `validate` reports them.
fn refuse_covered_rows(staged: &Path) -> anyhow::Result<()> {
    // A staged path that is not a regular file is reported by `sync_file`'s own metadata check.
    if !fs::symlink_metadata(staged).is_ok_and(|metadata| metadata.file_type().is_file()) {
        return Ok(());
    }
    let read = hwpx::read_structure(staged).map_err(|_| {
        output_helper_error("표 행 검사", "임시 .hwpx 출력을 다시 읽을 수 없습니다")
    })?;
    let tables = super::validate::covered_row_tables(&read.document);
    if tables.is_empty() {
        return Ok(());
    }
    // The gap comes from the operation, so nothing about its input changes the repair.
    let repair = covered_row_repair(&RepairFacts {
        input: RepairInput::Document,
        protected: false,
        formula: false,
        operation: RepairOperation::CreatesGap,
        caller: super::covered_row_repair::caller(),
    });
    Err(CoveredRowRefusal(format!(
        "이 작업이 셀이 시작하지 않는 행을 남겨 .hwpx 출력을 쓰지 않았습니다: {} \
         (한글은 그런 표가 있는 .hwpx를 열지 못합니다). {}",
        tables.join("; "),
        repair.render(Language::Korean)
    ))
    .into())
}

/// Fixed helper diagnostics shared by all callers, including binding commands.
/// Static phase/cause text carries no paths, and call sites discard source error chains.
fn output_helper_error(phase: &'static str, cause: &'static str) -> anyhow::Error {
    anyhow::anyhow!(
        "{phase} 단계에서 {cause}. 출력 디렉터리의 권한과 여유 공간을 확인한 뒤 다시 실행하세요."
    )
}

#[derive(Debug)]
pub(super) struct InPlaceProtectionRefusal(pub(super) hwp_model::protection::Protection);

impl std::fmt::Display for InPlaceProtectionRefusal {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&super::protection::refusal(&self.0))
    }
}

impl std::error::Error for InPlaceProtectionRefusal {}

/// The in-place protection check of [`StagedOutput::new`] alone, so a command can give the
/// protection verdict before an earlier refusal hides it (#904: an in-place edit of a protected
/// document is refused for its protection first, whatever else the input holds). It reads only the
/// metadata of the destination, so the package limits still come before a full read. Path problems
/// are left to the staging step, which reports them as before.
pub(crate) fn refuse_in_place_protection(input: &Path, destination: &Path) -> anyhow::Result<()> {
    let Ok(existing) = inspect_destination_metadata(destination) else {
        return Ok(());
    };
    let identity = existing.as_ref().map(|(_, identity)| identity);
    if let Ok(true) = reject_unsafe_alias(Some(input), destination, identity)
        && let Ok(format) = crate::format::detect(input)
    {
        let verdict = super::protection::read(input, format)?;
        if !verdict.writable() {
            return Err(InPlaceProtectionRefusal(verdict).into());
        }
    }
    Ok(())
}

impl StagedOutput {
    fn new(emitted: Emitted, destination: &Path, input: Option<&Path>) -> anyhow::Result<Self> {
        let snapshot = inspect_destination(destination).map_err(PathOutputFailure)?;
        let in_place = reject_unsafe_alias(input, destination, snapshot.identity())
            .map_err(PathOutputFailure)?;
        if in_place
            && let Some(input) = input
            && let Ok(format) = crate::format::detect(input)
        {
            let verdict = super::protection::read(input, format)?;
            if !verdict.writable() {
                return Err(InPlaceProtectionRefusal(verdict).into());
            }
        }
        Self::create_workspace(emitted, destination, snapshot)
            .map_err(|error| PathOutputFailure(error).into())
    }

    fn create_workspace(
        emitted: Emitted,
        destination: &Path,
        snapshot: DestinationSnapshot,
    ) -> anyhow::Result<Self> {
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = destination.file_name().with_context(|| {
            format!(
                "출력 파일 이름을 확인할 수 없습니다: {}",
                destination.display()
            )
        })?;
        let display_name = file_name.to_string_lossy();

        for _ in 0..1024 {
            let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let random = random_token()?;
            let workspace = parent.join(format!(
                ".{display_name}.hwp-output-{}-{sequence}-{random}.tmp",
                std::process::id()
            ));
            match create_private_workspace(&workspace) {
                Ok(()) => {
                    let staged = workspace.join(file_name);
                    return Ok(Self {
                        destination: destination.to_path_buf(),
                        workspace,
                        staged,
                        snapshot,
                        preserve_workspace: false,
                        emitted,
                        covered_rows_checked: std::cell::Cell::new(false),
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(workspace_failure(e, workspace)),
            }
        }
        anyhow::bail!(
            "충돌하지 않는 임시 작업공간을 만들 수 없습니다: {}",
            parent.display()
        )
    }

    fn path(&self) -> &Path {
        &self.staged
    }

    fn sync_file(&self) -> anyhow::Result<()> {
        if self.emitted == Emitted::Hwpx && !self.covered_rows_checked.get() {
            refuse_covered_rows(&self.staged)?;
            self.covered_rows_checked.set(true);
        }
        let metadata = fs::symlink_metadata(&self.staged).map_err(|_| {
            output_helper_error("임시 출력 동기화", "파일 정보를 확인할 수 없습니다")
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(output_helper_error(
                "임시 출력 동기화",
                "일반 파일이 아닌 임시 출력이 확인됐습니다",
            ));
        }
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.staged)
            .map_err(|_| output_helper_error("임시 출력 동기화", "파일을 열 수 없습니다"))?
            .sync_all()
            .map_err(|_| {
                output_helper_error("임시 출력 동기화", "파일 내용을 동기화할 수 없습니다")
            })
    }

    // On Windows, the cfg(windows) block below is last, so an early return appears as a tail return.
    // Other platforms have later cfg blocks and still require the return.
    #[cfg_attr(windows, allow(clippy::needless_return))]
    fn publish(&mut self) -> anyhow::Result<Option<String>> {
        recheck_destination(&self.destination, &self.snapshot)?;

        #[cfg(unix)]
        if let DestinationSnapshot::Regular { permissions, .. } = &self.snapshot {
            fs::set_permissions(&self.staged, permissions.clone()).with_context(|| {
                format!(
                    "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                    self.destination.display()
                )
            })?;
        }

        #[cfg(unix)]
        fs::rename(&self.staged, &self.destination).with_context(|| {
            format!(
                "검증된 임시 출력을 최종 경로에 게시하지 못했습니다: {}",
                self.destination.display()
            )
        })?;

        #[cfg(windows)]
        {
            let warning = match self.snapshot {
                DestinationSnapshot::Regular { .. } => {
                    match windows_replace_preserving_acl(
                        &self.staged,
                        &self.destination,
                        &self.workspace.join("destination.backup"),
                    ) {
                        RecoveryState::Published { warning } => {
                            if warning.is_some() {
                                // If explicit backup deletion failed, do not let Drop's recursive cleanup remove it.
                                // Leave the recovery copy named in the warning.
                                self.preserve_workspace = true;
                            }
                            warning
                        }
                        RecoveryState::FailedRestored { error } => return Err(error),
                        RecoveryState::FailedBackupPreserved { error, backup } => {
                            self.preserve_workspace = true;
                            return Err(error).with_context(|| {
                                format!("원본 백업을 보존했습니다: {}", backup.display())
                            });
                        }
                    }
                }
                DestinationSnapshot::Missing => {
                    windows_apply_parent_default_dacl(&self.staged, &self.destination, false)?;
                    fs::rename(&self.staged, &self.destination)
                        .map_err(|error| {
                            std::io::Error::new(error.kind(), format!("rename: {error}"))
                        })
                        .with_context(|| {
                            format!(
                                "검증된 임시 출력을 최종 경로에 게시하지 못했습니다: {}",
                                self.destination.display()
                            )
                        })?;
                    None
                }
            };
            let _ = fs::remove_dir(&self.workspace);
            return Ok(warning);
        }

        #[cfg(not(any(unix, windows)))]
        {
            if let DestinationSnapshot::Regular { permissions, .. } = &self.snapshot {
                fs::set_permissions(&self.staged, permissions.clone()).with_context(|| {
                    format!(
                        "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                        self.destination.display()
                    )
                })?;
            }
            match publish_with_recovery(
                &RealRecoveryFs,
                &self.staged,
                &self.destination,
                &self.workspace.join("destination.backup"),
            ) {
                RecoveryState::Published { warning } => {
                    if warning.is_some() {
                        self.preserve_workspace = true;
                    }
                    let _ = fs::remove_dir(&self.workspace);
                    return Ok(warning);
                }
                RecoveryState::FailedRestored { error } => return Err(error),
                RecoveryState::FailedBackupPreserved { error, backup } => {
                    self.preserve_workspace = true;
                    return Err(error).with_context(|| {
                        format!("원본 백업을 보존했습니다: {}", backup.display())
                    });
                }
            }
        }

        #[cfg(unix)]
        {
            // Treating a post-rename sync failure as command failure would mean a failed command changed
            // its destination. Retain successful publication and expose only a warning to the caller.
            let warning = sync_parent_directory(&self.destination)
                .err()
                .map(|e| format!("{e:#}"));
            let _ = fs::remove_dir(&self.workspace);
            Ok(warning)
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum TreeEntryKind {
    Directory,
    File {
        len: u64,
        modified: SystemTime,
        sha256: [u8; 32],
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TreeEntryState {
    relative: PathBuf,
    kind: TreeEntryKind,
    permissions: PermissionState,
    #[cfg(windows)]
    dacl: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TreeState {
    entries: Vec<TreeEntryState>,
}

impl TreeState {
    /// Copies with different modification times are unchanged when content and permissions match.
    /// Original destination rechecks use `Eq`, detecting modification-time changes as races too.
    fn equivalent_output(&self, other: &Self) -> bool {
        self.entries.len() == other.entries.len()
            && self
                .entries
                .iter()
                .zip(&other.entries)
                .all(|(left, right)| {
                    left.relative == right.relative
                        && left.permissions == right.permissions
                        && match (&left.kind, &right.kind) {
                            (TreeEntryKind::Directory, TreeEntryKind::Directory) => true,
                            (
                                TreeEntryKind::File {
                                    len: left_len,
                                    sha256: left_sha256,
                                    ..
                                },
                                TreeEntryKind::File {
                                    len: right_len,
                                    sha256: right_sha256,
                                    ..
                                },
                            ) => left_len == right_len && left_sha256 == right_sha256,
                            _ => false,
                        }
                })
    }
}

#[derive(Clone)]
enum DirectorySnapshot {
    Missing,
    Directory {
        identity: FileIdentity,
        permission_state: PermissionState,
        #[cfg(not(windows))]
        permissions: fs::Permissions,
        #[cfg(windows)]
        dacl: Vec<u8>,
        tree: TreeState,
    },
}

struct StagedDirectory {
    destination: PathBuf,
    workspace: PathBuf,
    staged: PathBuf,
    snapshot: DirectorySnapshot,
    changed: bool,
    preserve_workspace: bool,
}

impl StagedDirectory {
    fn new(destination: &Path) -> anyhow::Result<Self> {
        let snapshot = inspect_directory_destination(destination)?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let display_name = destination
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("media");
        let workspace = create_unique_workspace(parent, display_name, "hwp-media")?;
        let staged = workspace.join("tree");
        // Owns the workspace from here, so that a failed copy removes it.
        let directory = Self {
            destination: destination.to_path_buf(),
            workspace,
            staged,
            snapshot,
            changed: false,
            preserve_workspace: false,
        };
        if matches!(directory.snapshot, DirectorySnapshot::Directory { .. }) {
            copy_directory_tree(destination, &directory.staged).with_context(|| {
                format!(
                    "기존 미디어 디렉터리를 임시 작업공간으로 복제하지 못했습니다: {}",
                    destination.display()
                )
            })?;
            recheck_directory_destination(destination, &directory.snapshot)?;
        }
        Ok(directory)
    }

    fn path(&self) -> &Path {
        &self.staged
    }

    fn finish_write(&mut self) -> anyhow::Result<()> {
        match fs::symlink_metadata(&self.staged) {
            Ok(metadata) if metadata.file_type().is_dir() => {
                let tree = inspect_tree(&self.staged)?;
                self.changed = match &self.snapshot {
                    DirectorySnapshot::Missing => true,
                    DirectorySnapshot::Directory { tree: original, .. } => {
                        !original.equivalent_output(&tree)
                    }
                };
                if self.changed {
                    sync_directory_tree(&self.staged)?;
                }
                Ok(())
            }
            Ok(_) => anyhow::bail!(
                "writer가 디렉터리가 아닌 미디어 sidecar를 만들었습니다: {}",
                self.staged.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.changed = false;
                Ok(())
            }
            Err(error) => Err(error).with_context(|| {
                format!(
                    "임시 미디어 sidecar를 확인할 수 없습니다: {}",
                    self.staged.display()
                )
            }),
        }
    }
}

impl Drop for StagedDirectory {
    fn drop(&mut self) {
        if !self.preserve_workspace {
            remove_copied_tree(&self.workspace);
        }
    }
}

/// Removes a private copy, also where it took over directories that nobody may write to (#1072).
fn remove_copied_tree(directory: &Path) {
    if fs::remove_dir_all(directory).is_ok() {
        return;
    }
    fn make_writable(directory: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                make_writable(&entry.path());
            }
        }
    }
    make_writable(directory);
    let _ = fs::remove_dir_all(directory);
}

struct StagedOutputPair {
    file: StagedOutput,
    sidecar: StagedDirectory,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PairPublishStep {
    PublishSidecar,
    PublishFile,
    RestoreSidecar,
    RestoreFile,
}

impl StagedOutputPair {
    fn new(
        destination: &Path,
        input: Option<&Path>,
        sidecar_destination: &Path,
    ) -> anyhow::Result<Self> {
        let file = StagedOutput::new(Emitted::Other, destination, input)?;
        let sidecar = StagedDirectory::new(sidecar_destination)?;
        Ok(Self { file, sidecar })
    }

    fn publish(&mut self) -> anyhow::Result<Option<String>> {
        self.publish_with_hook(|_| Ok(()))
    }

    fn publish_with_hook(
        &mut self,
        mut hook: impl FnMut(PairPublishStep) -> anyhow::Result<()>,
    ) -> anyhow::Result<Option<String>> {
        if !self.sidecar.changed {
            return self.file.publish();
        }

        recheck_destination(&self.file.destination, &self.file.snapshot)?;
        recheck_directory_destination(&self.sidecar.destination, &self.sidecar.snapshot)?;

        #[cfg(unix)]
        if let DestinationSnapshot::Regular { permissions, .. } = &self.file.snapshot {
            fs::set_permissions(&self.file.staged, permissions.clone()).with_context(|| {
                format!(
                    "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                    self.file.destination.display()
                )
            })?;
        }

        #[cfg(windows)]
        {
            match self.file.snapshot {
                DestinationSnapshot::Regular { .. } => {
                    windows_copy_dacl(&self.file.destination, &self.file.staged)?;
                }
                DestinationSnapshot::Missing => {
                    windows_apply_parent_default_dacl(
                        &self.file.staged,
                        &self.file.destination,
                        false,
                    )?;
                }
            }
            windows_prepare_staged_tree(
                &self.sidecar.staged,
                &self.sidecar.destination,
                &self.sidecar.snapshot,
            )?;
        }

        #[cfg(not(any(unix, windows)))]
        {
            if let DestinationSnapshot::Regular { permissions, .. } = &self.file.snapshot {
                fs::set_permissions(&self.file.staged, permissions.clone()).with_context(|| {
                    format!(
                        "기존 출력 파일의 권한을 승계하지 못했습니다: {}",
                        self.file.destination.display()
                    )
                })?;
            }
            if let DirectorySnapshot::Directory { permissions, .. } = &self.sidecar.snapshot {
                fs::set_permissions(&self.sidecar.staged, permissions.clone()).with_context(
                    || {
                        format!(
                            "기존 미디어 디렉터리의 권한을 승계하지 못했습니다: {}",
                            self.sidecar.destination.display()
                        )
                    },
                )?;
            }
        }
        #[cfg(unix)]
        if let DirectorySnapshot::Directory { permissions, .. } = &self.sidecar.snapshot {
            fs::set_permissions(&self.sidecar.staged, permissions.clone()).with_context(|| {
                format!(
                    "기존 미디어 디렉터리의 권한을 승계하지 못했습니다: {}",
                    self.sidecar.destination.display()
                )
            })?;
        }

        let file_backup = self.file.workspace.join("destination.backup");
        let sidecar_backup = self.sidecar.workspace.join("destination.backup");
        let mut file_backed_up = false;
        let mut sidecar_backed_up = false;
        let mut file_published = false;
        let mut sidecar_published = false;

        let result = (|| -> anyhow::Result<()> {
            if matches!(self.sidecar.snapshot, DirectorySnapshot::Directory { .. }) {
                fs::rename(&self.sidecar.destination, &sidecar_backup).with_context(|| {
                    format!(
                        "기존 미디어 디렉터리를 안전하게 백업하지 못했습니다: {}",
                        self.sidecar.destination.display()
                    )
                })?;
                sidecar_backed_up = true;
            }
            if matches!(self.file.snapshot, DestinationSnapshot::Regular { .. }) {
                fs::rename(&self.file.destination, &file_backup).with_context(|| {
                    format!(
                        "기존 출력 파일을 안전하게 백업하지 못했습니다: {}",
                        self.file.destination.display()
                    )
                })?;
                file_backed_up = true;
            }

            hook(PairPublishStep::PublishSidecar)?;
            fs::rename(&self.sidecar.staged, &self.sidecar.destination).with_context(|| {
                format!(
                    "검증된 미디어 sidecar를 최종 경로에 게시하지 못했습니다: {}",
                    self.sidecar.destination.display()
                )
            })?;
            sidecar_published = true;

            hook(PairPublishStep::PublishFile)?;
            fs::rename(&self.file.staged, &self.file.destination).with_context(|| {
                format!(
                    "검증된 임시 출력을 최종 경로에 게시하지 못했습니다: {}",
                    self.file.destination.display()
                )
            })?;
            file_published = true;
            Ok(())
        })();

        if let Err(error) = result {
            let mut recovery_errors = Vec::new();
            if file_published && let Err(remove_error) = fs::remove_file(&self.file.destination) {
                recovery_errors.push(format!(
                    "새 출력 제거 실패 {}: {remove_error}",
                    self.file.destination.display()
                ));
            }
            if sidecar_published
                && let Err(remove_error) = fs::remove_dir_all(&self.sidecar.destination)
            {
                recovery_errors.push(format!(
                    "새 미디어 제거 실패 {}: {remove_error}",
                    self.sidecar.destination.display()
                ));
            }
            if sidecar_backed_up {
                let restore = hook(PairPublishStep::RestoreSidecar).and_then(|()| {
                    fs::rename(&sidecar_backup, &self.sidecar.destination).with_context(|| {
                        format!(
                            "기존 미디어 디렉터리 복원 실패: {}",
                            self.sidecar.destination.display()
                        )
                    })
                });
                if let Err(restore_error) = restore {
                    self.sidecar.preserve_workspace = true;
                    recovery_errors.push(format!("{restore_error:#}"));
                }
            }
            if file_backed_up {
                let restore = hook(PairPublishStep::RestoreFile).and_then(|()| {
                    fs::rename(&file_backup, &self.file.destination).with_context(|| {
                        format!(
                            "기존 출력 파일 복원 실패: {}",
                            self.file.destination.display()
                        )
                    })
                });
                if let Err(restore_error) = restore {
                    self.file.preserve_workspace = true;
                    recovery_errors.push(format!("{restore_error:#}"));
                }
            }
            if recovery_errors.is_empty() {
                return Err(error).context("게시 실패 후 기존 본문과 미디어를 복원했습니다");
            }
            anyhow::bail!(
                "{error:#}; 복구가 완전하지 않아 backup을 보존했습니다: {}",
                recovery_errors.join("; ")
            );
        }

        let mut warnings = Vec::new();
        if file_backed_up && let Err(error) = fs::remove_file(&file_backup) {
            self.file.preserve_workspace = true;
            warnings.push(format!(
                "새 출력은 게시했지만 기존 파일 backup을 정리하지 못했습니다: {} ({error})",
                file_backup.display()
            ));
        }
        if sidecar_backed_up && let Err(error) = fs::remove_dir_all(&sidecar_backup) {
            self.sidecar.preserve_workspace = true;
            warnings.push(format!(
                "새 출력은 게시했지만 기존 미디어 backup을 정리하지 못했습니다: {} ({error})",
                sidecar_backup.display()
            ));
        }
        for destination in [&self.file.destination, &self.sidecar.destination] {
            if let Err(error) = sync_parent_directory(destination) {
                warnings.push(format!("{error:#}"));
            }
        }
        let _ = fs::remove_dir(&self.file.workspace);
        let _ = fs::remove_dir(&self.sidecar.workspace);
        Ok((!warnings.is_empty()).then(|| warnings.join("; ")))
    }
}

fn reject_overlapping_outputs(
    destination: &Path,
    sidecar_destination: &Path,
    input: Option<&Path>,
) -> anyhow::Result<()> {
    let destination = std::path::absolute(destination)?;
    let sidecar = std::path::absolute(sidecar_destination)?;
    if destination == sidecar
        || destination.starts_with(&sidecar)
        || sidecar.starts_with(&destination)
    {
        anyhow::bail!(
            "본문 출력과 미디어 sidecar 경로가 겹칩니다: {} / {}",
            destination.display(),
            sidecar.display()
        );
    }
    if let Some(input) = input {
        let input = std::path::absolute(input)?;
        if input == sidecar || input.starts_with(&sidecar) {
            anyhow::bail!(
                "입력 문서가 교체할 미디어 sidecar 안에 있어 안전하게 게시할 수 없습니다: {}",
                input.display()
            );
        }
    }
    Ok(())
}

fn inspect_directory_destination(destination: &Path) -> anyhow::Result<DirectorySnapshot> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                anyhow::bail!(
                    "미디어 출력 경로가 심볼릭 링크입니다. 안전한 게시를 위해 거부합니다: {}",
                    destination.display()
                );
            }
            if !metadata.file_type().is_dir() {
                anyhow::bail!(
                    "미디어 출력 경로가 디렉터리가 아닙니다: {}",
                    destination.display()
                );
            }
            Ok(DirectorySnapshot::Directory {
                identity: FileIdentity::from_metadata(&metadata, destination)?,
                permission_state: PermissionState::from_metadata(&metadata),
                #[cfg(not(windows))]
                permissions: metadata.permissions(),
                #[cfg(windows)]
                dacl: windows_security_descriptor(
                    destination,
                    windows_sys::Win32::Security::DACL_SECURITY_INFORMATION,
                )?,
                tree: inspect_tree(destination)?,
            })
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(DirectorySnapshot::Missing)
        }
        Err(error) => Err(error).with_context(|| {
            format!(
                "미디어 출력 경로를 확인할 수 없습니다: {}",
                destination.display()
            )
        }),
    }
}

fn recheck_directory_destination(
    destination: &Path,
    snapshot: &DirectorySnapshot,
) -> anyhow::Result<()> {
    let current = inspect_directory_destination(destination)?;
    match (snapshot, current) {
        (DirectorySnapshot::Missing, DirectorySnapshot::Missing) => Ok(()),
        (
            DirectorySnapshot::Directory {
                identity: expected,
                tree: expected_tree,
                permission_state: expected_permissions,
                #[cfg(windows)]
                    dacl: expected_dacl,
                ..
            },
            DirectorySnapshot::Directory {
                identity: actual,
                tree: actual_tree,
                permission_state: actual_permissions,
                #[cfg(windows)]
                    dacl: actual_dacl,
                ..
            },
        ) if expected == &actual
            && expected_tree == &actual_tree
            && expected_permissions == &actual_permissions
            && {
                #[cfg(windows)]
                {
                    expected_dacl == &actual_dacl
                }
                #[cfg(not(windows))]
                {
                    true
                }
            } =>
        {
            Ok(())
        }
        (DirectorySnapshot::Missing, DirectorySnapshot::Directory { .. }) => anyhow::bail!(
            "출력 준비 중 미디어 디렉터리가 새로 생성되어 게시를 중단합니다: {}",
            destination.display()
        ),
        (DirectorySnapshot::Directory { .. }, DirectorySnapshot::Missing) => anyhow::bail!(
            "출력 준비 중 기존 미디어 디렉터리가 사라져 게시를 중단합니다: {}",
            destination.display()
        ),
        (DirectorySnapshot::Directory { .. }, DirectorySnapshot::Directory { .. }) => {
            anyhow::bail!(
                "출력 준비 중 미디어 디렉터리 내용이 바뀌어 게시를 중단합니다: {}",
                destination.display()
            )
        }
    }
}

fn inspect_tree(root: &Path) -> anyhow::Result<TreeState> {
    fn walk(
        root: &Path,
        directory: &Path,
        entries: &mut Vec<TreeEntryState>,
    ) -> anyhow::Result<()> {
        let mut children = fs::read_dir(directory)
            .with_context(|| {
                format!(
                    "미디어 디렉터리를 읽을 수 없습니다: {}",
                    directory.display()
                )
            })?
            .collect::<Result<Vec<_>, _>>()?;
        children.sort_by_key(fs::DirEntry::file_name);
        for child in children {
            let path = child.path();
            let metadata = fs::symlink_metadata(&path)?;
            let relative = path
                .strip_prefix(root)
                .expect("순회 중인 미디어 경로는 root 아래임")
                .to_path_buf();
            let kind = if metadata.file_type().is_dir() {
                TreeEntryKind::Directory
            } else if metadata.file_type().is_file() {
                let identity = FileIdentity::from_metadata(&metadata, &path)?;
                if identity.has_multiple_links() {
                    anyhow::bail!(
                        "미디어 파일에 하드 링크 별칭이 있어 안전하게 교체할 수 없습니다: {}",
                        path.display()
                    );
                }
                let content = inspect_file_content(&path, &metadata)?;
                TreeEntryKind::File {
                    len: content.len,
                    modified: content.modified,
                    sha256: content.sha256,
                }
            } else {
                anyhow::bail!(
                    "미디어 디렉터리에 일반 파일/디렉터리가 아닌 항목이 있습니다: {}",
                    path.display()
                );
            };
            entries.push(TreeEntryState {
                relative,
                kind: kind.clone(),
                permissions: PermissionState::from_metadata(&metadata),
                #[cfg(windows)]
                dacl: windows_security_descriptor(
                    &path,
                    windows_sys::Win32::Security::DACL_SECURITY_INFORMATION,
                )?,
            });
            if matches!(kind, TreeEntryKind::Directory) {
                walk(root, &path, entries)?;
            }
        }
        Ok(())
    }

    let metadata = fs::symlink_metadata(root)?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
        anyhow::bail!("미디어 sidecar가 디렉터리가 아닙니다: {}", root.display());
    }
    let mut entries = Vec::new();
    walk(root, root, &mut entries)?;
    entries.sort_by(|left, right| left.relative.cmp(&right.relative));
    Ok(TreeState { entries })
}

fn copy_directory_tree(source: &Path, destination: &Path) -> anyhow::Result<()> {
    fn copy_children(source: &Path, destination: &Path) -> anyhow::Result<()> {
        fs::create_dir(destination)?;
        let source_permissions = fs::metadata(source)?.permissions();
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let from = entry.path();
            let to = destination.join(entry.file_name());
            let metadata = fs::symlink_metadata(&from)?;
            if metadata.file_type().is_dir() {
                copy_children(&from, &to)?;
            } else if metadata.file_type().is_file() {
                let identity = FileIdentity::from_metadata(&metadata, &from)?;
                if identity.has_multiple_links() {
                    anyhow::bail!(
                        "미디어 파일에 하드 링크 별칭이 있어 안전하게 복제할 수 없습니다: {}",
                        from.display()
                    );
                }
                fs::copy(&from, &to)?;
                fs::set_permissions(&to, metadata.permissions())?;
            } else {
                anyhow::bail!(
                    "미디어 디렉터리에 복제할 수 없는 항목이 있습니다: {}",
                    from.display()
                );
            }
        }
        fs::set_permissions(destination, source_permissions)?;
        Ok(())
    }
    copy_children(source, destination)
}

fn sync_directory_tree(root: &Path) -> anyhow::Result<()> {
    fn sync(directory: &Path) -> anyhow::Result<()> {
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.file_type().is_dir() {
                sync(&path)?;
            } else if metadata.file_type().is_file() {
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&path)?
                    .sync_all()?;
            } else {
                anyhow::bail!("동기화할 수 없는 미디어 항목입니다: {}", path.display());
            }
        }
        #[cfg(unix)]
        fs::File::open(directory)?.sync_all()?;
        Ok(())
    }
    sync(root).with_context(|| format!("미디어 sidecar 동기화 실패: {}", root.display()))
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PermissionState(u32);

#[cfg(unix)]
impl PermissionState {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        Self(metadata.permissions().mode())
    }
}

#[cfg(not(unix))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PermissionState(bool);

#[cfg(not(unix))]
impl PermissionState {
    fn from_metadata(metadata: &fs::Metadata) -> Self {
        Self(metadata.permissions().readonly())
    }
}

fn create_unique_workspace(
    parent: &Path,
    display_name: &str,
    marker: &str,
) -> anyhow::Result<PathBuf> {
    for _ in 0..1024 {
        let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let random = random_token()?;
        let workspace = parent.join(format!(
            ".{display_name}.{marker}-{}-{sequence}-{random}.tmp",
            std::process::id()
        ));
        match create_private_workspace(&workspace) {
            Ok(()) => return Ok(workspace),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(workspace_failure(error, workspace)),
        }
    }
    anyhow::bail!(
        "충돌하지 않는 임시 작업공간을 만들 수 없습니다: {}",
        parent.display()
    )
}

fn random_token() -> anyhow::Result<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("안전한 임시 작업공간 이름용 난수 생성 실패: {error}"))?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut token, "{byte:02x}").expect("String 쓰기는 실패하지 않음");
    }
    Ok(token)
}

impl Drop for StagedOutput {
    fn drop(&mut self) {
        if !self.preserve_workspace {
            let _ = fs::remove_dir_all(&self.workspace);
        }
    }
}

impl DestinationSnapshot {
    fn identity(&self) -> Option<&FileIdentity> {
        match self {
            Self::Missing => None,
            Self::Regular { identity, .. } => Some(identity),
        }
    }
}

/// The checks of [`inspect_destination`] that read no content: `None` when nothing is there, else
/// a regular file that is no symbolic link and has no other hard link.
fn inspect_destination_metadata(
    destination: &Path,
) -> anyhow::Result<Option<(fs::Metadata, FileIdentity)>> {
    match fs::symlink_metadata(destination)
        .map_err(|error| hwpx::long_name::explain(error, destination))
    {
        Ok(metadata) => {
            let file_type = metadata.file_type();
            if file_type.is_symlink() {
                anyhow::bail!(
                    "출력 경로가 심볼릭 링크입니다. 안전한 게시를 위해 거부합니다: {}",
                    destination.display()
                );
            }
            if !file_type.is_file() {
                anyhow::bail!(
                    "출력 경로가 일반 파일이 아닙니다: {}",
                    destination.display()
                );
            }
            let identity = FileIdentity::from_metadata(&metadata, destination)?;
            if identity.has_multiple_links() {
                anyhow::bail!(
                    "출력 파일에 하드 링크 별칭이 있어 안전하게 교체할 수 없습니다: {}",
                    destination.display()
                );
            }
            Ok(Some((metadata, identity)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e)
            .with_context(|| format!("출력 경로를 확인할 수 없습니다: {}", destination.display())),
    }
}

fn inspect_destination(destination: &Path) -> anyhow::Result<DestinationSnapshot> {
    let Some((metadata, identity)) = inspect_destination_metadata(destination)? else {
        return Ok(DestinationSnapshot::Missing);
    };
    let content = inspect_file_content(destination, &metadata)?;
    Ok(DestinationSnapshot::Regular {
        identity,
        content,
        permission_state: PermissionState::from_metadata(&metadata),
        #[cfg(not(windows))]
        permissions: metadata.permissions(),
        #[cfg(windows)]
        dacl: windows_security_descriptor(
            destination,
            windows_sys::Win32::Security::DACL_SECURITY_INFORMATION,
        )?,
    })
}

fn inspect_file_content(
    path: &Path,
    path_metadata: &fs::Metadata,
) -> anyhow::Result<FileContentState> {
    let expected_identity = FileIdentity::from_metadata(path_metadata, path)?;
    let expected_len = path_metadata.len();
    let expected_modified = path_metadata
        .modified()
        .with_context(|| format!("파일 수정 시각을 확인할 수 없습니다: {}", path.display()))?;

    let mut file = fs::File::open(path)
        .with_context(|| format!("파일 내용을 검사할 수 없습니다: {}", path.display()))?;
    let before = file
        .metadata()
        .with_context(|| format!("열린 파일의 상태를 확인할 수 없습니다: {}", path.display()))?;
    let before_identity = FileIdentity::from_metadata(&before, path)?;
    let before_modified = before
        .modified()
        .with_context(|| format!("파일 수정 시각을 확인할 수 없습니다: {}", path.display()))?;
    if before_identity != expected_identity
        || before.len() != expected_len
        || before_modified != expected_modified
    {
        anyhow::bail!(
            "파일 상태가 검사 중 바뀌어 안전하게 스냅샷할 수 없습니다: {}",
            path.display()
        );
    }

    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("파일 내용을 읽을 수 없습니다: {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    let after = file
        .metadata()
        .with_context(|| format!("열린 파일의 상태를 확인할 수 없습니다: {}", path.display()))?;
    let after_identity = FileIdentity::from_metadata(&after, path)?;
    let after_modified = after
        .modified()
        .with_context(|| format!("파일 수정 시각을 확인할 수 없습니다: {}", path.display()))?;
    if after_identity != expected_identity
        || after.len() != expected_len
        || after_modified != expected_modified
    {
        anyhow::bail!(
            "파일 내용이 검사 중 바뀌어 안전하게 스냅샷할 수 없습니다: {}",
            path.display()
        );
    }

    let path_after = fs::symlink_metadata(path)
        .with_context(|| format!("파일 경로를 다시 확인할 수 없습니다: {}", path.display()))?;
    if path_after.file_type().is_symlink() || !path_after.file_type().is_file() {
        anyhow::bail!(
            "파일 경로가 검사 중 일반 파일이 아닌 항목으로 바뀌었습니다: {}",
            path.display()
        );
    }
    let path_after_identity = FileIdentity::from_metadata(&path_after, path)?;
    let path_after_modified = path_after
        .modified()
        .with_context(|| format!("파일 수정 시각을 확인할 수 없습니다: {}", path.display()))?;
    if path_after_identity != expected_identity
        || path_after.len() != expected_len
        || path_after_modified != expected_modified
    {
        anyhow::bail!(
            "파일 경로 상태가 검사 중 바뀌어 안전하게 스냅샷할 수 없습니다: {}",
            path.display()
        );
    }

    Ok(FileContentState {
        len: expected_len,
        modified: expected_modified,
        sha256: hasher.finalize().into(),
    })
}

fn recheck_destination(destination: &Path, snapshot: &DestinationSnapshot) -> anyhow::Result<()> {
    let current = inspect_destination(destination)?;
    match (snapshot, current) {
        (DestinationSnapshot::Missing, DestinationSnapshot::Missing) => Ok(()),
        (
            DestinationSnapshot::Regular {
                identity: expected,
                content: expected_content,
                permission_state: expected_permissions,
                #[cfg(windows)]
                    dacl: expected_dacl,
                ..
            },
            DestinationSnapshot::Regular {
                identity: actual,
                content: actual_content,
                permission_state: actual_permissions,
                #[cfg(windows)]
                    dacl: actual_dacl,
                ..
            },
        ) if expected == &actual
            && expected_content == &actual_content
            && expected_permissions == &actual_permissions
            && {
                #[cfg(windows)]
                {
                    expected_dacl == &actual_dacl
                }
                #[cfg(not(windows))]
                {
                    true
                }
            } =>
        {
            Ok(())
        }
        (DestinationSnapshot::Missing, DestinationSnapshot::Regular { .. }) => {
            anyhow::bail!(
                "출력 준비 중 대상 경로가 새로 생성되어 게시를 중단합니다: {}",
                destination.display()
            )
        }
        (DestinationSnapshot::Regular { .. }, DestinationSnapshot::Missing) => {
            anyhow::bail!(
                "출력 준비 중 기존 대상 파일이 사라져 게시를 중단합니다: {}",
                destination.display()
            )
        }
        (
            DestinationSnapshot::Regular {
                identity: expected,
                content: expected_content,
                ..
            },
            DestinationSnapshot::Regular {
                identity: actual,
                content: actual_content,
                ..
            },
        ) if expected == &actual && expected_content == &actual_content => {
            anyhow::bail!(
                "출력 준비 중 대상 파일 권한/ACL이 바뀌어 게시를 중단합니다: {}",
                destination.display()
            )
        }
        (
            DestinationSnapshot::Regular {
                identity: expected, ..
            },
            DestinationSnapshot::Regular {
                identity: actual, ..
            },
        ) if expected == &actual => {
            anyhow::bail!(
                "출력 준비 중 대상 파일 내용이 바뀌어 게시를 중단합니다: {}",
                destination.display()
            )
        }
        (DestinationSnapshot::Regular { .. }, DestinationSnapshot::Regular { .. }) => {
            anyhow::bail!(
                "출력 준비 중 대상 파일이 다른 파일로 바뀌어 게시를 중단합니다: {}",
                destination.display()
            )
        }
    }
}

fn reject_unsafe_alias(
    input: Option<&Path>,
    destination: &Path,
    destination_identity: Option<&FileIdentity>,
) -> anyhow::Result<bool> {
    let Some(input) = input else {
        return Ok(false);
    };
    if input == destination {
        let metadata = fs::symlink_metadata(input).with_context(|| {
            format!("제자리 출력 입력을 확인할 수 없습니다: {}", input.display())
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            anyhow::bail!(
                "제자리 출력은 심볼릭 링크가 아닌 일반 파일에서만 지원합니다: {}",
                input.display()
            );
        }
        if destination_identity.is_none() {
            anyhow::bail!("제자리 출력 입력 파일이 없습니다: {}", input.display());
        }
        return Ok(true);
    }

    let input_link = match fs::symlink_metadata(input) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("입력 경로를 확인할 수 없습니다: {}", input.display()));
        }
    };
    let input_followed = match fs::metadata(input) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(e)
                .with_context(|| format!("입력 경로를 확인할 수 없습니다: {}", input.display()));
        }
    };
    let Some(destination_identity) = destination_identity else {
        return Ok(false);
    };
    let input_identity = FileIdentity::from_metadata(&input_followed, input)?;
    if &input_identity == destination_identity {
        if input_link.file_type().is_symlink() {
            anyhow::bail!(
                "입력과 출력이 심볼릭 링크로 같은 파일을 가리킵니다. \
                 심볼릭 링크 별칭을 통한 제자리 출력은 지원하지 않습니다: {} -> {}",
                input.display(),
                destination.display()
            );
        }
        // inspect_destination_metadata established a link count of one. The same regular-file identity
        // therefore represents another spelling of the same directory entry, such as `./file`
        // or an absolute path, rather than a hard-link alias.
        return Ok(true);
    }
    Ok(false)
}

#[cfg(unix)]
#[derive(Clone, Debug, Eq, PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    links: u64,
}

#[cfg(unix)]
impl FileIdentity {
    fn from_metadata(metadata: &fs::Metadata, _path: &Path) -> anyhow::Result<Self> {
        use std::os::unix::fs::MetadataExt as _;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            links: metadata.nlink(),
        })
    }

    fn has_multiple_links(&self) -> bool {
        self.links > 1
    }

    /// Whether both identities name the same file (device and inode), whatever the link count.
    fn same_file(&self, other: &Self) -> bool {
        self.device == other.device && self.inode == other.inode
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, Eq, PartialEq)]
struct FileIdentity {
    volume: u32,
    index: u64,
    links: u32,
}

#[cfg(windows)]
impl FileIdentity {
    fn from_metadata(_metadata: &fs::Metadata, path: &Path) -> anyhow::Result<Self> {
        use std::os::windows::ffi::OsStrExt as _;
        use std::ptr;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            GetFileInformationByHandle, OPEN_EXISTING,
        };

        let wide_path = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(output_helper_error(
                "파일 식별자 확인",
                "Windows 파일 식별자용 핸들을 열 수 없습니다",
            ));
        }

        let mut information = BY_HANDLE_FILE_INFORMATION::default();
        let loaded = unsafe { GetFileInformationByHandle(handle, &mut information) };
        unsafe {
            CloseHandle(handle);
        }
        if loaded == 0 {
            return Err(output_helper_error(
                "파일 식별자 확인",
                "Windows 파일 식별자를 확인할 수 없습니다",
            ));
        }
        Ok(Self {
            volume: information.dwVolumeSerialNumber,
            index: (u64::from(information.nFileIndexHigh) << 32)
                | u64::from(information.nFileIndexLow),
            links: information.nNumberOfLinks,
        })
    }

    fn has_multiple_links(&self) -> bool {
        self.links > 1
    }

    /// Whether both identities name the same file (volume serial and file index).
    fn same_file(&self, other: &Self) -> bool {
        self.volume == other.volume && self.index == other.index
    }
}

#[cfg(not(any(unix, windows)))]
#[derive(Clone, Debug, Eq, PartialEq)]
struct FileIdentity {
    canonical_path: PathBuf,
}

#[cfg(not(any(unix, windows)))]
impl FileIdentity {
    fn from_metadata(_metadata: &fs::Metadata, path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            canonical_path: path.canonicalize().map_err(|_| {
                output_helper_error("파일 식별자 확인", "정규 파일 경로를 확인할 수 없습니다")
            })?,
        })
    }

    fn has_multiple_links(&self) -> bool {
        false
    }

    /// Whether both identities name the same file (the canonical path).
    fn same_file(&self, other: &Self) -> bool {
        self.canonical_path == other.canonical_path
    }
}

#[cfg(unix)]
fn create_private_workspace(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};

    fs::DirBuilder::new().mode(0o700).create(path)?;
    // Enforce exactly 0700 regardless of unusual filesystem creation modes or the caller's umask.
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
fn create_private_workspace(path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows_sys::Win32::Storage::FileSystem::CreateDirectoryW;

    // The protected DACL grants full access only to the object owner (OW). OI/CI propagate
    // that restriction to staged files and directories inside the workspace. Passing
    // SECURITY_ATTRIBUTES directly to CreateDirectoryW avoids a race between creation and ACL setup.
    let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)\0".encode_utf16().collect();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let converted = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    if converted == 0 {
        return Err(std::io::Error::last_os_error());
    }

    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let created = unsafe { CreateDirectoryW(wide_path.as_ptr(), &attributes) };
    let create_error = (created == 0).then(std::io::Error::last_os_error);
    unsafe {
        LocalFree(descriptor);
    }
    match create_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(windows)]
fn windows_security_descriptor(path: &Path, requested_information: u32) -> anyhow::Result<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr;
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::Security::GetFileSecurityW;

    let wide_path = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let mut needed = 0_u32;
    let first = unsafe {
        GetFileSecurityW(
            wide_path.as_ptr(),
            requested_information,
            ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if first != 0
        || std::io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
    {
        anyhow::bail!(
            "Windows 보안 설명자 크기를 확인할 수 없습니다: {} ({})",
            path.display(),
            std::io::Error::last_os_error()
        );
    }
    let mut descriptor = vec![0_u8; needed as usize];
    let loaded = unsafe {
        GetFileSecurityW(
            wide_path.as_ptr(),
            requested_information,
            descriptor.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    if loaded == 0 {
        let error = std::io::Error::last_os_error();
        return Err(std::io::Error::new(
            error.kind(),
            format!("GetFileSecurityW: {error}"),
        ))
        .with_context(|| format!("Windows 보안 설명자를 읽을 수 없습니다: {}", path.display()));
    }
    Ok(descriptor)
}

#[cfg(windows)]
fn windows_set_dacl(path: &Path, descriptor: &mut [u8]) -> anyhow::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, SetFileSecurityW};

    let wide_path = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let applied = unsafe {
        SetFileSecurityW(
            wide_path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            descriptor.as_mut_ptr().cast(),
        )
    };
    if applied == 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("Windows 출력 ACL을 적용할 수 없습니다: {}", path.display()));
    }
    Ok(())
}

#[cfg(windows)]
fn windows_copy_dacl(source: &Path, destination: &Path) -> anyhow::Result<()> {
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    let mut descriptor = windows_security_descriptor(source, DACL_SECURITY_INFORMATION)?;
    windows_set_dacl(destination, &mut descriptor).with_context(|| {
        format!(
            "기존 출력의 Windows ACL을 승계하지 못했습니다: {} -> {}",
            source.display(),
            destination.display()
        )
    })
}

#[cfg(windows)]
fn windows_apply_parent_default_dacl(
    path: &Path,
    destination: &Path,
    is_directory: bool,
) -> anyhow::Result<()> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    windows_apply_inherited_dacl(path, parent, is_directory)
}

/// A Windows token handle closed on drop.
#[cfg(windows)]
struct WindowsToken(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WindowsToken {
    fn drop(&mut self) {
        // SAFETY: Construction stores a valid handle, which is closed exactly once here.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// `CreatePrivateObjectSecurityEx` requires an impersonation token. The CLI does not
/// impersonate, so it duplicates the process token.
#[cfg(windows)]
fn windows_impersonation_token() -> anyhow::Result<WindowsToken> {
    use std::ptr;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::{
        DuplicateToken, SecurityImpersonation, TOKEN_DUPLICATE, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut primary: HANDLE = ptr::null_mut();
    // SAFETY: Passes only an output-handle pointer and uses it only on success.
    let opened = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut primary,
        )
    };
    if opened == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Windows 프로세스 토큰을 열 수 없습니다");
    }
    let primary = WindowsToken(primary);

    let mut impersonation: HANDLE = ptr::null_mut();
    // SAFETY: primary is a live token handle; only the output handle is newly received.
    let duplicated =
        unsafe { DuplicateToken(primary.0, SecurityImpersonation, &mut impersonation) };
    if duplicated == 0 {
        return Err(std::io::Error::last_os_error())
            .context("Windows 토큰을 임퍼소네이션 토큰으로 복제할 수 없습니다");
    }
    Ok(WindowsToken(impersonation))
}

#[cfg(windows)]
fn windows_apply_inherited_dacl(
    path: &Path,
    parent: &Path,
    is_directory: bool,
) -> anyhow::Result<()> {
    use std::ptr;
    use windows_sys::Win32::Security::{
        CreatePrivateObjectSecurityEx, DACL_SECURITY_INFORMATION, DestroyPrivateObjectSecurity,
        GENERIC_MAPPING, PSECURITY_DESCRIPTOR, SEF_DACL_AUTO_INHERIT, SetFileSecurityW,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ALL_ACCESS, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    };

    let mut parent_descriptor = windows_security_descriptor(parent, DACL_SECURITY_INFORMATION)?;
    let mapping = GENERIC_MAPPING {
        GenericRead: FILE_GENERIC_READ,
        GenericWrite: FILE_GENERIC_WRITE,
        GenericExecute: FILE_GENERIC_EXECUTE,
        GenericAll: FILE_ALL_ACCESS,
    };
    // A NULL Token uses the thread's effective token, yielding ERROR_NO_TOKEN (1008) in
    // an ordinary process without impersonation. Duplicate the process token as an
    // impersonation token and pass it explicitly.
    let token = windows_impersonation_token()?;
    let mut inherited_descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let created = unsafe {
        CreatePrivateObjectSecurityEx(
            parent_descriptor.as_mut_ptr().cast(),
            ptr::null_mut(),
            &mut inherited_descriptor,
            ptr::null(),
            if is_directory { 1 } else { 0 },
            SEF_DACL_AUTO_INHERIT,
            token.0,
            &mapping,
        )
    };
    if created == 0 {
        let error = std::io::Error::last_os_error();
        return Err(std::io::Error::new(
            error.kind(),
            format!("CreatePrivateObjectSecurityEx: {error}"),
        ))
        .with_context(|| {
            format!(
                "부모 디렉터리에서 Windows 기본 ACL을 계산할 수 없습니다: {}",
                parent.display()
            )
        });
    }

    let result = (|| -> anyhow::Result<()> {
        use std::os::windows::ffi::OsStrExt as _;

        let wide_path = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let applied = unsafe {
            SetFileSecurityW(
                wide_path.as_ptr(),
                DACL_SECURITY_INFORMATION,
                inherited_descriptor,
            )
        };
        if applied == 0 {
            let error = std::io::Error::last_os_error();
            return Err(std::io::Error::new(
                error.kind(),
                format!("SetFileSecurityW: {error}"),
            ))
            .with_context(|| {
                format!(
                    "새 출력에 부모 디렉터리의 Windows 기본 ACL을 적용할 수 없습니다: {}",
                    path.display()
                )
            });
        }
        Ok(())
    })();
    let destroyed = unsafe { DestroyPrivateObjectSecurity(&inherited_descriptor) };
    if destroyed == 0 && result.is_ok() {
        return Err(std::io::Error::last_os_error())
            .context("Windows 임시 보안 설명자를 해제할 수 없습니다");
    }
    result
}

#[cfg(windows)]
fn windows_prepare_staged_tree(
    staged: &Path,
    destination: &Path,
    snapshot: &DirectorySnapshot,
) -> anyhow::Result<()> {
    match snapshot {
        DirectorySnapshot::Directory { dacl, .. } => {
            let mut dacl = dacl.clone();
            windows_set_dacl(staged, &mut dacl).with_context(|| {
                format!(
                    "기존 미디어 루트의 Windows ACL을 승계하지 못했습니다: {}",
                    destination.display()
                )
            })?;
        }
        DirectorySnapshot::Missing => {
            windows_apply_parent_default_dacl(staged, destination, true)?;
        }
    }

    let original = match snapshot {
        DirectorySnapshot::Directory { tree, .. } => Some(tree),
        DirectorySnapshot::Missing => None,
    };
    let staged_tree = inspect_tree(staged)?;
    for entry in &staged_tree.entries {
        let staged_path = staged.join(&entry.relative);
        let is_directory = matches!(entry.kind, TreeEntryKind::Directory);
        let existing = original.and_then(|tree| {
            tree.entries
                .binary_search_by(|candidate| candidate.relative.cmp(&entry.relative))
                .ok()
                .map(|index| &tree.entries[index])
                .filter(|candidate| {
                    matches!(
                        (&candidate.kind, &entry.kind),
                        (TreeEntryKind::Directory, TreeEntryKind::Directory)
                            | (TreeEntryKind::File { .. }, TreeEntryKind::File { .. })
                    )
                })
        });
        if let Some(existing) = existing {
            let mut dacl = existing.dacl.clone();
            windows_set_dacl(&staged_path, &mut dacl).with_context(|| {
                format!(
                    "기존 미디어 항목의 Windows ACL을 승계하지 못했습니다: {}",
                    destination.join(&entry.relative).display()
                )
            })?;
        } else {
            let staged_parent = staged_path.parent().with_context(|| {
                format!(
                    "미디어 항목의 부모 경로를 확인할 수 없습니다: {}",
                    staged_path.display()
                )
            })?;
            // The parent staged entry already received its final ACL in the earlier sorted walk.
            // Derive the new child's inherited DACL from that descriptor so the private workspace's
            // owner-only ACL does not remain after publication.
            windows_apply_inherited_dacl(&staged_path, staged_parent, is_directory)?;
        }
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn create_private_workspace(path: &Path) -> std::io::Result<()> {
    // Unlike the supported Unix/Windows paths, this fallback cannot guarantee an owner-only ACL.
    // No current deployment uses it; new platforms need a dedicated implementation.
    fs::create_dir(path)
}

#[cfg(unix)]
fn sync_parent_directory(destination: &Path) -> anyhow::Result<()> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("출력 디렉터리 동기화 실패: {}", parent.display()))
}

#[cfg(not(unix))]
fn sync_parent_directory(_destination: &Path) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(any(not(any(unix, windows)), test))]
trait RecoveryFs {
    fn exists(&self, path: &Path) -> bool;
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()>;
    fn copy(&self, from: &Path, to: &Path) -> std::io::Result<u64>;
    fn remove_file(&self, path: &Path) -> std::io::Result<()>;
}

#[cfg(not(any(unix, windows)))]
struct RealRecoveryFs;

#[cfg(not(any(unix, windows)))]
impl RecoveryFs for RealRecoveryFs {
    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)
    }

    fn copy(&self, from: &Path, to: &Path) -> std::io::Result<u64> {
        fs::copy(from, to)
    }

    fn remove_file(&self, path: &Path) -> std::io::Result<()> {
        fs::remove_file(path)
    }
}

#[cfg(any(not(unix), test))]
enum RecoveryState {
    Published {
        warning: Option<String>,
    },
    FailedRestored {
        error: anyhow::Error,
    },
    FailedBackupPreserved {
        error: anyhow::Error,
        backup: PathBuf,
    },
}

#[cfg(windows)]
fn windows_replace_preserving_acl(
    staged: &Path,
    destination: &Path,
    backup: &Path,
) -> RecoveryState {
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr;
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let staged_wide = wide(staged);
    let destination_wide = wide(destination);
    let backup_wide = wide(backup);
    let replaced = unsafe {
        // flags=0 does not ignore ACL/stream merge errors. On success, ReplaceFileW atomically
        // transfers the destination DACL to the new file and retains the original as the backup.
        ReplaceFileW(
            destination_wide.as_ptr(),
            staged_wide.as_ptr(),
            backup_wide.as_ptr(),
            0,
            ptr::null(),
            ptr::null(),
        )
    };
    if replaced != 0 {
        let warning = fs::remove_file(backup).err().map(|error| {
            format!(
                "새 출력은 게시했지만 기존 파일 백업을 정리하지 못했습니다: {} ({error})",
                backup.display()
            )
        });
        return RecoveryState::Published { warning };
    }

    let replace_error = std::io::Error::last_os_error();
    if !backup.exists() {
        return RecoveryState::FailedRestored {
            error: anyhow::Error::new(replace_error).context(format!(
                "Windows ReplaceFileW 게시에 실패했습니다. 기존 대상과 임시 출력을 보존했습니다: {}",
                destination.display()
            )),
        };
    }

    if destination.exists()
        && let Err(remove_error) = fs::remove_file(destination)
    {
        return RecoveryState::FailedBackupPreserved {
            error: anyhow::anyhow!(
                "Windows ReplaceFileW 실패 후 대상 정리에도 실패했습니다 \
                 (게시: {replace_error}; 정리: {remove_error})"
            ),
            backup: backup.to_path_buf(),
        };
    }
    match fs::rename(backup, destination) {
        Ok(()) => RecoveryState::FailedRestored {
            error: anyhow::Error::new(replace_error).context(format!(
                "Windows ReplaceFileW 게시에 실패해 기존 파일을 복원했습니다: {}",
                destination.display()
            )),
        },
        Err(rename_restore_error) => match fs::copy(backup, destination) {
            Ok(_) => RecoveryState::FailedBackupPreserved {
                error: anyhow::anyhow!(
                    "Windows ReplaceFileW 실패 후 rename 복원에 실패해 백업을 복사로 복원했습니다 \
                     (게시: {replace_error}; rename 복원: {rename_restore_error})"
                ),
                backup: backup.to_path_buf(),
            },
            Err(copy_restore_error) => RecoveryState::FailedBackupPreserved {
                error: anyhow::anyhow!(
                    "Windows ReplaceFileW 실패 후 원본 복원도 실패했습니다 \
                     (게시: {replace_error}; rename 복원: {rename_restore_error}; \
                     copy 복원: {copy_restore_error})"
                ),
                backup: backup.to_path_buf(),
            },
        },
    }
}

/// Explicit recovery state machine for platforms without rename-over-existing guarantees.
#[cfg(any(not(any(unix, windows)), test))]
fn publish_with_recovery(
    ops: &impl RecoveryFs,
    staged: &Path,
    destination: &Path,
    backup: &Path,
) -> RecoveryState {
    if !ops.exists(destination) {
        return match ops.rename(staged, destination) {
            Ok(()) => RecoveryState::Published { warning: None },
            Err(error) => RecoveryState::FailedRestored {
                error: anyhow::Error::new(error).context(format!(
                    "검증된 임시 출력을 최종 경로에 게시하지 못했습니다: {}",
                    destination.display()
                )),
            },
        };
    }

    if let Err(error) = ops.rename(destination, backup) {
        return RecoveryState::FailedRestored {
            error: anyhow::Error::new(error).context(format!(
                "기존 출력 파일을 안전하게 백업하지 못했습니다: {}",
                destination.display()
            )),
        };
    }
    match ops.rename(staged, destination) {
        Ok(()) => {
            let warning = ops.remove_file(backup).err().map(|error| {
                format!(
                    "새 출력은 게시했지만 기존 파일 백업을 정리하지 못했습니다: {} ({error})",
                    backup.display()
                )
            });
            RecoveryState::Published { warning }
        }
        Err(publish_error) => match ops.rename(backup, destination) {
            Ok(()) => RecoveryState::FailedRestored {
                error: anyhow::Error::new(publish_error).context(format!(
                    "검증된 임시 출력을 게시하지 못해 기존 파일을 복원했습니다: {}",
                    destination.display()
                )),
            },
            Err(rename_restore_error) => match ops.copy(backup, destination) {
                Ok(_) => RecoveryState::FailedBackupPreserved {
                    error: anyhow::anyhow!(
                        "출력 게시 실패 후 rename 복원에 실패해 백업을 복사로 복원했습니다 \
                         (게시: {publish_error}; rename 복원: {rename_restore_error})"
                    ),
                    backup: backup.to_path_buf(),
                },
                Err(copy_restore_error) => RecoveryState::FailedBackupPreserved {
                    error: anyhow::anyhow!(
                        "출력 게시 실패 후 원본 복원도 실패했습니다 \
                         (게시: {publish_error}; rename 복원: {rename_restore_error}; \
                         copy 복원: {copy_restore_error})"
                    ),
                    backup: backup.to_path_buf(),
                },
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn snapshot_output_set_changed_case(changed: usize) {
        let dir = test_dir(&format!("snapshot-output-set-{changed}"));
        let input = dir.join("source.hwpx");
        fs::write(&input, b"source").unwrap();
        let destinations: Vec<_> = ["result.hwpx", "receipt.json", "preview.json"]
            .iter()
            .map(|name| (dir.join(name), true))
            .collect();
        for (destination, _) in &destinations {
            fs::write(destination, b"original").unwrap();
        }
        let result = write_snapshot_output_set(
            Emitted::Other,
            &input,
            &[],
            1024,
            &destinations,
            |snapshot, stages, _| {
                assert_eq!(fs::read(snapshot)?, b"source");
                fs::write(&destinations[changed].0, b"external update")?;
                for stage in stages {
                    fs::write(stage, b"candidate")?;
                }
                Ok(())
            },
        );
        assert!(
            result.is_err(),
            "command-start destination {changed} must not be overwritten after external mutation"
        );
        for (index, (destination, _)) in destinations.iter().enumerate() {
            assert_eq!(
                fs::read(destination).unwrap(),
                if index == changed {
                    b"external update".as_slice()
                } else {
                    b"original".as_slice()
                }
            );
        }
        assert_no_debris(&dir);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snapshot_output_set_rejects_native_changed_during_prepare() {
        snapshot_output_set_changed_case(0);
    }
    #[test]
    fn snapshot_output_set_rejects_receipt_changed_during_prepare() {
        snapshot_output_set_changed_case(1);
    }
    #[test]
    fn snapshot_output_set_rejects_preview_changed_during_prepare() {
        snapshot_output_set_changed_case(2);
    }

    #[test]
    fn snapshot_output_set_reserves_dry_run_names_using_the_destination_filesystem() {
        for (first, second) in [("native.hwpx", "NATIVE.HWPX"), ("café.json", "café.json")] {
            let dir = test_dir("snapshot-reserved-names");
            let input = dir.join("source.hwpx");
            fs::write(&input, b"source").unwrap();
            let native = dir.join(first);
            let receipt = dir.join(second);
            fs::write(&native, b"probe").unwrap();
            let folded = receipt.exists();
            fs::remove_file(&native).unwrap();
            let outputs = vec![(native.clone(), false), (receipt.clone(), true)];
            let result = write_snapshot_output_set(
                Emitted::Other,
                &input,
                &[],
                1024,
                &outputs,
                |_, stages, _| {
                    for stage in stages {
                        fs::write(stage, b"candidate")?;
                    }
                    Ok(())
                },
            );
            if folded {
                assert!(
                    result.is_err(),
                    "a folded reserved native name must not receive JSON in dry-run"
                );
                assert!(!native.exists());
                assert!(!receipt.exists());
            } else {
                assert!(result.is_ok());
                assert!(!native.exists());
                assert_eq!(fs::read(&receipt).unwrap(), b"candidate");
            }
            assert_no_debris(&dir);
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    /// An `.hwpx` package holding the pre-#877 covered-row shape: a three-row table whose second
    /// row no cell starts (the writer collapses it, so Section0 is rewritten afterwards).
    fn covered_row_package(dir: &Path) -> PathBuf {
        use std::io::{Read, Write};
        let doc = hwp_convert::from_markdown(
            "Body.\n\n<table><tr><td rowspan=\"2\">A</td><td rowspan=\"2\">B</td></tr><tr></tr>\
             <tr><td>c</td><td>d</td></tr></table>\n",
        );
        let fresh = dir.join("fresh.hwpx");
        hwpx::write_document(&doc, &fresh).unwrap();
        let gap = dir.join("gap-package");
        let mut zin = zip::ZipArchive::new(fs::File::open(&fresh).unwrap()).unwrap();
        let mut zout = zip::ZipWriter::new(fs::File::create(&gap).unwrap());
        for i in 0..zin.len() {
            let mut entry = zin.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == "Contents/section0.xml" {
                let xml = String::from_utf8(bytes).unwrap();
                bytes = xml
                    .replace("rowCnt=\"2\"", "rowCnt=\"3\"")
                    .replace("rowAddr=\"1\"", "rowAddr=\"2\"")
                    .replacen("rowSpan=\"1\"", "rowSpan=\"2\"", 2)
                    .into_bytes();
            }
            let options =
                zip::write::SimpleFileOptions::default().compression_method(entry.compression());
            zout.start_file(name, options).unwrap();
            zout.write_all(&bytes).unwrap();
        }
        zout.finish().unwrap();
        gap
    }

    /// #904: the staged guard keys on the format the caller says it emitted, never on the
    /// destination name: an extensionless HWPX write is checked, and the same bytes published as
    /// a byte copy are not.
    #[test]
    fn staged_guard_keys_on_the_emitted_format() {
        let dir = test_dir("staged-guard-emitted");
        let gap = covered_row_package(&dir);
        let publish = |emitted: Emitted, name: &str| {
            write_validated(
                emitted,
                &dir.join(name),
                None,
                |staged| {
                    fs::copy(&gap, staged)?;
                    Ok(())
                },
                |_, _| Ok(()),
            )
        };
        let refused = publish(Emitted::Hwpx, "review");
        assert!(
            refused
                .as_ref()
                .is_err_and(|error| format!("{error:#}").contains("셀이 시작하지 않는 행을 남겨")),
            "an extensionless HWPX write is checked: {refused:?}"
        );
        assert!(!dir.join("review").exists());
        publish(Emitted::Other, "copy.hwpx").unwrap();
        assert!(dir.join("copy.hwpx").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// #904: a staged HWPX package the guard cannot read is an error, not a clean scan.
    #[test]
    fn staged_guard_refuses_an_unreadable_hwpx_package() {
        let dir = test_dir("staged-guard-unreadable");
        let broken = dir.join("broken.hwpx");
        let mut bytes = b"PK\x03\x04".to_vec();
        bytes.extend_from_slice(&[0u8; 60]);
        fs::write(&broken, &bytes).unwrap();
        let result = refuse_covered_rows(&broken);
        assert!(result.is_err(), "an unreadable staged .hwpx fails the scan");
        let _ = fs::remove_dir_all(&dir);
    }

    /// #1072: the two codes Windows gives for a working name that is too long count as such, and the
    /// message keeps the text of the system.
    #[cfg(windows)]
    #[test]
    fn a_working_name_too_long_for_windows_keeps_the_error_of_the_system() {
        let root = test_dir("windows-length");
        for (code, length, want) in [
            (123, 256, true),
            (123, 255, false),
            (2, 20, true),
            (5, 256, false),
        ] {
            let of = || std::io::Error::from_raw_os_error(code);
            let error = workspace_failure(of(), root.join("n".repeat(length)));
            assert_eq!(
                staging_name_too_long(&error),
                want,
                "{code} {length}: {error:#}"
            );
            assert!(
                format!("{error:#}").contains(&of().to_string()),
                "{error:#}"
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// #1072: a path too long for the system, in the directory itself, in a file in it, and in a tree
    /// that is copied to it. Nothing is left behind.
    #[cfg(unix)]
    #[test]
    fn a_path_too_long_to_stage_is_told_and_leaves_nothing() {
        let root = test_dir("deep").canonicalize().unwrap();
        // PATH_MAX, with the final NUL.
        let limit = if cfg!(target_os = "macos") {
            1024
        } else {
            4096
        };
        let length = |path: &Path| path.as_os_str().len();
        let mut seen = std::collections::BTreeSet::new();
        for room in (30..300).step_by(6) {
            let mut parent = root.join(room.to_string());
            while length(&parent) + 1 < limit - room {
                let left = limit - room - length(&parent) - 1;
                parent.push("d".repeat(left.min(200)));
            }
            fs::create_dir_all(&parent).unwrap();
            let media = parent.join("m");
            fs::create_dir_all(&media).unwrap();
            fs::write(media.join("i".repeat(20)), b"x").unwrap();
            // Copied before or after the long name, they must not keep a failed copy in place.
            let locked = ["a", "b", "y", "z"].map(|name| media.join(name));
            for directory in &locked {
                fs::create_dir(directory).unwrap();
                fs::write(directory.join("f"), b"x").unwrap();
                let mut permissions = fs::metadata(directory).unwrap().permissions();
                permissions.set_readonly(true);
                fs::set_permissions(directory, permissions).unwrap();
            }
            let results = [
                StagedOutput::new(Emitted::Other, &parent.join("o"), None).map(drop),
                NewFile::stage(&parent.join("r")).map(drop),
                StagedDirectory::new(&media).map(drop),
            ];
            seen.insert(results.each_ref().map(Result::is_ok));
            for error in results.into_iter().filter_map(Result::err) {
                assert!(staging_name_too_long(&error), "{room}: {error:#}");
            }
            assert_eq!(fs::read_dir(&parent).unwrap().count(), 1, "{room}");
            for directory in locked {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = fs::metadata(&directory).unwrap().permissions().mode();
                assert_eq!(mode & 0o222, 0, "the source keeps its permissions");
                fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
            }
            fs::remove_dir_all(&media).unwrap();
        }
        // The copy fails where the directory of the tree still fits.
        assert!(seen.contains(&[true, true, false]), "{seen:?}");
        assert!(
            seen.contains(&[true; 3]) && seen.contains(&[false; 3]),
            "{seen:?}"
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn test_dir(name: &str) -> PathBuf {
        let sequence = STAGING_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hwp-output-test-{}-{sequence}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn assert_output_helper_recovery(error: &anyhow::Error, phase: &str, private_root: &Path) {
        let private_root = private_root.to_string_lossy().into_owned();
        for message in [
            error.to_string(),
            format!("{error:#}"),
            format!("{error:?}"),
        ] {
            assert!(message.contains(phase), "missing helper phase: {message}");
            for remedy in ["권한", "여유 공간", "다시 실행"] {
                assert!(
                    message.contains(remedy),
                    "missing {remedy} remedy: {message}"
                );
            }
            assert!(
                !message.contains("PRIVATE_471") && !message.contains(private_root.as_str()),
                "helper errors must not expose output/staging paths: {message}"
            );
        }
        // The helper contract discards original I/O sources, including future path-bearing detail.
        assert_eq!(
            error.chain().count(),
            1,
            "helper refusals must discard their original I/O error chains"
        );
    }

    #[test]
    fn output_helper_sync_missing_stage_has_private_recovery_message() {
        let dir = test_dir("helper-missing-stage");
        let destination = dir.join("PRIVATE_471-output.hwpx");
        fs::write(&destination, b"original").unwrap();
        let error = {
            let staged = StagedOutput::new(Emitted::Other, &destination, None).unwrap();
            staged.sync_file().unwrap_err()
        };
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        assert_no_debris(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_output_helper_recovery(&error, "임시 출력 동기화 단계", &dir);
    }

    #[test]
    fn output_helper_sync_non_regular_stage_has_private_recovery_message() {
        let dir = test_dir("helper-non-regular-stage");
        let destination = dir.join("PRIVATE_471-output.hwpx");
        fs::write(&destination, b"original").unwrap();
        let error = {
            let staged = StagedOutput::new(Emitted::Other, &destination, None).unwrap();
            fs::create_dir(staged.path()).unwrap();
            staged.sync_file().unwrap_err()
        };
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        assert_no_debris(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_output_helper_recovery(&error, "임시 출력 동기화 단계", &dir);
    }

    #[cfg(windows)]
    #[test]
    fn output_helper_identity_probe_has_private_recovery_message() {
        let dir = test_dir("helper-identity-probe");
        let path = dir.join("PRIVATE_471-identity.hwpx");
        fs::write(&path, b"identity").unwrap();
        let metadata = fs::metadata(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let error = FileIdentity::from_metadata(&metadata, &path).unwrap_err();
        fs::remove_dir_all(&dir).unwrap();
        assert_output_helper_recovery(&error, "파일 식별자 확인 단계", &dir);
    }

    fn assert_no_debris(dir: &Path) {
        let leftovers: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                (name.contains(".hwp-output-") || name.contains(".hwp-media-")).then_some(name)
            })
            .collect();
        assert!(leftovers.is_empty(), "임시 작업공간 잔재: {leftovers:?}");
    }

    #[test]
    fn private_input_snapshot_hash_and_operation_use_the_same_bytes() {
        let dir = test_dir("private-input-snapshot");
        let input = dir.join("reference.hwpx");
        let destination = dir.join("result.hwpx");
        fs::write(&input, b"VERSION-A").unwrap();
        let expected_hash = Sha256::digest(b"VERSION-A")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();

        let (hash, observed) = write_with_private_input_snapshot(
            Emitted::Other,
            &destination,
            &input,
            1024,
            SnapshotOutputMode::PlanOnly,
            |snapshot, _, callback_hash| {
                fs::write(&input, b"VERSION-B")?;
                assert_eq!(callback_hash, expected_hash);
                Ok(fs::read(snapshot)?)
            },
            |_, _| Ok(()),
        )
        .unwrap();

        assert_eq!(hash, expected_hash);
        assert_eq!(observed, b"VERSION-A");
        assert_eq!(fs::read(&input).unwrap(), b"VERSION-B");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn snapshot_transaction_rejects_destination_replacement_before_publish() {
        let dir = test_dir("snapshot-destination-race");
        let input = dir.join("reference.hwpx");
        let destination = dir.join("result.hwpx");
        fs::write(&input, b"SOURCE").unwrap();
        fs::write(&destination, b"ORIGINAL").unwrap();

        let result = write_with_private_input_snapshot(
            Emitted::Other,
            &destination,
            &input,
            1024,
            SnapshotOutputMode::Publish,
            |_, staged, _| {
                fs::write(staged, b"GENERATED")?;
                fs::write(&destination, b"RACER")?;
                Ok(())
            },
            |_, _| Ok(()),
        );

        assert!(
            result.is_err(),
            "changed destination baseline must reject publish"
        );
        assert_eq!(fs::read(&destination).unwrap(), b"RACER");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partial_writer_failure_preserves_existing_destination() {
        let dir = test_dir("writer-failure");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| -> anyhow::Result<()> {
                fs::write(staged, b"PARTIAL")?;
                anyhow::bail!("강제 쓰기 실패")
            },
            |_, _| Ok(()),
        );

        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn verification_failure_preserves_existing_destination() {
        let dir = test_dir("verify-failure");
        let destination = dir.join("result.hwp");
        fs::write(&destination, b"ORIGINAL").unwrap();

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"COMPLETE")?;
                Ok(())
            },
            |_, _| anyhow::bail!("강제 검증 실패"),
        );

        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn destination_is_rechecked_before_publish() {
        use std::os::unix::fs::symlink;

        let dir = test_dir("recheck");
        let destination = dir.join("result.hwpx");
        let other = dir.join("other.hwpx");
        fs::write(&other, b"OTHER").unwrap();

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"NEW")?;
                symlink(&other, &destination)?;
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert!(result.is_err());
        assert!(
            fs::symlink_metadata(&destination)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read(&other).unwrap(), b"OTHER");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn same_file_content_race_is_detected_by_digest_even_with_restored_mtime() {
        let dir = test_dir("same-file-content-race");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();
        let original_modified = fs::metadata(&destination).unwrap().modified().unwrap();

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"NEW")?;
                fs::write(&destination, b"MUTATION")?;
                fs::OpenOptions::new()
                    .write(true)
                    .open(&destination)?
                    .set_times(fs::FileTimes::new().set_modified(original_modified))?;
                Ok(())
            },
            |_, _| Ok(()),
        );

        let error = format!("{:#}", result.unwrap_err());
        assert!(error.contains("대상 파일 내용이 바뀌어"));
        assert_eq!(fs::read(&destination).unwrap(), b"MUTATION");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn directory_destination_is_rejected_before_writer() {
        let dir = test_dir("directory");
        let destination = dir.join("result.hwpx");
        fs::create_dir(&destination).unwrap();
        let writer_called = Cell::new(false);

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |_| {
                writer_called.set(true);
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert!(result.is_err());
        assert!(!writer_called.get());
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn workspace_is_private_and_keeps_real_suffix() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = test_dir("private-workspace");
        let destination = dir.join("result.hwpx");
        write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                assert_eq!(staged.extension().and_then(|e| e.to_str()), Some("hwpx"));
                let workspace = staged.parent().unwrap();
                let mode = fs::metadata(workspace).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700);
                fs::write(staged, b"NEW")?;
                Ok(())
            },
            |_, _| Ok(()),
        )
        .unwrap();
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Removes control flags (such as `D:PAI`) from an SDDL DACL, retaining only its ACE list.
    #[cfg(windows)]
    fn dacl_aces(sddl: &str) -> &str {
        sddl.find('(').map_or("", |start| &sddl[start..])
    }

    #[cfg(windows)]
    fn windows_dacl_sddl(path: &Path) -> String {
        use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
        use std::ptr;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
            SDDL_REVISION_1, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

        let wide_path = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide_path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        let mut sddl = ptr::null_mut();
        let mut len = 0_u32;
        assert_ne!(
            unsafe {
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    descriptor,
                    SDDL_REVISION_1,
                    DACL_SECURITY_INFORMATION,
                    &mut sddl,
                    &mut len,
                )
            },
            0
        );
        let text = std::ffi::OsString::from_wide(unsafe {
            std::slice::from_raw_parts(sddl, len as usize)
        })
        .to_string_lossy()
        .into_owned();
        unsafe {
            LocalFree(sddl.cast());
            LocalFree(descriptor);
        }
        text
    }

    #[cfg(windows)]
    fn windows_set_sddl_dacl(path: &Path, sddl: &str) {
        use std::os::windows::ffi::OsStrExt as _;
        use std::ptr;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows_sys::Win32::Security::{
            DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetFileSecurityW,
        };

        let wide_sddl = sddl
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        assert_ne!(
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    wide_sddl.as_ptr(),
                    SDDL_REVISION_1,
                    &mut descriptor,
                    ptr::null_mut(),
                )
            },
            0
        );
        let wide_path = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        assert_ne!(
            unsafe { SetFileSecurityW(wide_path.as_ptr(), DACL_SECURITY_INFORMATION, descriptor,) },
            0
        );
        unsafe {
            LocalFree(descriptor);
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_workspace_has_one_owner_rights_ace() {
        use std::os::windows::ffi::OsStrExt as _;
        use std::ptr;
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Authorization::{
            ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
        };
        use windows_sys::Win32::Security::{
            ACCESS_ALLOWED_ACE, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
            PSECURITY_DESCRIPTOR, PSID,
        };

        let dir = test_dir("windows-private-workspace");
        let workspace = dir.join("private");
        create_private_workspace(&workspace).unwrap();
        let path: Vec<u16> = workspace
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let status = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        assert!(!dacl.is_null());
        assert_eq!(unsafe { (*dacl).AceCount }, 1, "상속 없는 owner-only DACL");

        let mut ace = ptr::null_mut();
        assert_ne!(unsafe { GetAce(dacl, 0, &mut ace) }, 0);
        let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
        let actual_sid = unsafe { ptr::addr_of_mut!((*allowed).SidStart).cast() };
        let owner_rights = "S-1-3-4\0".encode_utf16().collect::<Vec<_>>();
        let mut expected_sid: PSID = ptr::null_mut();
        assert_ne!(
            unsafe { ConvertStringSidToSidW(owner_rights.as_ptr(), &mut expected_sid) },
            0
        );
        assert_ne!(unsafe { EqualSid(actual_sid, expected_sid) }, 0);
        unsafe {
            LocalFree(expected_sid);
            LocalFree(descriptor);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_existing_destination_dacl_survives_replace_file() {
        let dir = test_dir("windows-existing-dacl");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();
        windows_set_sddl_dacl(&destination, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
        let expected = windows_dacl_sddl(&destination);

        write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| fs::write(staged, b"NEW").map_err(Into::into),
            |_, _| Ok(()),
        )
        .unwrap();

        assert_eq!(fs::read(&destination).unwrap(), b"NEW");
        // ReplaceFileW may preserve the ACEs while adding SE_DACL_AUTO_INHERITED (SDDL "AI").
        // P (protected) still blocks inheritance, so effective permissions remain unchanged.
        // Compare the ACE list.
        assert_eq!(
            dacl_aces(&windows_dacl_sddl(&destination)),
            dacl_aces(&expected)
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_concurrent_destination_dacl_change_aborts_without_clobbering_it() {
        let dir = test_dir("windows-existing-dacl-race");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();
        windows_set_sddl_dacl(&destination, "D:P(A;;FA;;;OW)");

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"NEW")?;
                windows_set_sddl_dacl(&destination, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert!(format!("{:#}", result.unwrap_err()).contains("권한/ACL"));
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL");
        assert_eq!(
            windows_dacl_sddl(&destination),
            windows_dacl_sddl(&{
                let probe = dir.join("probe.hwpx");
                fs::write(&probe, b"PROBE").unwrap();
                windows_set_sddl_dacl(&probe, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
                probe
            })
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_new_destination_uses_parent_default_dacl() {
        let dir = test_dir("windows-parent-dacl");
        let ordinary = dir.join("ordinary.hwpx");
        let destination = dir.join("result.hwpx");
        fs::write(&ordinary, b"ORDINARY").unwrap();

        write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| fs::write(staged, b"NEW").map_err(Into::into),
            |_, _| Ok(()),
        )
        .unwrap();

        assert_eq!(
            windows_dacl_sddl(&destination),
            windows_dacl_sddl(&ordinary),
            "새 출력은 private staging DACL이 아니라 부모의 기본 ACL을 상속해야 함"
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_paired_outputs_preserve_existing_file_and_directory_dacls() {
        let dir = test_dir("windows-pair-dacl");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        let image1 = media.join("image1.png");
        let nested = media.join("nested");
        fs::write(&image1, b"ORIGINAL IMAGE").unwrap();
        fs::create_dir(&nested).unwrap();
        let nested_existing = nested.join("existing.bin");
        fs::write(&nested_existing, b"EXISTING").unwrap();
        windows_set_sddl_dacl(&destination, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
        windows_set_sddl_dacl(&media, "D:P(A;OICI;FA;;;OW)(A;OICI;GR;;;WD)");
        windows_set_sddl_dacl(&image1, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
        windows_set_sddl_dacl(&nested, "D:P(A;OICI;FA;;;OW)(A;OICI;GR;;;WD)");
        windows_set_sddl_dacl(&nested_existing, "D:P(A;;FA;;;OW)(A;;GR;;;WD)");
        let inherited_probe = media.join("inherited-probe.bin");
        fs::write(&inherited_probe, b"PROBE").unwrap();
        let nested_probe = nested.join("inherited-probe.bin");
        fs::write(&nested_probe, b"PROBE").unwrap();
        let expected_file = windows_dacl_sddl(&destination);
        let expected_directory = windows_dacl_sddl(&media);
        let expected_image = windows_dacl_sddl(&image1);
        let expected_nested = windows_dacl_sddl(&nested);
        let expected_nested_existing = windows_dacl_sddl(&nested_existing);
        let expected_new = windows_dacl_sddl(&inherited_probe);
        let expected_nested_new = windows_dacl_sddl(&nested_probe);

        write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"NEW BODY")?;
                fs::write(staged_media.join("image2.png"), b"NEW IMAGE")?;
                fs::write(staged_media.join("nested/new.bin"), b"NEW NESTED")?;
                Ok(())
            },
            |_, _, _| Ok(()),
        )
        .unwrap();

        assert_eq!(windows_dacl_sddl(&destination), expected_file);
        assert_eq!(windows_dacl_sddl(&media), expected_directory);
        assert_eq!(windows_dacl_sddl(&image1), expected_image);
        assert_eq!(windows_dacl_sddl(&nested), expected_nested);
        assert_eq!(
            windows_dacl_sddl(&nested_existing),
            expected_nested_existing
        );
        assert_eq!(windows_dacl_sddl(&media.join("image2.png")), expected_new);
        assert_eq!(
            windows_dacl_sddl(&media.join("nested/new.bin")),
            expected_nested_new
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_new_paired_tree_uses_final_parent_inheritance_for_all_entries() {
        let dir = test_dir("windows-new-pair-tree-dacl");
        let ordinary = dir.join("ordinary.media");
        fs::create_dir(&ordinary).unwrap();
        fs::create_dir(ordinary.join("nested")).unwrap();
        fs::write(ordinary.join("root.bin"), b"ROOT").unwrap();
        fs::write(ordinary.join("nested/child.bin"), b"CHILD").unwrap();

        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"BODY")?;
                fs::create_dir_all(staged_media.join("nested"))?;
                fs::write(staged_media.join("root.bin"), b"ROOT")?;
                fs::write(staged_media.join("nested/child.bin"), b"CHILD")?;
                Ok(())
            },
            |_, _, _| Ok(()),
        )
        .unwrap();

        assert_eq!(windows_dacl_sddl(&media), windows_dacl_sddl(&ordinary));
        assert_eq!(
            windows_dacl_sddl(&media.join("root.bin")),
            windows_dacl_sddl(&ordinary.join("root.bin"))
        );
        assert_eq!(
            windows_dacl_sddl(&media.join("nested")),
            windows_dacl_sddl(&ordinary.join("nested"))
        );
        assert_eq!(
            windows_dacl_sddl(&media.join("nested/child.bin")),
            windows_dacl_sddl(&ordinary.join("nested/child.bin"))
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn successful_publish_preserves_destination_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = test_dir("mode");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o640)).unwrap();

        write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"NEW")?;
                Ok(())
            },
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"NEW");
        assert_eq!(
            fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_destination_mode_change_aborts_without_clobbering_it() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = test_dir("mode-race");
        let destination = dir.join("result.hwpx");
        fs::write(&destination, b"ORIGINAL").unwrap();
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o640)).unwrap();

        let result = write_validated(
            Emitted::Other,
            &destination,
            None,
            |staged| {
                fs::write(staged, b"NEW")?;
                fs::set_permissions(&destination, fs::Permissions::from_mode(0o600))?;
                Ok(())
            },
            |_, _| Ok(()),
        );
        assert!(format!("{:#}", result.unwrap_err()).contains("권한/ACL"));
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL");
        assert_eq!(
            fs::metadata(&destination).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    fn staged_file_set(destinations: &[PathBuf]) -> Vec<StagedOutput> {
        destinations
            .iter()
            .enumerate()
            .map(|(index, destination)| {
                let staged = StagedOutput::new(Emitted::Other, destination, None).unwrap();
                fs::write(staged.path(), format!("NEW-{index}")).unwrap();
                staged.sync_file().unwrap();
                staged
            })
            .collect()
    }

    #[test]
    fn output_set_late_failure_restores_all_existing_files() {
        let dir = test_dir("set-existing-rollback");
        let destinations = [dir.join("page-1.png"), dir.join("page-2.png")];
        fs::write(&destinations[0], b"OLD-0").unwrap();
        fs::write(&destinations[1], b"OLD-1").unwrap();
        let mut staged = staged_file_set(&destinations);

        let result = publish_output_set(&mut staged, &[], |step| {
            if step == SetPublishStep::Publish(1) {
                anyhow::bail!("강제 두 번째 게시 실패");
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&destinations[0]).unwrap(), b"OLD-0");
        assert_eq!(fs::read(&destinations[1]).unwrap(), b"OLD-1");
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_late_failure_removes_all_new_files() {
        let dir = test_dir("set-missing-rollback");
        let destinations = [dir.join("page-1.svg"), dir.join("page-2.svg")];
        let mut staged = staged_file_set(&destinations);

        let result = publish_output_set(&mut staged, &[], |step| {
            if step == SetPublishStep::Publish(1) {
                anyhow::bail!("강제 두 번째 게시 실패");
            }
            Ok(())
        });
        assert!(result.is_err());
        assert!(!destinations[0].exists());
        assert!(!destinations[1].exists());
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_restore_failure_preserves_backup() {
        let dir = test_dir("set-restore-backup");
        let destinations = [dir.join("page-1.png"), dir.join("page-2.png")];
        fs::write(&destinations[0], b"OLD-0").unwrap();
        fs::write(&destinations[1], b"OLD-1").unwrap();
        let mut staged = staged_file_set(&destinations);
        let backup = staged[0].workspace.join("destination.backup");

        let result = publish_output_set(&mut staged, &[], |step| match step {
            SetPublishStep::Publish(1) => anyhow::bail!("강제 두 번째 게시 실패"),
            SetPublishStep::Restore(0) => anyhow::bail!("강제 첫 번째 복원 실패"),
            _ => Ok(()),
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"OLD-0");
        assert_eq!(fs::read(&destinations[1]).unwrap(), b"OLD-1");
        staged[0].preserve_workspace = false;
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_rejects_one_file_spelled_two_ways_before_any_write() {
        let dir = test_dir("set-dotdot");
        // `out` does not exist yet: the usual case for a new --out-dir.
        let plain = dir.join("out").join("a.bin");
        let dotdot = dir.join("out").join("..").join("out").join("a.bin");
        let outputs = vec![
            (plain.clone(), b"FRAGMENT".to_vec()),
            (dotdot, b"REPORT".to_vec()),
        ];
        let error = write_validated_files(&outputs, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("중복"), "{error}");
        assert!(
            !dir.join("out").exists(),
            "nothing may be staged or published"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_treats_case_only_spellings_as_one_file_where_the_volume_does() {
        let dir = test_dir("set-case");
        fs::write(dir.join("CaseProbeFile"), b"x").unwrap();
        let really = dir.join("caseprobefile").exists();
        let outputs = vec![
            (dir.join("out").join("a.bin"), b"FRAGMENT".to_vec()),
            (dir.join("out").join("A.BIN"), b"REPORT".to_vec()),
        ];
        let folds = crate::commands::convert::path_is_case_insensitive(&dir);
        assert!(folds || !really, "the probe must not miss a folding volume");
        if folds {
            let result = write_validated_files(&outputs, None);
            assert!(
                result.is_err(),
                "one file spelled in two cases was accepted"
            );
            assert!(
                !dir.join("out").exists(),
                "nothing may be staged or published"
            );
        } else {
            // A case-sensitive volume holds two files, and both are written. (The publish step
            // stages beside each file, so its directory has to exist; the refusal above came
            // from the preflight, before any directory was needed.)
            fs::create_dir_all(dir.join("out")).unwrap();
            write_validated_files(&outputs, None).unwrap();
            assert_eq!(
                fs::read(dir.join("out").join("a.bin")).unwrap(),
                b"FRAGMENT"
            );
            assert_eq!(fs::read(dir.join("out").join("A.BIN")).unwrap(), b"REPORT");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// Whether `dir`'s filesystem treats the NFC and NFD spellings of a Korean name as one file,
    /// decided by the filesystem: write one, look it up by the other.
    fn volume_folds_normalization(dir: &Path) -> bool {
        let nfc = "\u{d55c}\u{ae00}"; // Hangul, precomposed
        let nfd = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}"; // the same, decomposed
        fs::write(dir.join(nfc), b"x").unwrap();
        dir.join(nfd).exists()
    }

    const NFC_NAME: &str = "\u{d55c}\u{ae00}.bin";
    const NFD_NAME: &str = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}.bin";

    /// Nothing exists yet, so `canonicalize` has no on-disk name to resolve both spellings to and
    /// the name keys differ. Only the publish-time identity check can see that the first output,
    /// once renamed into place, IS the file the second destination path reaches. It must refuse
    /// before the second rename replaces it, and roll the first output back.
    #[test]
    fn output_set_publish_time_identity_refuses_spellings_the_volume_folds() {
        let dir = test_dir("set-normalization-new");
        let folds = volume_folds_normalization(&dir);
        fs::remove_file(dir.join("\u{d55c}\u{ae00}")).unwrap();
        let outputs = vec![
            (dir.join(NFC_NAME), b"FRAGMENT".to_vec()),
            (dir.join(NFD_NAME), b"REPORT".to_vec()),
        ];
        let result = write_validated_files(&outputs, None);
        if folds {
            let error = format!(
                "{:#}",
                result.expect_err("one file spelled two ways was accepted")
            );
            assert!(
                error.contains("같은 파일"),
                "the identity check refuses: {error}"
            );
            let remaining: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
            assert!(
                remaining.is_empty(),
                "the first output was rolled back: {remaining:?}"
            );
        } else {
            // A volume that keeps the spellings apart holds two files, and both are written.
            result.unwrap();
            assert_eq!(fs::read(dir.join(NFC_NAME)).unwrap(), b"FRAGMENT");
            assert_eq!(fs::read(dir.join(NFD_NAME)).unwrap(), b"REPORT");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// With a file already there, `canonicalize` resolves both spellings to the same on-disk
    /// name, so the early (name-key) refusal fires, and the existing file is untouched.
    #[test]
    fn output_set_preexisting_spellings_the_volume_folds_are_refused_early() {
        let dir = test_dir("set-normalization-existing");
        let folds = volume_folds_normalization(&dir);
        fs::remove_file(dir.join("\u{d55c}\u{ae00}")).unwrap();
        fs::write(dir.join(NFC_NAME), b"OLD").unwrap();
        let outputs = vec![
            (dir.join(NFC_NAME), b"FRAGMENT".to_vec()),
            (dir.join(NFD_NAME), b"REPORT".to_vec()),
        ];
        let result = write_validated_files(&outputs, None);
        if folds {
            let error = format!(
                "{:#}",
                result.expect_err("one file spelled two ways was accepted")
            );
            assert!(
                error.contains("중복") || error.contains("같은 파일"),
                "{error}"
            );
            assert_eq!(
                fs::read(dir.join(NFC_NAME)).unwrap(),
                b"OLD",
                "the original is untouched"
            );
            assert_no_debris(&dir);
        } else {
            fs::remove_file(dir.join(NFC_NAME)).unwrap();
            result.unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn output_set_refuses_two_destinations_that_are_one_file_by_identity() {
        // The identity check must not depend on how the names differ: a second destination
        // path that reaches the first through a symlinked directory is also one file.
        let dir = test_dir("set-identity");
        fs::create_dir(dir.join("real")).unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("alias")).unwrap();
        let outputs = vec![
            (dir.join("real").join("a.bin"), b"FRAGMENT".to_vec()),
            (dir.join("alias").join("a.bin"), b"REPORT".to_vec()),
        ];
        let error = format!("{:#}", write_validated_files(&outputs, None).unwrap_err());
        // Either the name-key preflight or the identity check refuses it; the file must not be
        // written either way.
        assert!(
            error.contains("중복") || error.contains("같은 파일"),
            "{error}"
        );
        assert!(!dir.join("real").join("a.bin").exists());
        assert_no_debris(&dir.join("real"));
        fs::remove_dir_all(dir).unwrap();
    }

    /// A file published earlier by the same command, in a transaction of its own (`split`'s
    /// `--loss-report`), that a later set names through another spelling of the same path.
    #[test]
    fn output_set_refuses_to_replace_a_file_the_command_published_earlier() {
        let dir = test_dir("set-avoid");
        let folds = volume_folds_normalization(&dir);
        fs::remove_file(dir.join("\u{d55c}\u{ae00}")).unwrap();
        // The earlier transaction: one file, spelled in NFC.
        write_validated_files(&[(dir.join(NFC_NAME), b"LEDGER".to_vec())], None).unwrap();
        let earlier = PublishedFile::record(&dir.join(NFC_NAME)).unwrap();
        // The later set names it in NFD.
        let outputs = vec![
            (dir.join("fragment.bin"), b"FRAGMENT".to_vec()),
            (dir.join(NFD_NAME), b"REPORT".to_vec()),
        ];
        let result = write_validated_files_avoiding(|_| Emitted::Other, &outputs, None, &[earlier]);
        if folds {
            let error = format!("{:#}", result.expect_err("the earlier file was replaced"));
            assert!(error.contains("앞서 따로 게시한 파일"), "{error}");
            assert_eq!(
                fs::read(dir.join(NFC_NAME)).unwrap(),
                b"LEDGER",
                "the earlier file is intact"
            );
            assert!(
                !dir.join("fragment.bin").exists(),
                "nothing from the refused set remains"
            );
            assert_no_debris(&dir);
        } else {
            // Two distinct names: the later set is free to write its own file.
            result.unwrap();
            assert_eq!(fs::read(dir.join(NFC_NAME)).unwrap(), b"LEDGER");
            assert_eq!(fs::read(dir.join(NFD_NAME)).unwrap(), b"REPORT");
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_with_unrelated_earlier_files_is_unaffected() {
        let dir = test_dir("set-avoid-unrelated");
        write_validated_files(&[(dir.join("ledger.bin"), b"LEDGER".to_vec())], None).unwrap();
        let earlier = PublishedFile::record(&dir.join("ledger.bin")).unwrap();
        let outputs = vec![
            (dir.join("a.bin"), b"A".to_vec()),
            (dir.join("b.bin"), b"B".to_vec()),
        ];
        write_validated_files_avoiding(|_| Emitted::Other, &outputs, None, &[earlier]).unwrap();
        assert_eq!(fs::read(dir.join("a.bin")).unwrap(), b"A");
        assert_eq!(fs::read(dir.join("ledger.bin")).unwrap(), b"LEDGER");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_set_preflight_rejects_duplicate_and_race_before_mutation() {
        let dir = test_dir("set-preflight");
        let first = dir.join("page-1.png");
        let second = dir.join("page-2.png");
        fs::write(&first, b"OLD-0").unwrap();
        fs::write(&second, b"OLD-1").unwrap();

        let duplicate = vec![
            (first.clone(), b"NEW-A".to_vec()),
            (first.clone(), b"NEW-B".to_vec()),
        ];
        assert!(write_validated_files(&duplicate, None).is_err());
        assert_eq!(fs::read(&first).unwrap(), b"OLD-0");

        let destinations = [first.clone(), second.clone()];
        let mut staged = staged_file_set(&destinations);
        fs::write(&second, b"RACER").unwrap();
        assert!(publish_output_set(&mut staged, &[], |_| Ok(())).is_err());
        assert_eq!(fs::read(&first).unwrap(), b"OLD-0");
        assert_eq!(fs::read(&second).unwrap(), b"RACER");
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn output_set_preflight_rejects_symlink_without_touching_other_outputs() {
        use std::os::unix::fs::symlink;

        let dir = test_dir("set-symlink");
        let first = dir.join("page-1.png");
        let target = dir.join("target.png");
        let second = dir.join("page-2.png");
        fs::write(&first, b"OLD-0").unwrap();
        fs::write(&target, b"TARGET").unwrap();
        symlink(&target, &second).unwrap();
        let outputs = vec![
            (first.clone(), b"NEW-0".to_vec()),
            (second, b"NEW-1".to_vec()),
        ];
        assert!(write_validated_files(&outputs, None).is_err());
        assert_eq!(fs::read(&first).unwrap(), b"OLD-0");
        assert_eq!(fs::read(&target).unwrap(), b"TARGET");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_extraction_failure_preserves_body_and_existing_media() {
        let dir = test_dir("sidecar-writer-failure");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("image1.png"), b"ORIGINAL IMAGE").unwrap();

        let result = write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| -> anyhow::Result<()> {
                fs::write(staged, b"NEW BODY")?;
                fs::write(staged_media.join("image2.png"), b"PARTIAL IMAGE")?;
                anyhow::bail!("강제 미디어 추출 실패")
            },
            |_, _, _| Ok(()),
        );

        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        assert_eq!(
            fs::read(media.join("image1.png")).unwrap(),
            b"ORIGINAL IMAGE"
        );
        assert!(!media.join("image2.png").exists());
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_destination_race_aborts_both_outputs() {
        let dir = test_dir("sidecar-race");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("image1.png"), b"ORIGINAL IMAGE").unwrap();

        let result = write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"NEW BODY")?;
                fs::write(staged_media.join("image2.png"), b"NEW IMAGE")?;
                fs::write(media.join("image1.png"), b"RACER IMAGE")?;
                Ok(())
            },
            |_, _, _| Ok(()),
        );

        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        assert_eq!(fs::read(media.join("image1.png")).unwrap(), b"RACER IMAGE");
        assert!(!media.join("image2.png").exists());
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_same_file_content_race_is_detected_by_digest() {
        let dir = test_dir("sidecar-same-file-race");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        let image = media.join("image1.png");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(&image, b"ORIGINAL").unwrap();
        let original_modified = fs::metadata(&image).unwrap().modified().unwrap();

        let result = write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"NEW BODY")?;
                fs::write(staged_media.join("image2.png"), b"NEW IMAGE")?;
                fs::write(&image, b"MUTATION")?;
                fs::OpenOptions::new()
                    .write(true)
                    .open(&image)?
                    .set_times(fs::FileTimes::new().set_modified(original_modified))?;
                Ok(())
            },
            |_, _, _| Ok(()),
        );

        assert!(format!("{:#}", result.unwrap_err()).contains("미디어 디렉터리 내용이 바뀌어"));
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        assert_eq!(fs::read(&image).unwrap(), b"MUTATION");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_root_mode_race_aborts_both_outputs() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = test_dir("sidecar-root-mode-race");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("image1.png"), b"ORIGINAL IMAGE").unwrap();
        fs::set_permissions(&media, fs::Permissions::from_mode(0o750)).unwrap();

        let result = write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"NEW BODY")?;
                fs::write(staged_media.join("image2.png"), b"NEW IMAGE")?;
                fs::set_permissions(&media, fs::Permissions::from_mode(0o700))?;
                Ok(())
            },
            |_, _, _| Ok(()),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        assert!(!media.join("image2.png").exists());
        assert_eq!(
            fs::metadata(&media).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sidecar_publish_supports_new_and_existing_destinations() {
        let dir = test_dir("sidecar-success");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");

        write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"FIRST BODY")?;
                fs::create_dir(staged_media)?;
                fs::write(staged_media.join("image1.png"), b"FIRST IMAGE")?;
                Ok(())
            },
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"FIRST BODY");
        assert_eq!(fs::read(media.join("image1.png")).unwrap(), b"FIRST IMAGE");

        fs::write(media.join("keep.txt"), b"KEEP").unwrap();
        write_validated_with_sidecar(
            &destination,
            None,
            &media,
            |staged, staged_media| {
                fs::write(staged, b"SECOND BODY")?;
                // Copying the existing tree retains identical media and unrelated files.
                assert_eq!(fs::read(staged_media.join("image1.png"))?, b"FIRST IMAGE");
                fs::write(staged_media.join("image2.png"), b"SECOND IMAGE")?;
                Ok(())
            },
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"SECOND BODY");
        assert_eq!(fs::read(media.join("image1.png")).unwrap(), b"FIRST IMAGE");
        assert_eq!(fs::read(media.join("image2.png")).unwrap(), b"SECOND IMAGE");
        assert_eq!(fs::read(media.join("keep.txt")).unwrap(), b"KEEP");
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn late_body_publish_failure_rolls_back_existing_media() {
        let dir = test_dir("sidecar-late-failure");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("image1.png"), b"ORIGINAL IMAGE").unwrap();

        let mut staged = StagedOutputPair::new(&destination, None, &media).unwrap();
        fs::write(staged.file.path(), b"NEW BODY").unwrap();
        fs::write(staged.sidecar.path().join("image2.png"), b"NEW IMAGE").unwrap();
        staged.file.sync_file().unwrap();
        staged.sidecar.finish_write().unwrap();
        let result = staged.publish_with_hook(|step| {
            if step == PairPublishStep::PublishFile {
                anyhow::bail!("강제 본문 게시 실패");
            }
            Ok(())
        });

        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        assert_eq!(
            fs::read(media.join("image1.png")).unwrap(),
            b"ORIGINAL IMAGE"
        );
        assert!(!media.join("image2.png").exists());
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_sidecar_restore_retains_recovery_backup() {
        let dir = test_dir("sidecar-backup-retained");
        let destination = dir.join("report.md");
        let media = dir.join("report.media");
        fs::write(&destination, b"ORIGINAL BODY").unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join("image1.png"), b"ORIGINAL IMAGE").unwrap();

        let mut staged = StagedOutputPair::new(&destination, None, &media).unwrap();
        let sidecar_workspace = staged.sidecar.workspace.clone();
        let backup = sidecar_workspace.join("destination.backup");
        fs::write(staged.file.path(), b"NEW BODY").unwrap();
        fs::write(staged.sidecar.path().join("image2.png"), b"NEW IMAGE").unwrap();
        staged.file.sync_file().unwrap();
        staged.sidecar.finish_write().unwrap();
        let result = staged.publish_with_hook(|step| match step {
            PairPublishStep::PublishFile => anyhow::bail!("강제 본문 게시 실패"),
            PairPublishStep::RestoreSidecar => anyhow::bail!("강제 미디어 복원 실패"),
            _ => Ok(()),
        });

        assert!(result.is_err());
        assert!(backup.is_dir(), "복구용 기존 미디어 backup 보존");
        assert_eq!(
            fs::read(backup.join("image1.png")).unwrap(),
            b"ORIGINAL IMAGE"
        );
        assert_eq!(fs::read(&destination).unwrap(), b"ORIGINAL BODY");
        staged.sidecar.preserve_workspace = false;
        drop(staged);
        assert_no_debris(&dir);
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_hardlink_and_special_destinations_are_rejected() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        let dir = test_dir("unsafe-targets");
        let original = dir.join("original.hwpx");
        fs::write(&original, b"ORIGINAL").unwrap();

        let symlink_path = dir.join("symlink.hwpx");
        symlink(&original, &symlink_path).unwrap();
        assert!(
            write_validated(
                Emitted::Other,
                &symlink_path,
                None,
                |staged| fs::write(staged, b"NEW").map_err(Into::into),
                |_, _| Ok(())
            )
            .is_err()
        );

        let hardlink_path = dir.join("hardlink.hwpx");
        fs::hard_link(&original, &hardlink_path).unwrap();
        assert!(
            write_validated(
                Emitted::Other,
                &hardlink_path,
                None,
                |staged| fs::write(staged, b"NEW").map_err(Into::into),
                |_, _| Ok(())
            )
            .is_err()
        );

        // A FIFO, not a Unix socket: binding a socket fails once the path exceeds
        // SUN_LEN (~104 bytes), which a long TMPDIR reaches (#349).
        let fifo_path = dir.join("fifo.hwpx");
        let c_path = std::ffi::CString::new(fifo_path.as_os_str().as_bytes()).unwrap();
        // SAFETY: CString::new rejected interior NULs, and c_path outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let err = write_validated(
            Emitted::Other,
            &fifo_path,
            None,
            |staged| fs::write(staged, b"NEW").map_err(Into::into),
            |_, _| Ok(()),
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("일반 파일이 아닙니다"),
            "{err:#}"
        );
        assert_eq!(fs::read(&original).unwrap(), b"ORIGINAL");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn aliased_input_is_rejected_but_exact_in_place_is_allowed() {
        let dir = test_dir("aliases");
        let document = dir.join("document.hwpx");
        fs::write(&document, b"ORIGINAL").unwrap();

        write_validated(
            Emitted::Other,
            &document,
            Some(&document),
            |staged| fs::write(staged, b"NEW").map_err(Into::into),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&document).unwrap(), b"NEW");

        let lexical_alias = dir.join(".").join("document.hwpx");
        write_validated(
            Emitted::Other,
            &document,
            Some(&lexical_alias),
            |staged| fs::write(staged, b"NEWER").map_err(Into::into),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(fs::read(&document).unwrap(), b"NEWER");

        let alias = dir.join("alias.hwpx");
        fs::hard_link(&document, &alias).unwrap();
        assert!(
            write_validated(
                Emitted::Other,
                &alias,
                Some(&document),
                |staged| fs::write(staged, b"BAD").map_err(Into::into),
                |_, _| Ok(())
            )
            .is_err()
        );
        assert_eq!(fs::read(&document).unwrap(), b"NEWER");
        fs::remove_dir_all(dir).unwrap();
    }

    struct FaultFs {
        rename_calls: Cell<usize>,
        fail_rename_calls: Vec<usize>,
        copy_fails: bool,
        remove_fails: bool,
        removed: RefCell<Vec<PathBuf>>,
    }

    impl RecoveryFs for FaultFs {
        fn exists(&self, _path: &Path) -> bool {
            true
        }

        fn rename(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
            let call = self.rename_calls.get() + 1;
            self.rename_calls.set(call);
            if self.fail_rename_calls.contains(&call) {
                Err(std::io::Error::other(format!("rename {call} 실패")))
            } else {
                Ok(())
            }
        }

        fn copy(&self, _from: &Path, _to: &Path) -> std::io::Result<u64> {
            if self.copy_fails {
                Err(std::io::Error::other("copy 실패"))
            } else {
                Ok(8)
            }
        }

        fn remove_file(&self, path: &Path) -> std::io::Result<()> {
            self.removed.borrow_mut().push(path.to_path_buf());
            if self.remove_fails {
                Err(std::io::Error::other("remove 실패"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn non_unix_recovery_preserves_backup_when_restore_rename_fails() {
        let ops = FaultFs {
            rename_calls: Cell::new(0),
            // 1: destination->backup succeeds, 2: publish fails, 3: restore rename fails.
            fail_rename_calls: vec![2, 3],
            copy_fails: false,
            remove_fails: false,
            removed: RefCell::new(Vec::new()),
        };
        let backup = Path::new("/work/destination.backup");
        let state = publish_with_recovery(
            &ops,
            Path::new("/work/staged.hwpx"),
            Path::new("/work/result.hwpx"),
            backup,
        );
        let RecoveryState::FailedBackupPreserved {
            error,
            backup: retained,
        } = state
        else {
            panic!("백업 보존 상태여야 함");
        };
        assert!(error.to_string().contains("복사로 복원"));
        assert_eq!(retained, backup);
        assert!(
            ops.removed.borrow().is_empty(),
            "복구 rename 실패 후 백업을 삭제하면 안 됨"
        );
    }

    #[test]
    fn non_unix_recovery_reports_restored_state() {
        let ops = FaultFs {
            rename_calls: Cell::new(0),
            // 1: backup succeeds, 2: publish fails, 3: restore succeeds.
            fail_rename_calls: vec![2],
            copy_fails: false,
            remove_fails: false,
            removed: RefCell::new(Vec::new()),
        };
        let state = publish_with_recovery(
            &ops,
            Path::new("/work/staged.hwpx"),
            Path::new("/work/result.hwpx"),
            Path::new("/work/destination.backup"),
        );
        let RecoveryState::FailedRestored { error } = state else {
            panic!("복원 완료 실패 상태여야 함");
        };
        assert!(error.to_string().contains("기존 파일을 복원"));

        let success_ops = FaultFs {
            rename_calls: Cell::new(0),
            fail_rename_calls: Vec::new(),
            copy_fails: false,
            remove_fails: false,
            removed: RefCell::new(Vec::new()),
        };
        let success = publish_with_recovery(
            &success_ops,
            Path::new("/work/staged.hwpx"),
            Path::new("/work/result.hwpx"),
            Path::new("/work/destination.backup"),
        );
        let RecoveryState::Published { warning } = success else {
            panic!("게시 성공 상태여야 함");
        };
        assert!(warning.is_none());

        let cleanup_failure_ops = FaultFs {
            rename_calls: Cell::new(0),
            fail_rename_calls: Vec::new(),
            copy_fails: false,
            remove_fails: true,
            removed: RefCell::new(Vec::new()),
        };
        let cleanup_failure = publish_with_recovery(
            &cleanup_failure_ops,
            Path::new("/work/staged.hwpx"),
            Path::new("/work/result.hwpx"),
            Path::new("/work/destination.backup"),
        );
        let RecoveryState::Published { warning } = cleanup_failure else {
            panic!("백업 정리 실패도 게시 자체는 성공이어야 함");
        };
        assert!(warning.is_some());
    }
}
