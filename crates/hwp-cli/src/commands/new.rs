//! `hwp new` — 새 문서 생성 (markdown/빈 문서 → hwpx).

use std::path::{Path, PathBuf};

use crate::commands::covered_row_repair::RepairInput;

/// Shared new-document inputs after CLI/MCP profile and margin normalization.
#[derive(Clone, Debug, Default)]
pub struct NewOptions {
    pub preset: Option<hwp_convert::OfficialPreset>,
    pub margins: hwp_convert::PageMarginOverrides,
    pub strict: bool,
    /// Document frames (`--doc-head`/`--doc-foot`/...), parsed via [`Self::with_frames`]
    /// (GONG-03, D-01).
    pub frames: hwp_convert::FrameFields,
    /// Table placement switch (#296, `--table-placement`). None keeps the historical default.
    pub table_placement: Option<hwp_convert::TablePlacement>,
    /// `--section-strips` (#620): numbered `### N. Title` headings become 1x3 strip tables.
    pub section_strips: bool,
    /// `--toc` (#620): a front table of contents with layout-verified page numbers.
    pub toc: bool,
    /// Font directories for `--toc` (`--font-dir`, else `HWP_FONT_DIR`): the TOC layout pass
    /// and line-cache synthesis. HWP output also uses these fonts for its preview.
    pub font_dirs: Vec<std::path::PathBuf>,
}

impl NewOptions {
    /// Validate millimetre inputs once for both public entry points, then store writer units.
    pub fn from_millimetres(
        preset: Option<hwp_convert::OfficialPreset>,
        top: Option<f64>,
        bottom: Option<f64>,
        left: Option<f64>,
        right: Option<f64>,
        strict: bool,
    ) -> anyhow::Result<Self> {
        let mm_to_unit = |name: &str, value: Option<f64>| -> anyhow::Result<_> {
            value
                .map(|millimetres| {
                    if !millimetres.is_finite() || !(0.0..=200.0).contains(&millimetres) {
                        anyhow::bail!("{name}은 유한한 0..=200mm 범위여야 합니다");
                    }
                    Ok(hwp_model::HwpUnit(
                        (millimetres * 7200.0 / 25.4).round() as i32
                    ))
                })
                .transpose()
        };
        let margins = hwp_convert::PageMarginOverrides {
            top: mm_to_unit("margin_top_mm", top)?,
            bottom: mm_to_unit("margin_bottom_mm", bottom)?,
            left: mm_to_unit("margin_left_mm", left)?,
            right: mm_to_unit("margin_right_mm", right)?,
        };
        let mut page = hwp_convert::official::page_def(preset);
        margins.apply(&mut page);
        if page.margin_left.0 + page.margin_right.0 >= page.width.0
            || page.margin_top.0 + page.margin_bottom.0 >= page.height.0
        {
            anyhow::bail!("페이지 여백 합계는 A4 본문 영역을 남겨야 합니다");
        }
        Ok(Self {
            preset,
            margins,
            strict,
            frames: hwp_convert::FrameFields::default(),
            table_placement: None,
            section_strips: false,
            toc: false,
            font_dirs: Vec::new(),
        })
    }

    /// Parses the five repeatable frame-flag lists (`--doc-head`, `--doc-foot`, `--notice-head`,
    /// `--notice-foot`, `--press-head`) into `frames`, sharing one validator between the CLI and
    /// MCP surfaces (D-01).
    pub fn with_frames(
        mut self,
        doc_head: &[String],
        doc_foot: &[String],
        notice_head: &[String],
        notice_foot: &[String],
        press_head: &[String],
    ) -> anyhow::Result<Self> {
        self.frames = hwp_convert::parse_frame_fields(
            doc_head,
            doc_foot,
            notice_head,
            notice_foot,
            press_head,
        )
        .map_err(|e| anyhow::anyhow!(e))?;
        Ok(self)
    }

