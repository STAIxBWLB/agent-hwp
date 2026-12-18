//! `hwp cat`: text extraction.
//!
//! Supports extraction from the parsed body (plain/markdown/json) and `--preview` (PrvText).
//! A plain preview uses only the container layer. For a protected document the password is
//! authenticated with a bounded reader before any preview text is exposed.

use std::fmt;
use std::io::{BufRead as _, Read as _};
use std::path::Path;

use anyhow::Context as _;
use hwp_model::Document;
use zeroize::Zeroizing;

use crate::format::{FileFormat, detect};
use hwp_cli::cli::{PasswordArgs, SegmentVersion, TextFormat};
use hwp_cli::segment_envelope::envelope_v2;

/// Stable public refusal code for absent or invalid password credentials.
pub const HWP_PASSWORD_REQUIRED_OR_INVALID: &str = "HWP_PASSWORD_REQUIRED_OR_INVALID";
const MAX_PASSWORD_STDIN_BYTES: usize = 64 * 1024;
const MAX_PREVIEW_BYTES: u64 = 4 * 1024 * 1024;

/// A password whose backing string is zeroed when it leaves the command scope.
/// It deliberately exposes only an exact borrowed view to the format readers.
pub struct ResolvedPassword(Zeroizing<String>);

impl ResolvedPassword {
    fn new(value: String) -> Self {
        Self::from_scoped_string(value)
    }

    /// Takes ownership of one caller-scoped password and zeroes it on drop.
    ///
    /// MCP uses this constructor after removing `password` from a single
    /// JSON-RPC argument object; it never creates server or session state.
    pub fn from_scoped_string(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

/// Per-load input shared by the CLI surfaces as they gain password support.
#[derive(Clone, Copy, Default)]
pub struct LoadOptions<'a> {
    pub password: Option<&'a ResolvedPassword>,
}

/// Refusal metadata is intentionally bounded to public format/profile stage
/// information. Its displayed form never includes credential or parser data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasswordRefusal {
    format: FileFormat,
    algorithm: &'static str,
    stage: &'static str,
}

impl PasswordRefusal {
    fn hwp5() -> Self {
        Self {
            format: FileFormat::Hwp5,
            algorithm: "HWP5-EncryptVersion4",
            stage: "credential-validation",
        }
    }

    fn hwpx() -> Self {
        Self {
            format: FileFormat::Hwpx,
            algorithm: "AES256-CBC/PBKDF2-HMAC-SHA1",
            stage: "credential-validation",
        }
    }
}

impl fmt::Display for PasswordRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let _ = (self.format, self.algorithm, self.stage);
        write!(
            formatter,
            "{HWP_PASSWORD_REQUIRED_OR_INVALID}: 암호가 필요하거나 올바르지 않습니다. --password-stdin으로 암호를 전달하세요."
        )
    }
}

impl std::error::Error for PasswordRefusal {}

/// Shared document-loader failure surface. Password failures are deliberately
/// separated so callers can preserve one public absent/wrong credential code.
#[derive(Debug)]
pub enum LoadDocumentError {
    Password(PasswordRefusal),
    Other(anyhow::Error),
}

impl fmt::Display for LoadDocumentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(error) => error.fmt(formatter),
            Self::Other(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for LoadDocumentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Password(error) => Some(error),
            Self::Other(error) => Some(error.root_cause()),
        }
    }
}

impl From<anyhow::Error> for LoadDocumentError {
    fn from(error: anyhow::Error) -> Self {
        Self::Other(error)
    }
}

fn map_hwp5_read_error(error: hwp5::Hwp5Error) -> LoadDocumentError {
    match error {
        hwp5::Hwp5Error::Encrypted => LoadDocumentError::Password(PasswordRefusal::hwp5()),
        other => LoadDocumentError::Other(anyhow::Error::new(other)),
    }
}

fn map_hwpx_read_error(error: hwpx::HwpxError) -> LoadDocumentError {
    match error {
        hwpx::HwpxError::Encrypted => LoadDocumentError::Password(PasswordRefusal::hwpx()),
        other => LoadDocumentError::Other(anyhow::Error::new(other)),
    }
}

