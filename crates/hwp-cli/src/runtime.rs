//! ahwp: HWP/HWPX document processing CLI.
//!
//! CLI definitions (`Cli`/`Cmd`/value_enum) live in the library target (`hwp_cli::cli`) so
//! generated-document tests can introspect the command tree. This target only parses
//! arguments and dispatches commands.

// Large json! literals like the hwp_edit tool schema in mcp.rs exceed the default recursion limit (128).
use crate::commands;

use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, ValueEnum as _};

use hwp_cli::cli::{Cli, Cmd, PaperCmd};
use hwp_cli::i18n;
use hwp_cli::terminal_output::{Color, OutputPolicy};

/// Stack for every thread that runs a command or an MCP tool call, including
/// each `hwp serve` connection thread. Deep document nesting recurses in the
/// parsers, so a default 2 MiB thread would abort the process there.
pub(crate) const WORKER_STACK_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn run() -> ExitCode {
    // Clap's derived command construction/parsing exceeds Windows' default 1 MiB main
    // stack in debug builds (observed in CI). Run on a larger worker stack across
    // platforms and build profiles.
    let worker = match std::thread::Builder::new()
        .name("hwp-main".to_string())
        .stack_size(WORKER_STACK_BYTES)
        .spawn(real_main)
    {
        Ok(worker) => worker,
        Err(error) => {
            OutputPolicy::new(Color::Never, false, false).error(
                "could not start the command worker",
                &error.to_string(),
                None,
            );
            return ExitCode::FAILURE;
        }
    };
    match worker.join() {
        Ok(result) => result,
        // Resume the worker panic to preserve its message and behavior.
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn real_main() -> ExitCode {
    let lang = i18n::Lang::detect();
    let mut command = i18n::localize(Cli::command().bin_name("ahwp"), lang);
    let matches = match command.try_get_matches_from_mut(std::env::args_os()) {
        Ok(matches) => matches,
        Err(error) => {
            // Help and parse errors do not produce ArgMatches.
            let args: Vec<_> = std::env::args_os()
                .skip(1)
                .take_while(|arg| arg != "--")
                .collect();
            let color = args
                .iter()
                .enumerate()
                .filter_map(|(index, arg)| {
                    let arg = arg.to_str()?;
                    let value = if arg == "--color" {
                        args.get(index + 1)?.to_str()?
                    } else {
                        arg.strip_prefix("--color=")?
                    };
                    Color::from_str(value, false).ok()
                })
                .next_back()
                .unwrap_or_default();
            let ascii = args.iter().any(|arg| arg == "--ascii");
            let machine = args.iter().any(|arg| arg == "--json");
            OutputPolicy::new(color, ascii, machine).print_clap(
                &error,
                &mut help_target(&command, &args),
                lang,
            );
            return if error.use_stderr() {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            };
        }
    };
    let machine = machine_output(&matches);
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    let policy = OutputPolicy::new(cli.color, cli.ascii, machine).with_language(lang);
    let compare = matches!(&cli.cmd, Cmd::Compare { .. });
    match dispatch(cli, &policy) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report_failure(&policy, lang, &error);
            // A diff-compatible comparison must distinguish differences from failed execution.
            if compare {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// Walks the same visible command path even when clap cannot produce ArgMatches.
fn help_target(root: &clap::Command, args: &[std::ffi::OsString]) -> clap::Command {
    let mut target = root;
    let mut path = root.get_name().to_owned();
    let mut remaining = args.iter();
    while let Some(token) = remaining.next() {
        let Some(token) = token.to_str() else {
            break;
        };
        if token == "--" {
            break;
        }
        if let Some(long) = token.strip_prefix("--") {
            let (name, inline) = long
                .split_once('=')
                .map_or((long, false), |(name, _)| (name, true));
            let Some(option) = target
                .get_arguments()
                .find(|arg| arg.get_long() == Some(name))
            else {
                break;
            };
            if !inline && option.get_action().takes_values() {
                let _ = remaining.next();
            }
            continue;
        }
        let Some(subcommand) = target.find_subcommand(token) else {
            break;
        };
        target = subcommand;
        path.push(' ');
        path.push_str(target.get_name());
        if !target.has_subcommands() {
            break;
        }
    }
    target.clone().bin_name(path)
}

fn report_failure(policy: &OutputPolicy, lang: i18n::Lang, error: &anyhow::Error) {
    use std::io::ErrorKind;

    let io = error.downcast_ref::<std::io::Error>();
    let (reason, next) = match (lang, io.map(std::io::Error::kind)) {
        (i18n::Lang::En, Some(ErrorKind::NotFound)) => (
            Some("File or directory not found"),
            Some("Check the file path and try again."),
        ),
        (i18n::Lang::Ko, Some(ErrorKind::NotFound)) => (
            Some("파일이나 디렉터리가 없습니다"),
            Some("파일 경로를 확인한 뒤 다시 실행하세요."),
        ),
        (i18n::Lang::En, Some(ErrorKind::PermissionDenied)) => (
            Some("Permission denied"),
            Some("Check the file permissions and try again."),
        ),
        (i18n::Lang::Ko, Some(ErrorKind::PermissionDenied)) => (
            Some("접근 권한이 없습니다"),
            Some("파일 권한을 확인한 뒤 다시 실행하세요."),
        ),
        _ => (None, None),
    };
    if let (Some(path), Some(io)) = (error.downcast_ref::<crate::format::InputReadPath>(), io) {
        let path = path.0.display();
        let what = match lang {
            i18n::Lang::En => format!("could not read {path}"),
            i18n::Lang::Ko => format!("파일 읽기 실패 ({path})"),
        };
        policy.error(
            &what,
            &reason.map_or_else(|| io.to_string(), str::to_owned),
            next,
        );
    } else {
        let what = match lang {
            i18n::Lang::En => "command failed",
            i18n::Lang::Ko => "명령 실행 실패",
        };
        policy.error(what, &format!("{error:#}"), next);
    }
}

fn machine_output(matches: &clap::ArgMatches) -> bool {
    matches
        .try_get_one::<bool>("json")
        .ok()
        .flatten()
        .copied()
        .unwrap_or(false)
        || matches
            .try_get_raw("format")
            .ok()
            .flatten()
            .is_some_and(|mut values| values.any(|value| value == "json"))
        || matches
            .subcommand()
            .is_some_and(|(_, sub)| machine_output(sub))
}

fn dispatch(cli: Cli, policy: &OutputPolicy) -> anyhow::Result<()> {
    match cli.cmd {
        Cmd::Paper {
            cmd:
                PaperCmd::Inspect {
                    template,
                    output,
                    json,
                },
        } => commands::paper::run_inspect(&template, output.as_deref(), json, policy),
        Cmd::Paper {
            cmd:
                PaperCmd::Anonymize {
                    input,
                    map,
                    names,
                    from,
                    output,
                    json,
                },
        } => commands::paper_anonymize::run(&commands::paper_anonymize::AnonymizeRequest {
            input: &input,
            map: map.as_deref(),
            names: &names,
            from: from.as_deref(),
            output: output.as_deref(),
            json,
        }),
        Cmd::Paper {
            cmd:
                PaperCmd::Build {
                    template,
                    map,
                    from,
                    output,
                    variant,
                    math,
                    bib,
                    citation_style,
                    korean_rule,
                    korean_first,
                    et_al_after,
                    doi,
                    english_only,
                    report,
                },
        } => {
            let mut bibliography_options = hwp_convert::bib::BibliographyOptions::default();
            if let Some(style) = citation_style {
                bibliography_options.style = match style {
                    hwp_cli::cli::PaperCitationStyleArg::Numeric => {
                        hwp_convert::bib::CitationStyle::Numeric
                    }
                    hwp_cli::cli::PaperCitationStyleArg::AuthorYear => {
                        hwp_convert::bib::CitationStyle::AuthorYear
                    }
                };
            }
            if let Some(rule) = korean_rule {
                bibliography_options.korean_rule = match rule {
                    hwp_cli::cli::KoreanReferenceRuleArg::TranslationNextLine => {
                        hwp_convert::bib::KoreanReferenceRule::TranslationNextLine
                    }
                    hwp_cli::cli::KoreanReferenceRuleArg::KoreanAndEnglish => {
                        hwp_convert::bib::KoreanReferenceRule::KoreanAndEnglish
                    }
                    hwp_cli::cli::KoreanReferenceRuleArg::EnglishThenKorean => {
                        hwp_convert::bib::KoreanReferenceRule::EnglishThenKorean
                    }
                    hwp_cli::cli::KoreanReferenceRuleArg::RomanizedAuthor => {
                        hwp_convert::bib::KoreanReferenceRule::RomanizedAuthor
                    }
                    hwp_cli::cli::KoreanReferenceRuleArg::TranslatedAtEnd => {
                        hwp_convert::bib::KoreanReferenceRule::TranslatedAtEnd
                    }
                };
            }
            if let Some(korean_first) = korean_first {
                bibliography_options.korean_first = korean_first;
            }
            if let Some(et_al_after) = et_al_after {
                bibliography_options.et_al_after = et_al_after;
            }
            bibliography_options.doi = doi;
            bibliography_options.english_only = english_only;
            commands::paper_build::run(
                commands::paper_build::Request {
                    template: &template,
                    map: &map,
                    manuscript: &from,
                    output: &output,
                    variant,
                    math_mode: math.map(hwp_cli::cli::MathDialectArg::canonical),
                    bibliography: bib.as_deref(),
                    bibliography_options,
                    report,
                },
                policy,
            )
        }
        Cmd::Info {
            file,
            json,
            body_stats,
        } => commands::info::run(&file, json, body_stats, policy),
        Cmd::Dump {
            file,
            stream,
            raw,
            json,
        } => commands::dump::run(&file, stream.as_deref(), raw, json),
        Cmd::Cat {
            file,
            format,
            json,
            preview,
            with_header_footer,
            with_hidden,
            with_memos,
            memo_authors,
            with_segments,
            segments,
            password,
        } => commands::cat::run(
            &file,
            if json {
                hwp_cli::cli::TextFormat::Json
            } else {
                format
            },
            preview,
            with_header_footer,
            with_hidden,
            commands::cat::MemoOutput::from_flags(with_memos, memo_authors),
            // The switch and the version are two flags at the CLI and one value here:
            // `None` is the envelope switched off.
            with_segments.then_some(segments),
            password,
        ),
        Cmd::Convert {
            inputs,
            output,
            out_dir,
            to,
            strict,
            loss_report,
            preserve_layout,
            embed_bin,
            media_dir,
            with_header_footer,
            with_hidden,
            font_dir,
            password,
        } => commands::convert::run_multi_with_password(
            &inputs,
            output.as_deref(),
            out_dir.as_deref(),
            to,
            strict,
            loss_report.as_deref(),
            preserve_layout,
            embed_bin,
            &commands::convert::MdOpts {
                media_dir: media_dir.as_deref(),
                with_header_footer,
                with_hidden,
            },
            font_dir,
            password,
            policy,
        ),
        Cmd::Grep {
            pattern,
            file,
            ignore_case,
        } => commands::grep::run(&pattern, &file, ignore_case),
        Cmd::Merge {
            inputs,
            output,
            strict,
            loss_report,
            password,
        } => {
            commands::merge::run(&inputs, &output, strict, loss_report.as_deref(), password)?;
            let label = i18n::ReportLabel::MergedDocuments.text(policy.language());
            let count = inputs.len();
            let detail = match policy.language() {
                i18n::Lang::En => format!("{count} inputs"),
                i18n::Lang::Ko => format!("입력 {count}개"),
            };
            policy.confirmation(&format!("{label}: {} ({detail})", output.display()))?;
            Ok(())
        }
        Cmd::Split {
            input,
            out_dir,
            pages,
            from,
            to,
            end_exclusive,
            source_sha256,
            range_report,
            strict,
            loss_report,
            password,
        } => {
            let report = commands::split::run(
                &input,
                &out_dir,
                &pages,
                from.map(|from| commands::split::RangeRequest {
                    from,
                    to,
                    end_exclusive,
                    source_sha256,
                    report: range_report,
                }),
                strict,
                loss_report.as_deref(),
                password,
            )?;
            let label = i18n::ReportLabel::SplitDocument.text(policy.language());
            let count = report.fragments.len();
            let detail = match policy.language() {
                i18n::Lang::En => format!("{count} fragments"),
                i18n::Lang::Ko => format!("조각 {count}개"),
            };
            policy.confirmation(&format!("{label}: {} ({detail})", out_dir.display()))?;
            Ok(())
        }
        Cmd::Render {
            input,
            output,
            pages,
            dpi,
            format,
            report,
            layout_json,
            font_dir,
            password,
        } => commands::render::run_with_password(
            &input,
            &output,
            &pages,
            dpi,
            format,
            font_dir,
            report.as_deref(),
            layout_json.as_deref(),
            password,
            policy,
        ),
        Cmd::Diff {
            input,
            r#ref,
            page,
            dpi,
            out,
            font_dir,
            tolerance,
            format,
            json,
            ours_png,
        } => commands::diff::run(
            &input,
            &r#ref,
            page,
            dpi,
            out.as_deref(),
            font_dir,
            tolerance,
            if json {
                hwp_cli::cli::DiffFormat::Json
            } else {
                format
            },
            ours_png.as_deref(),
            policy,
        ),
        Cmd::Compare {
            a,
            b,
            format,
            json,
            password,
        } => match commands::compare::run(
            &a,
            &b,
            if json {
                hwp_cli::cli::CompareFormat::Json
            } else {
                format
            },
            password,
            policy,
        )? {
            commands::compare::CompareOutcome::Identical => Ok(()),
            commands::compare::CompareOutcome::Different => std::process::exit(1),
        },
        Cmd::Mcp { font_dir, root } => commands::mcp::run(font_dir, root),
        Cmd::Serve {
            addr,
            root,
            font_dir,
            files,
        } => commands::mcp::serve(addr, root, font_dir, files),
        Cmd::Update {
            check,
            tag,
            force,
            json,
        } => commands::update::run(check, tag.as_deref(), force, json, policy),
        Cmd::New {
            output,
            from,
            math,
            template,
            list_templates,
            set_meta,
            preset,
            margin_top,
            margin_bottom,
            margin_left,
            margin_right,
            strict,
            doc_head,
            doc_foot,
            notice_head,
            notice_foot,
            press_head,
            table_placement,
            section_strips,
            toc,
            font_dir,
        } => {
            if list_templates {
                commands::skill::print_template_list();
                return Ok(());
            }
            // clap's `required_unless_present = "list_templates"` guarantees `output` is `Some`
            // on every path that reaches here.
            let output = output.expect("clap requires --output unless --list-templates");
            let embedded = template
                .as_deref()
                .map(|name| commands::new::resolve_template(name, from.is_some()))
                .transpose()?;
            // A template names the profile it was written for and the frames it needs; both are
            // defaults an explicit flag overrides.
            let template_defaults = template
                .as_deref()
                .and_then(commands::skill::template_defaults);
            let options = commands::new::NewOptions::from_millimetres(
                preset
                    .map(hwp_cli::cli::PresetArg::canonical)
                    .or(template_defaults.as_ref().map(|d| d.preset)),
                margin_top,
                margin_bottom,
                margin_left,
                margin_right,
                strict,
            )?
            .with_frames(
                &doc_head,
                &doc_foot,
                &notice_head,
                &notice_foot,
                &press_head,
            )?
            .with_template_frames(template_defaults.as_ref());
            let options = commands::new::NewOptions {
                table_placement: table_placement.map(hwp_cli::cli::TablePlacementArg::canonical),
                section_strips,
                toc,
                font_dirs: font_dir,
                ..options
            };
            match math.map(hwp_cli::cli::MathDialectArg::canonical) {
                Some(math_mode) => match embedded {
                    Some(text) => commands::new::run_embedded_with_math_mode(
                        &output, text, &set_meta, &options, math_mode, policy,
                    ),
                    None => commands::new::run_with_math_mode(
                        &output,
                        from.as_deref(),
                        &set_meta,
                        &options,
                        math_mode,
                        policy,
                    ),
                },
                None => match embedded {
                    Some(text) => {
                        commands::new::run_embedded(&output, text, &set_meta, &options, policy)
                    }
                    None => {
                        commands::new::run(&output, from.as_deref(), &set_meta, &options, policy)
                    }
                },
            }
        }
        Cmd::Compose {
            spec,
            output,
            format,
            dry_run,
            report,
            allow_visual_fallback,
        } => commands::compose::run(
            &spec,
            &output,
            format,
            dry_run,
            report,
            allow_visual_fallback,
            policy,
        ),
        Cmd::Template {
            template,
            data,
            output,
            template_format,
            data_format,
            dry_run,
            report,
        } => commands::template::run(
            &template,
            &data,
            &output,
            template_format,
            data_format,
            dry_run,
            report,
            policy,
        ),
        Cmd::Edit(args) => {
            if args.ops.is_some() {
                // #531: an ops file refused while loading still leaves the requested report.
                let refused = (
                    args.output.clone(),
                    args.report.clone(),
                    args.dry_run,
                    args.ops.clone(),
                );
                let (input, output, plan) = match commands::edit::EditPlan::from_ops(args) {
                    Ok(built) => built,
                    Err(error) => {
                        let (output, report, dry_run, ops) = refused;
                        // apply_form_bindings publishes only its receipt, as in run(); the
                        // write is best-effort so it never masks the refusal.
                        let binding = ops
                            .as_deref()
                            .is_some_and(crate::edit_ops::ops_file_names_form_bindings);
                        if !binding
                            && let Err(write_error) = commands::edit::emit_refused_before_plan(
                                &output, report, dry_run, &error,
                            )
                        {
                            eprintln!("경고: 거부 보고서를 쓰지 못했습니다: {write_error:#}");
                        }
                        return Err(error);
                    }
                };
                commands::edit::run(&input, &output, &plan, policy)
            } else {
                let (input, output, plan) = commands::edit::EditPlan::from_args(args);
                commands::edit::run(&input, &output, &plan, policy)
            }
        }
        Cmd::Fields { file, json } => commands::fields::run(&file, json, policy),
        Cmd::Bookmarks { file, json } => commands::bookmarks::run(&file, json, policy),
        Cmd::Styles { file, format, json } => commands::styles::run(
            &file,
            if json {
                hwp_cli::cli::StylesFormat::Json
            } else {
                format
            },
            policy,
        ),
        Cmd::Slots {
            file,
            json,
            forms,
            occurrences,
        } => commands::slots::run(&file, json, forms, occurrences, policy),
        Cmd::Fill {
            input,
            output,
            set,
            data,
            json,
            allow_partial,
            forms,
        } => commands::fill::run(
            &input,
            &output,
            &set,
            data.as_deref(),
            json,
            allow_partial,
            forms,
            policy,
        ),
        Cmd::Validate { file, json } => commands::validate::run(&file, json, policy),
        Cmd::Redact {
            input,
            output,
            only,
            exclude,
            mask_char,
            strict_accounts,
            report,
            dry_run,
            verify,
            metadata,
            metadata_only,
        } => {
            let options = hwp_convert::redact::RedactOptions {
                detectors: hwp_convert::redact::DetectorSet::from_lists(&only, &exclude)
                    .map_err(anyhow::Error::msg)?,
                mask_char: hwp_convert::redact::validate_mask_char(&mask_char)
                    .map_err(anyhow::Error::msg)?,
                strict_accounts,
                ..Default::default()
            };
            commands::redact::run(
                &commands::redact::RedactRequest {
                    input: &input,
                    output: &output,
                    options,
                    metadata: commands::redact::MetadataMode::from_flags(metadata, metadata_only)?,
                    report: report.as_deref(),
                    dry_run,
                    verify,
                    print_dry_run_report: true,
                },
                policy,
            )
        }
        Cmd::Lint {
            file,
            profile,
            json,
            strict,
        } => {
            let profile = match profile {
                hwp_cli::cli::LintProfileArg::Gongmun => hwp_convert::lint::LintProfile::Gongmun,
                hwp_cli::cli::LintProfileArg::Report => hwp_convert::lint::LintProfile::Report,
            };
            commands::lint::run(&file, profile, json, strict, policy)
        }
        Cmd::Certify {
            input,
            policy,
            report,
        } => commands::certify::run(&input, &policy, &report),
        Cmd::Corpus { manifest, report } => commands::corpus::run(&manifest, &report),
        Cmd::Skill { cmd } => match cmd {
            hwp_cli::cli::SkillCmd::Export {
                output,
                install,
                quick_profile,
            } => commands::skill::run(output, install, quick_profile, policy),
        },
    }
}