    /// Fills in an embedded template's own frame defaults for every key the caller did not
    /// supply. Call after [`Self::with_frames`] so a `--doc-head 기관명=…` wins over the
    /// template's `{{기관명}}` default instead of doubling the row (D-05, reversed).
    pub fn with_template_frames(
        mut self,
        defaults: Option<&crate::commands::skill::TemplateDefaults>,
    ) -> Self {
        let Some(defaults) = defaults else {
            return self;
        };
        for (family, entries) in [
            (&mut self.frames.doc_head, defaults.doc_head),
            (&mut self.frames.doc_foot, defaults.doc_foot),
            (&mut self.frames.notice_head, defaults.notice_head),
            (&mut self.frames.notice_foot, defaults.notice_foot),
            (&mut self.frames.press_head, defaults.press_head),
        ] {
            for (key, value) in entries {
                family
                    .entry((*key).to_string())
                    .or_insert_with(|| (*value).to_string());
            }
        }
        self
    }
}

pub enum NewInput<'a> {
    Markdown {
        text: &'a str,
        base_dir: Option<&'a Path>,
        /// Sandbox roots binding image references inside the markdown (MCP `--root`, #56).
        /// Empty = no check (CLI behavior).
        roots: &'a [PathBuf],
    },
    Json(&'a str),
    Empty,
}

/// Publish newly synthesized HWPX line caches for plain body text in Markdown reports.
fn write_toc_hwpx(
    doc: &hwp_model::Document,
    output: &Path,
    font_dirs: &[PathBuf],
) -> anyhow::Result<hwp_model::WriteReport> {
    use hwp_model::{HwpChar, paragraph::ctrl_char::PARA_BREAK};

    let mut measured = doc.clone();
    let mut fonts = hwp_render::FontStore::new();
    super::convert::load_synthesis_dirs(&mut fonts, font_dirs);
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut measured, &mut fonts, &mut issues);
    issues.absorb(fonts.issues.finish());

    // Only transfer caches in the measured T4 context. The synthesis pass needs to visit
    // the rest of the document to compute the body cursor, but HWPX positions around
    // controls and inside nested lists need their own evidence.
    let mut published = doc.clone();
    for (section, measured_section) in published.sections.iter_mut().zip(measured.sections) {
        for (para, measured_para) in section
            .paragraphs
            .iter_mut()
            .zip(measured_section.paragraphs)
        {
            if para.style == hwp_model::StyleId(0)
                && para.controls.is_empty()
                && para
                    .chars
                    .iter()
                    .all(|ch| matches!(ch, HwpChar::Text(_) | HwpChar::CharCtrl(PARA_BREAK)))
                && measured_para.line_segs.len() > 1
            {
                para.line_segs = measured_para.line_segs;
            }
        }
    }
    let mut report = hwpx::write_document_with_report_with(
        &published,
        output,
        &hwpx::HwpxWriteOptions {
            preserve_linesegs: true,
        },
    )?;
    report
        .warnings
        .extend(super::convert::render_issue_messages(&issues.finish()));
    Ok(report)
}

/// Writes `doc` with `write` (the exact writer the command publishes with) to a private temp
/// file and reads it back, so the `--toc` layout pass measures what the published file holds.
/// A preservation loss refuses here as it would at publish time, so the measurement never
/// runs on a silently reduced document. `command` names the caller (`new`, `compose`) and
/// `switch` the option to drop (`--toc`, `report_blocks.toc`) in messages.
pub(crate) fn published_round_trip(
    doc: &hwp_model::Document,
    write_hwp: bool,
    command: &str,
    switch: &str,
    write: impl Fn(&hwp_model::Document, &std::path::Path) -> anyhow::Result<hwp_model::WriteReport>,
) -> anyhow::Result<hwp_model::Document> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let ext = if write_hwp { "hwp" } else { "hwpx" };
    let path = std::env::temp_dir().join(format!("ahwp-toc-{}-{nanos}.{ext}", std::process::id()));
    // Claim the path exclusively (0600 on unix), so a file planted at the guessable name is
    // refused instead of being followed or overwritten.
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    opts.open(&path).map_err(|e| {
        anyhow::anyhow!(
            "{switch}: 레이아웃용 임시 파일을 만들 수 없습니다: {} ({e})\n해결: 임시 디렉터리(TMPDIR)의 권한을 확인하거나 {switch} 없이 생성하세요",
            path.display()
        )
    })?;
    let result = (|| {
        let report = write(doc, &path)?;
        crate::commands::reject_preservation_loss(command, &report.preservation)?;
        crate::commands::cat::load_document(&path).map_err(|e| {
            anyhow::anyhow!(
                "{switch}: 레이아웃용 재읽기 실패: {e:#}\n해결: {switch} 없이 생성한 뒤 한글에서 목차를 넣으세요"
            )
        })
    })();
    let _ = std::fs::remove_file(&path);
    result
}