/// Resolves command-local password input before any document read. Only a
/// final LF or CRLF is removed; all other bytes stay untouched.
pub fn resolve_password_args(
    args: PasswordArgs,
    file: &Path,
) -> anyhow::Result<Option<ResolvedPassword>> {
    if args.password.is_some() && args.password_stdin {
        anyhow::bail!("--password와 --password-stdin은 함께 사용할 수 없습니다");
    }
    if args.password_stdin && file == Path::new("-") {
        anyhow::bail!("문서 입력과 --password-stdin은 모두 표준 입력을 사용할 수 없습니다");
    }
    if let Some(password) = args.password {
        return Ok(Some(ResolvedPassword::new(password)));
    }
    if !args.password_stdin {
        return Ok(None);
    }

    let mut line = Zeroizing::new(String::new());
    let stdin = std::io::stdin();
    stdin
        .lock()
        .take((MAX_PASSWORD_STDIN_BYTES + 3) as u64)
        .read_line(&mut line)?;
    let line_len = line.len();
    if line.ends_with("\r\n") {
        line.truncate(line_len - 2);
    } else if line.ends_with('\n') {
        line.truncate(line_len - 1);
    }
    if line.len() > MAX_PASSWORD_STDIN_BYTES {
        anyhow::bail!("--password-stdin 입력이 {MAX_PASSWORD_STDIN_BYTES}바이트 제한을 초과합니다");
    }
    Ok(Some(ResolvedPassword(line)))
}

/// Detects the format and reads it into the IR (shared by cat/convert/render).
///
/// `.json` input is taken as a serialized IR and deserialized (the edit round-trip path). Anything
/// else is identified as hwp5 or hwpx by its magic bytes.
pub fn load_document(path: &Path) -> anyhow::Result<Document> {
    load_document_with_options(path, &LoadOptions::default()).map_err(anyhow::Error::new)
}

/// Reads a document through the shared options-aware loader.
pub fn load_document_with_options(
    path: &Path,
    options: &LoadOptions<'_>,
) -> Result<Document, LoadDocumentError> {
    // Content wins over the extension: a legacy file renamed to .json is still read as legacy.
    if let Some(legacy) = crate::format::detect_legacy(path)? {
        return load_legacy(path, legacy).map_err(Into::into);
    }
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let text = std::fs::read_to_string(path).map_err(anyhow::Error::new)?;
        return hwp_convert::from_json(&text)
            .map_err(|e| anyhow::anyhow!("JSON IR 파싱 실패 ({}): {e}", path.display()))
            .map_err(Into::into);
    }
    match detect(path)? {
        FileFormat::Hwp5 => {
            let result = hwp5::read_document_with_options(
                path,
                &hwp5::ReadOptions {
                    password: options.password.map(ResolvedPassword::as_str),
                },
            )
            .map_err(map_hwp5_read_error)?;
            for w in &result.warnings {
                eprintln!("경고: {w}");
            }
            if result.unwrapped_distribution {
                // The hwp5 writer synthesizes a fixed attribute DWORD (0x1,
                // compression only) for every IR-built output, so the
                // distribution bit never survives a cross-format write. This is
                // pre-existing writer behaviour GATE-01 made newly reachable,
                // not a regression. Measured on a genuine dist-*.hwp
                // (2026-08-20, plan 02-04 Task 0): full synthesis strips the
                // bit; `convert --to hwp` is a pure byte copy that keeps it;
                // the source-preserving edit path fails closed on a
                // /ViewText-only document instead of writing anything. Hence
                // the caveat names conversion only, and lives folded into this
                // ONE line (D-10a) at load - the single choke point every
                // command shares - because the write paths are many.
                eprintln!(
                    "정보: 배포용 문서를 해제했습니다 \
                     (다른 형식으로 변환해 저장하면 배포용 보호는 유지되지 않습니다)"
                );
            }
            Ok(result.document)
        }
        FileFormat::Hwpx => {
            let result = hwpx::read_document_with_options(
                path,
                &hwpx::ReadOptions {
                    password: options.password.map(ResolvedPassword::as_str),
                },
            )
            .map_err(map_hwpx_read_error)?;
            for w in &result.warnings {
                eprintln!("경고: {w}");
            }
            Ok(result.document)
        }
    }
}

/// Lowers a read-only legacy input (GJ-2 HWPML, GJ-3 HWP 3.x) into the IR.
fn load_legacy(path: &Path, legacy: crate::format::LegacyFormat) -> anyhow::Result<Document> {
    let (document, warnings) = read_legacy(path, legacy)?;
    for w in &warnings {
        eprintln!("경고: {w}");
    }
    Ok(document)
}

/// Reads a legacy input and returns its reader warnings instead of printing them, so `convert`
/// can turn each reported omission or substitution into a typed `legacy_content_omitted` loss
/// that `--strict` and `--loss-report` see. Every legacy reader warning reports content it did
/// not lower, so each one counts.
pub(crate) fn read_legacy(
    path: &Path,
    legacy: crate::format::LegacyFormat,
) -> anyhow::Result<(Document, Vec<String>)> {
    use crate::format::LegacyFormat;
    match legacy {
        LegacyFormat::Hml => {
            // Bound the input before allocating it: read at most one byte past the limit.
            let limit = hwpx::HML_LIMITS.max_input_bytes;
            let file = std::fs::File::open(path)
                .with_context(|| format!("파일을 읽을 수 없습니다: {}", path.display()))?;
            let mut bytes = Vec::new();
            file.take(limit + 1)
                .read_to_end(&mut bytes)
                .with_context(|| format!("파일을 읽을 수 없습니다: {}", path.display()))?;
            if bytes.len() as u64 > limit {
                anyhow::bail!(
                    "{}: HWPML 입력이 상한 {limit}바이트를 넘습니다. {HML_RECOVERY}",
                    path.display()
                );
            }
            let result = hwpx::read_hml(&bytes).map_err(|e| {
                anyhow::anyhow!("{}: HWPML 읽기 실패: {e}. {HML_RECOVERY}", path.display())
            })?;
            Ok((result.document, result.warnings))
        }
        LegacyFormat::Hwp3 => {
            // The reader bounds its own input (64 MiB, read with take(limit + 1)) and refuses
            // a password-protected document before decoding the body.
            let result = hwp5::hwp3::read_document(path).map_err(|e| match e {
                hwp5::Hwp5Error::LegacyPasswordProtected => {
                    anyhow::anyhow!("{}: {e}", path.display())
                }
                other => anyhow::anyhow!(
                    "{}: HWP 3.x 읽기 실패: {other}. 한글(한컴오피스)에서 열어 HWP 5.0(.hwp) \
                     또는 HWPX로 다시 저장한 뒤 사용하세요",
                    path.display()
                ),
            })?;
            Ok((result.document, result.warnings))
        }
    }
}

/// Memo text as one markdown list-item line: metacharacters are backslash-escaped, so memo
/// text can never open emphasis, a link, raw HTML or a heading, and a line break becomes
/// `<br>`, so a multi-line memo stays inside its list item.
fn markdown_inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '|' | '~' | '!' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("<br>"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// What `cat --with-memos` prints. Authors are account names, so they need a second flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoOutput {
    Off,
    WithoutAuthors,
    WithAuthors,
}

impl MemoOutput {
    pub fn from_flags(with_memos: bool, authors: bool) -> Self {
        match (with_memos, authors) {
            (false, _) => Self::Off,
            (true, false) => Self::WithoutAuthors,
            (true, true) => Self::WithAuthors,
        }
    }
}

/// The memo appendix: one entry per memo with its number, anchored text, UTC creation time and
/// body. Markdown gets a heading and list items; plain text gets one `[memo N]` block per memo.
pub(crate) fn render_memos(
    memos: &[hwp_model::memo::Memo],
    format: TextFormat,
    output: MemoOutput,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if memos.is_empty() {
        return out;
    }
    let markdown = matches!(format, TextFormat::Markdown);
    out.push_str(if markdown { "\n## 메모\n\n" } else { "\n" });
    for memo in memos {
        let mut meta = Vec::new();
        if let Some(time) = memo.created_utc() {
            meta.push(time);
        }
        if output == MemoOutput::WithAuthors && !memo.author.is_empty() {
            meta.push(memo.author.clone());
        }
        let meta = if meta.is_empty() {
            String::new()
        } else {
            format!(" ({})", meta.join(", "))
        };
        let body = if markdown {
            memo.body
                .iter()
                .map(|p| markdown_inline(p))
                .collect::<Vec<_>>()
                .join("<br>")
        } else {
            memo.body
                .iter()
                .map(|p| p.replace('\n', "\n  "))
                .collect::<Vec<_>>()
                .join("\n  ")
        };
        if markdown {
            let _ = writeln!(
                out,
                "- **메모 {}**{} \"{}\": {body}",
                memo.number,
                markdown_inline(&meta),
                markdown_inline(&memo.anchor_text)
            );
        } else {
            let _ = writeln!(
                out,
                "[메모 {}]{meta} \"{}\"\n  {body}",
                memo.number, memo.anchor_text
            );
        }
    }
    out
}