/// Which kind of input `execute` read, kept after `input` is consumed.
enum InputKind {
    Json,
    Markdown,
}

#[derive(Debug)]
pub struct NewReport {
    pub output: String,
    pub warnings: Vec<String>,
    pub preservation: hwp_model::PreservationReport,
}

pub fn run(
    output: &Path,
    from: Option<&Path>,
    set_meta: &[String],
    options: &NewOptions,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    run_with_optional_math_mode(output, from, set_meta, options, None, policy)
}

pub fn run_with_math_mode(
    output: &Path,
    from: Option<&Path>,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: hwp_convert::MathMode,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    run_with_optional_math_mode(output, from, set_meta, options, Some(math_mode), policy)
}

fn run_with_optional_math_mode(
    output: &Path,
    from: Option<&Path>,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: Option<hwp_convert::MathMode>,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    let owned;
    let input = match from {
        Some(src) => {
            owned = std::fs::read_to_string(src)?;
            if src
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            {
                NewInput::Json(&owned)
            } else {
                NewInput::Markdown {
                    text: &owned,
                    base_dir: src.parent(),
                    roots: &[],
                }
            }
        }
        None => NewInput::Empty,
    };
    finish_with_optional_math_mode(output, input, set_meta, options, math_mode, policy)
}

/// Same as [`run`] but sources markdown text from an embedded `--template` skeleton
/// (`commands::skill::template_file`) instead of reading `--from` off disk. `base_dir: None`
/// and empty `roots` because embedded template text carries no filesystem-relative image
/// references (GONG-03, TMPL-01).
pub fn run_embedded(
    output: &Path,
    text: &str,
    set_meta: &[String],
    options: &NewOptions,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    run_embedded_with_optional_math_mode(output, text, set_meta, options, None, policy)
}

pub fn run_embedded_with_math_mode(
    output: &Path,
    text: &str,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: hwp_convert::MathMode,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    run_embedded_with_optional_math_mode(output, text, set_meta, options, Some(math_mode), policy)
}

fn run_embedded_with_optional_math_mode(
    output: &Path,
    text: &str,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: Option<hwp_convert::MathMode>,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    finish_with_optional_math_mode(
        output,
        NewInput::Markdown {
            text,
            base_dir: None,
            roots: &[],
        },
        set_meta,
        options,
        math_mode,
        policy,
    )
}

/// Resolves `--template <name>`. Refused together with `--from`: both name the document's
/// content, so accepting them at once would silently pick one.
///
/// Frame flags ARE accepted alongside a template, as overrides rather than additions. Phase 2.4
/// D-05 refused them because a template's 두문/결문 would double up — true of the skeleton as it
/// then stood, which held `수신  {{수신}}` as loose text and emitted zero table controls. The fix
/// was not to keep the refusal but to move those fields into the frame builder
/// (`commands::skill::TemplateDefaults`), where they become real tables whose values default to
/// the template's own slots. A frame flag now replaces one such default; nothing doubles.
///
/// Resolution goes through `commands::skill::template_file`, the same embedded table
/// `--list-templates` reads — never a second embedded copy, never a filesystem path built from
/// `name` (T-02.4-13).
pub fn resolve_template(name: &str, from_given: bool) -> anyhow::Result<&'static str> {
    if from_given {
        anyhow::bail!(
            "--template과 --from은 함께 쓸 수 없습니다: 둘 다 문서 내용을 지정하는 경로입니다. \
             --template {name} 또는 --from 중 하나만 쓰세요."
        );
    }
    crate::commands::skill::template_file(name)
        .map(|file| file.contents)
        .ok_or_else(|| {
            let accepted: Vec<&str> = crate::commands::skill::template_names()
                .map(|(slug, _)| slug)
                .collect();
            anyhow::anyhow!(
                "알 수 없는 템플릿 이름: {name} (사용 가능: {})",
                accepted.join(", ")
            )
        })
}