/// Recovery for an HWPML input this reader refuses (over a bound, malformed, or not lowerable).
const HML_RECOVERY: &str = "한글(한컴오피스)에서 열어 HWPX 또는 HWP 5.0(.hwp)로 다시 저장하거나, \
     문서를 나눠 다시 시도하세요";

/// Extracts the body text.
///
/// With `preview`, plain output prints only the PrvText preview without parsing the body, and a
/// protected document has its password authenticated first. `with_header_footer`/`with_hidden`
/// choose whether headers/footers and hidden comments are included (excluded by default), applied
/// consistently on the plain and markdown paths (html/json do not take them). When `segments` is
/// `Some`, the source coordinates of each output character range are emitted as a one-line JSON
/// envelope, and its value picks the envelope version: v1 is markdown-only, the byte-frozen v0.8.x
/// envelope (D-04), and v2 is for markdown and json (D-03), with
/// `schemas/segment-envelope-v2.schema.json` as the source of truth. `memos` appends the memo
/// appendix (`--with-memos`) after plain or markdown output.
#[allow(clippy::too_many_arguments)]
pub fn run(
    path: &Path,
    format: TextFormat,
    preview: bool,
    with_header_footer: bool,
    with_hidden: bool,
    memos: MemoOutput,
    segments: Option<SegmentVersion>,
    password_args: PasswordArgs,
) -> anyhow::Result<()> {
    if memos != MemoOutput::Off {
        // Memos are an appendix after the body text, so they would sit outside every segment
        // envelope and PrvText preview; keep the features apart instead of guessing offsets.
        if segments.is_some() || preview {
            anyhow::bail!(
                "--with-memos는 --with-segments·--preview와 함께 쓸 수 없습니다\n해결: --with-segments·--preview를 빼거나, 메모는 따로 `ahwp cat --with-memos <파일>`로 출력하세요"
            );
        }
        if !matches!(format, TextFormat::Plain | TextFormat::Markdown) {
            anyhow::bail!(
                "--with-memos는 --format plain 또는 markdown 전용입니다 (json IR에는 메모 원본이 이미 들어 있습니다)"
            );
        }
    }
    if let Some(segments) = segments {
        if preview {
            // Not version- or format-specific: --preview prints PrvText without parsing the
            // body, so there is no emission run to record spans against, whichever envelope
            // version and output format were asked for.
            anyhow::bail!("--with-segments는 --preview와 함께 쓸 수 없습니다");
        }
        // D-03: v2 is published for markdown and json; v1 stays exactly what it is today,
        // markdown-only and byte-pinned, because there has never been a v1 json envelope and
        // inventing one would be a fourth output shape no schema covers.
        match segments {
            SegmentVersion::V1 if !matches!(format, TextFormat::Markdown) => {
                anyhow::bail!("--with-segments는 --format markdown 전용입니다");
            }
            SegmentVersion::V2 if !matches!(format, TextFormat::Markdown | TextFormat::Json) => {
                anyhow::bail!("--segments v2는 --format markdown 또는 json 전용입니다");
            }
            _ => {}
        }
    }
    let password = resolve_password_args(password_args, path)?;
    if preview {
        return self::preview(
            path,
            &LoadOptions {
                password: password.as_ref(),
            },
        )
        .map_err(anyhow::Error::new);
    }

    let mut doc = load_document_with_options(
        path,
        &LoadOptions {
            password: password.as_ref(),
        },
    )
    .map_err(anyhow::Error::new)?;
    if matches!(format, TextFormat::Json) {
        for section in &mut doc.sections {
            resolve_json_cell_margins(&mut section.paragraphs);
        }
    }
    let opts = hwp_model::TextOptions {
        include_header_footer: with_header_footer,
        include_hidden: with_hidden,
    };
    let md_opts = || hwp_convert::MarkdownOptions {
        text: hwp_model::TextOptions {
            include_header_footer: with_header_footer,
            include_hidden: with_hidden,
        },
        ..Default::default()
    };
    match format {
        TextFormat::Plain => print!("{}", doc.plain_text_with(&opts)),
        TextFormat::Markdown if segments == Some(SegmentVersion::V2) => {
            let (markdown, segs) = hwp_convert::to_markdown_with_segments_v2(&doc, &md_opts())?;
            println!("{}", serde_json::to_string(&envelope_v2(&markdown, &segs))?);
        }
        TextFormat::Json if segments == Some(SegmentVersion::V2) => {
            // Matched on the version, not on `with_segments`: if the guard above is ever
            // relaxed, `--segments v1 --format json` must not silently fall into the v2 arm.
            // The document IR sits beside the segments under the same two constants, so a
            // consumer parses one value.
            //
            // The markdown is carried here as well, and `envelope_v2` takes it by argument so
            // this arm cannot drop it: `char_range` indexes the markdown, so an envelope
            // without it would publish offsets into a string it does not hold - and they would
            // shift silently under --with-header-footer and --with-hidden, which the document
            // IR ignores.
            let (markdown, segs) = hwp_convert::to_markdown_with_segments_v2(&doc, &md_opts())?;
            let mut envelope = envelope_v2(&markdown, &segs);
            envelope["document"] = serde_json::from_str(&hwp_convert::to_json(&doc, true, false)?)?;
            println!("{}", serde_json::to_string(&envelope)?);
        }
        TextFormat::Markdown if segments == Some(SegmentVersion::V1) => {
            let (markdown, segments) = hwp_convert::to_markdown_with_segments(&doc, &md_opts())?;
            // One-line compact JSON envelope plus a newline. kind is always "para" for now
            // (reserved for future use).
            let segments: Vec<serde_json::Value> = segments
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "kind": "para",
                        "section": s.section,
                        "para": s.para,
                        "start": s.start,
                        "end": s.end,
                    })
                })
                .collect();
            let envelope = serde_json::json!({
                "markdown": markdown,
                "segments": segments,
            });
            println!("{}", serde_json::to_string(&envelope)?);
        }
        TextFormat::Markdown => print!("{}", hwp_convert::to_markdown_with(&doc, &md_opts())?),
        TextFormat::Html => print!("{}", hwp_convert::to_html(&doc)),
        TextFormat::Json => println!("{}", hwp_convert::to_json(&doc, true, false)?),
        TextFormat::Csv => print!("{}", hwp_convert::to_csv(&doc)),
    }
    if memos != MemoOutput::Off {
        print!(
            "{}",
            render_memos(&hwp_model::memo::memos(&doc), format, memos)
        );
    }
    Ok(())
}

/// Project effective margins only in the CLI inspection view. The readers and the
/// lossless IR serializer retain the stored margins even when the flag is clear.
fn resolve_json_cell_margins(paragraphs: &mut [hwp_model::Paragraph]) {
    use hwp_model::Control;
    for control in paragraphs.iter_mut().flat_map(|p| &mut p.controls) {
        let caption = match control {
            Control::Table(table) => {
                let defaults = table.default_cell_margins();
                for cell in &mut table.cells {
                    cell.margins = cell.resolved_margins(defaults);
                    resolve_json_cell_margins(&mut cell.paragraphs);
                }
                &mut table.caption
            }
            Control::Generic(generic) => {
                for list in &mut generic.paragraph_lists {
                    resolve_json_cell_margins(&mut list.paragraphs);
                }
                &mut generic.caption
            }
            Control::Picture(picture) => &mut picture.caption,
            Control::SectionDef(_) => continue,
        };
        if let Some(caption) = caption {
            resolve_json_cell_margins(&mut caption.paragraphs);
        }
    }
}

fn preview(path: &Path, options: &LoadOptions<'_>) -> Result<(), LoadDocumentError> {
    if let Some(legacy) = crate::format::detect_legacy(path)? {
        // Legacy formats carry no PrvText stream; say so and point at the full read.
        return Err(anyhow::anyhow!(
            "{}: {}에는 미리보기(PrvText)가 없습니다. --preview 없이 `ahwp cat`으로 본문을 읽으세요",
            path.display(),
            legacy.label()
        )
        .into());
    }
    let text = match detect(path)? {
        FileFormat::Hwp5 => {
            let mut container = hwp5::Hwp5Container::open(path).map_err(map_hwp5_read_error)?;
            if container.file_header().is_encrypted() {
                // PrvText itself may be plaintext, so authenticate the supplied
                // credential through the bounded protected reader before
                // exposing it. Wrong and absent credentials keep one refusal.
                hwp5::authenticate_container_with_options(
                    &mut container,
                    &hwp5::ReadOptions {
                        password: options.password.map(ResolvedPassword::as_str),
                    },
                )
                .map_err(map_hwp5_read_error)?;
            } else {
                container
                    .check_body_readable()
                    .map_err(map_hwp5_read_error)?;
            }
            let raw = container
                .read_stream_raw_bounded("/PrvText", MAX_PREVIEW_BYTES)
                .map_err(map_hwp5_read_error)?;
            decode_utf16le(&raw)
        }
        FileFormat::Hwpx => {
            let mut pkg = hwpx::HwpxPackage::open(path).map_err(map_hwpx_read_error)?;
            match options.password {
                Some(password) if pkg.has_encryption_marker().map_err(map_hwpx_read_error)? => pkg
                    .unlock_with_password(password.as_str())
                    .map_err(map_hwpx_read_error)?,
                Some(_) => {}
                None => pkg.check_body_readable().map_err(map_hwpx_read_error)?,
            }
            let raw = pkg
                .read_entry_bounded("Preview/PrvText.txt", MAX_PREVIEW_BYTES)
                .map_err(map_hwpx_read_error)?;
            // HWPX previews are usually UTF-8, but guard against UTF-16LE too
            if raw.iter().take(64).any(|&b| b == 0) {
                decode_utf16le(&raw)
            } else {
                String::from_utf8_lossy(&raw).into_owned()
            }
        }
    };
    println!("{text}");
    Ok(())
}