fn finish_with_optional_math_mode(
    output: &Path,
    input: NewInput<'_>,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: Option<hwp_convert::MathMode>,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    let report = match math_mode {
        Some(math_mode) => execute_with_math_mode(output, input, set_meta, options, math_mode)?,
        None => execute_with_optional_math_mode(output, input, set_meta, options, None)?,
    };
    use hwp_cli::i18n::ReportLabel as Label;
    for warning in &report.warnings {
        policy.warning(Label::DocumentWrite, warning);
    }
    crate::commands::preservation::print_report(&report.preservation, policy);
    let label = Label::CreatedDocument.text(policy.language());
    policy.confirmation(&format!("{label}: {}", output.display()))?;
    Ok(())
}

pub fn execute(
    output: &Path,
    input: NewInput<'_>,
    set_meta: &[String],
    options: &NewOptions,
) -> anyhow::Result<NewReport> {
    execute_with_optional_math_mode(output, input, set_meta, options, None)
}

pub fn execute_with_math_mode(
    output: &Path,
    input: NewInput<'_>,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: hwp_convert::MathMode,
) -> anyhow::Result<NewReport> {
    execute_with_optional_math_mode(output, input, set_meta, options, Some(math_mode))
}

fn execute_with_optional_math_mode(
    output: &Path,
    input: NewInput<'_>,
    set_meta: &[String],
    options: &NewOptions,
    math_mode: Option<hwp_convert::MathMode>,
) -> anyhow::Result<NewReport> {
    let ext = output
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let write_hwp = match ext.as_deref() {
        Some("hwp") => true,
        Some("hwpx") => false,
        Some(other) => anyhow::bail!(
            "지원하지 않는 출력 확장자입니다: .{other} (`ahwp new`는 .hwp 또는 .hwpx만 지원합니다)"
        ),
        None => anyhow::bail!(
            "출력 파일에 확장자가 없습니다: {} (`ahwp new`는 .hwp 또는 .hwpx만 지원합니다)",
            output.display()
        ),
    };
    let preset = options.preset;
    let mut import_warnings = Vec::new();
    let input_kind = match &input {
        NewInput::Json(_) => InputKind::Json,
        _ => InputKind::Markdown,
    };
    if math_mode == Some(hwp_convert::MathMode::Latex) && matches!(input_kind, InputKind::Json) {
        anyhow::bail!(
            "--math latex는 Markdown 입력 전용입니다. Markdown 원고를 --from으로 지정하거나 --math hwp를 사용하세요"
        );
    }
    let mut doc = match input {
        NewInput::Json(text) => {
            if preset.is_some() || options.margins != hwp_convert::PageMarginOverrides::default() {
                anyhow::bail!(
                    "--preset 및 --margin-*은 markdown 입력 전용입니다 (JSON IR은 헤더 포함)"
                );
            }
            if !options.frames.is_empty() {
                anyhow::bail!(
                    "--doc-head/--doc-foot 등 프레임 플래그는 markdown 입력 전용입니다 (JSON IR은 헤더 포함)"
                );
            }
            // JSON IR 입력도 --table-placement를 존중한다 (#296): IR 문서는 converter를
            // 거치지 않으므로 deserialize 뒤 편집 프리미티브로 일괄 적용한다.
            let mut doc = hwp_convert::from_json(text)
                .map_err(|e| anyhow::anyhow!("JSON IR 파싱 실패: {e}"))?;
            if let Some(tp) = options.table_placement {
                hwp_convert::set_table_placement(&mut doc, None, tp);
            }
            doc
        }
        NewInput::Markdown {
            text,
            base_dir,
            roots,
        } => {
            let import_options = hwp_convert::MarkdownImportOptions {
                base_dir,
                roots,
                preset,
                page_margins: options.margins,
                frames: Some(&options.frames),
                table_placement: options.table_placement,
                math_mode: math_mode.unwrap_or(hwp_convert::MathMode::HwpScript),
            };
            let imported = if math_mode.is_some() {
                hwp_convert::from_markdown::from_markdown_report_with_math(text, &import_options)
                    .map(|(doc, warnings, _conversions)| (doc, warnings))
            } else {
                hwp_convert::from_markdown::from_markdown_report(text, &import_options)
            };
            let (doc, warnings) = imported.map_err(|error| {
                if hwp_convert::from_markdown::is_latex_math_conversion_error(&error) {
                    anyhow::anyhow!(
                        "markdown 가져오기 실패: {error}. 지원하는 LaTeX 수식 부분 문법으로 고치거나 `--math hwp`를 지정하세요. 자세한 문법: docs/manual/authoring.md"
                    )
                } else {
                    anyhow::anyhow!(
                        "markdown 가져오기 실패: {error}. 원고 파일과 그림 경로를 확인하세요"
                    )
                }
            })?;
            import_warnings = warnings;
            doc
        }
        NewInput::Empty => hwp_convert::from_markdown_with(
            "",
            &hwp_convert::MarkdownImportOptions {
                base_dir: None,
                roots: &[],
                preset,
                page_margins: options.margins,
                frames: Some(&options.frames),
                table_placement: options.table_placement,
                math_mode: math_mode.unwrap_or(hwp_convert::MathMode::HwpScript),
            },
        ),
    };

    // Frame/preset compatibility warning (T-02.4-05): advisory only, the document is still
    // written. Never contains "계약 위반" (Pitfall 7), so it cannot trip the --strict filter below.
    import_warnings.extend(hwp_convert::compatibility_warnings(&options.frames, preset));

    // --strict: markdown import가 내용을 드롭했으면(HTML 블록 계약 위반) 실패 처리한다.
    if options.strict {
        let drops: Vec<&str> = import_warnings
            .iter()
            .filter(|w| w.contains("계약 위반"))
            .map(String::as_str)
            .collect();
        if !drops.is_empty() {
            anyhow::bail!(
                "--strict: HTML 블록 계약 위반 {}건 드롭\n{}",
                drops.len(),
                drops.join("\n")
            );
        }
    }

    // Rule B20 (#633, #802): refuse, before anything is written, a floating picture or a table
    // wrap in the JSON that the output cannot hold (see `raw_picture_placement`).
    if matches!(input_kind, InputKind::Json) {
        use crate::commands::raw_picture_placement::{Output, check_document};
        let output = if write_hwp { Output::Hwp } else { Output::Hwpx };
        import_warnings.extend(check_document(&doc, output).map_err(|e| anyhow::anyhow!(e))?);
    }

    // The direct HWP5 official-numbering record has evidence for one
    // definition per semantic level only. Reject independently restarted
    // ordered lists before opening the transactional staging path; HWPX
    // remains available for that topology.
    if write_hwp && preset.is_some() {
        hwp5::validate_official_hwp_numbering(&doc).map_err(|error| anyhow::anyhow!(error))?;
    }

    if !options.toc && !options.font_dirs.is_empty() {
        import_warnings.push(
            "--font-dir는 --toc 레이아웃 계산에만 쓰입니다. --toc 없이 지정해 무시했습니다"
                .to_string(),
        );
    }
    // Opt-in report blocks (#620). Strips come first, so the TOC lists a strip's `N. Title`.
    // `--font-dir` (only accepted with `--toc`) feeds the TOC layout pass and the HWP writer's
    // line-cache synthesis alike (#657); without it both fall back to HWP_FONT_DIR / fonts/.
    let synthesis_dirs = if options.toc {
        crate::commands::convert::resolve_font_dirs(options.font_dirs.clone())
    } else {
        Vec::new()
    };
    // #877: bring a table row in which no cell starts to the Hancom-native form once, before the
    // TOC is measured and before the `.hwpx` output is written or verified (the `.hwp` output
    // keeps the row; Hancom opens it).
    if !write_hwp {
        crate::commands::output::project_covered_rows_from(
            &mut doc,
            match input_kind {
                InputKind::Json => RepairInput::JsonIr,
                InputKind::Markdown => RepairInput::Source,
            },
        )?;
    }
    if options.section_strips || options.toc {
        if matches!(input_kind, InputKind::Json) {
            anyhow::bail!(
                "--toc/--section-strips는 markdown 입력 전용입니다\n해결: markdown 원본으로 생성하거나 두 플래그를 빼세요"
            );
        }
        if options.section_strips {
            hwp_convert::report_blocks::apply_section_strips(&mut doc);
        }
        if options.toc {
            match hwp_convert::report_blocks::insert_toc(&mut doc) {
                Some(plan) => {
                    let font_dirs = synthesis_dirs.clone();
                    let layout = hwp_cli::toc::TocLayout {
                        fonts: hwp_cli::toc::TocFonts::Dirs(&font_dirs),
                        switch: "--toc",
                    };
                    // Measure with the writer `new` publishes with (below), on the same fonts.
                    let filled = hwp_cli::toc::backfill(&mut doc, &plan, &layout, |candidate| {
                        published_round_trip(candidate, write_hwp, "new", "--toc", |d, p| {
                            if write_hwp {
                                crate::commands::convert::write_hwp_with_font_dirs(
                                    d,
                                    p,
                                    false,
                                    &synthesis_dirs,
                                )
                            } else {
                                write_toc_hwpx(d, p, &synthesis_dirs)
                            }
                        })
                    })?;
                    if filled.font_fallbacks > 0 {
                        import_warnings.push(format!(
                            "--toc: 레이아웃 글꼴 {}건을 대체 글꼴로 맞췄습니다. 한글의 쪽 나눔과 다를 수 있으니 --font-dir로 문서 글꼴을 지정하세요",
                            filled.font_fallbacks
                        ));
                    }
                }
                None => import_warnings.push(
                    "--toc: 목차에 넣을 `##`·`###`(개요 2·개요 3) 제목이 첫 구역에 없어(또는 65535개를 넘어) 목차를 만들지 않았습니다. 해결: 목차에 넣을 제목을 `##`·`###`로 쓰세요".to_string(),
                ),
            }
        }
    }

    // 메타데이터 지정("키=값")을 덮어쓴다(JSON IR에 있던 값보다 우선).
    for spec in set_meta {
        hwp_convert::apply_meta(&mut doc, spec).map_err(|e| anyhow::anyhow!(e))?;
    }

    let mut writer_report = crate::commands::output::write_validated(
        crate::commands::output::Emitted::hwpx_if(!write_hwp),
        output,
        None,
        |staged| {
            if write_hwp {
                crate::commands::convert::write_hwp_with_font_dirs(
                    &doc,
                    staged,
                    false,
                    &synthesis_dirs,
                )
            } else if options.toc {
                write_toc_hwpx(&doc, staged, &synthesis_dirs)
            } else {
                Ok(hwpx::write_document_with_report(&doc, staged)?)
            }
        },
        |staged, writer_report| {
            crate::commands::reject_preservation_loss("new", &writer_report.preservation)?;
            crate::commands::cat::load_document(staged)
                .map_err(|e| anyhow::anyhow!("생성 문서 재읽기 실패: {e:#}"))?;
            Ok(())
        },
    )?;
    // markdown import 경고(계약 위반 드롭 등)를 리포트에 실어 CLI/MCP에서 프로그램적으로 보이게 한다.
    writer_report.warnings.extend(import_warnings);
    Ok(NewReport {
        output: output.display().to_string(),
        warnings: writer_report.warnings,
        preservation: writer_report.preservation,
    })
}