fn decode_utf16le(raw: &[u8]) -> String {
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    // Strip trailing NULs, then decode lossily
    let end = units.iter().rposition(|&u| u != 0).map_or(0, |i| i + 1);
    String::from_utf16_lossy(&units[..end])
}

#[cfg(test)]
mod memo_render_tests {
    use super::{MemoOutput, TextFormat, render_memos};
    use hwp_model::memo::Memo;

    fn memo(number: u32) -> Memo {
        Memo {
            section: 0,
            number,
            author: "synthetic-author".into(),
            // 2020-01-01T00:00:00Z as a Windows FILETIME.
            created_filetime: Some(132_223_104_000_000_000),
            anchor_text: "앵커".into(),
            body: vec!["첫 줄".into(), "둘째 줄".into()],
        }
    }

    #[test]
    fn authors_are_printed_only_on_opt_in() {
        let memos = [memo(1), memo(2)];
        for format in [TextFormat::Plain, TextFormat::Markdown] {
            let off = render_memos(&memos, format, MemoOutput::WithoutAuthors);
            assert!(!off.contains("synthetic-author"), "{off}");
            let on = render_memos(&memos, format, MemoOutput::WithAuthors);
            assert_eq!(on.matches("synthetic-author").count(), 2, "{on}");
        }
    }

    /// Memo text cannot inject markdown, and a multi-line memo stays inside its list item.
    #[test]
    fn markdown_appendix_escapes_and_keeps_lines_in_the_item() {
        let mut m = memo(1);
        m.anchor_text = "*굵게* [링크](x) <b>".into();
        m.body = vec!["# 제목\n둘째 줄".into()];
        let out = render_memos(&[m], TextFormat::Markdown, MemoOutput::WithoutAuthors);
        let item = out.lines().find(|l| l.starts_with("- ")).unwrap();
        assert_eq!(out.lines().filter(|l| !l.is_empty()).count(), 2, "{out}");
        assert!(item.contains(r"\*굵게\* \[링크\](x) \<b\>"), "{item}");
        assert!(item.ends_with(r"\# 제목<br>둘째 줄"), "{item}");
    }

    #[test]
    fn plain_and_markdown_layouts() {
        let memos = [memo(1)];
        assert_eq!(
            render_memos(&memos, TextFormat::Plain, MemoOutput::WithoutAuthors),
            "\n[메모 1] (2020-01-01T00:00:00Z) \"앵커\"\n  첫 줄\n  둘째 줄\n"
        );
        assert_eq!(
            render_memos(&memos, TextFormat::Markdown, MemoOutput::WithoutAuthors),
            "\n## 메모\n\n- **메모 1** (2020-01-01T00:00:00Z) \"앵커\": 첫 줄<br>둘째 줄\n"
        );
        assert_eq!(
            render_memos(&[], TextFormat::Plain, MemoOutput::WithAuthors),
            ""
        );
    }
}