#[cfg(test)]
mod font_dir_tests {
    use super::*;

    /// #657: `new --toc --font-dir D -o x.hwp` must hand D to the HWP writer's line-cache
    /// synthesis, not only to the TOC layout pass. The empty directory needs no font, so this
    /// runs in CI; HWP_FONT_DIR is never set here, so the assertion is about `--font-dir` alone.
    #[test]
    fn toc_font_dir_reaches_hwp_line_cache_synthesis() {
        let root = std::env::temp_dir().join(format!("ahwp-657-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let fonts = root.join("only-font-dir");
        std::fs::create_dir_all(&fonts).unwrap();
        let output = root.join("t.hwp");
        let options = NewOptions {
            toc: true,
            font_dirs: vec![fonts.clone()],
            ..NewOptions::default()
        };
        crate::commands::convert::SYNTHESIS_FONT_DIRS.with(|seen| seen.borrow_mut().clear());
        execute(
            &output,
            NewInput::Markdown {
                text: "## One\n\nbody\n\n## Two\n\nmore\n",
                base_dir: None,
                roots: &[],
            },
            &[],
            &options,
        )
        .unwrap();
        let seen = crate::commands::convert::SYNTHESIS_FONT_DIRS.with(|seen| seen.take());
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            !seen.is_empty(),
            "HWP line-cache synthesis loaded no font directory"
        );
        assert!(
            seen.iter().all(|dir| dir == &fonts),
            "synthesis loaded {seen:?}, not only the --font-dir {fonts:?}"
        );
    }
}
