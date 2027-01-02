//! `hwp template` - bounded TemplateSpec/Data v1 expansion and native output.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::commands::covered_row_repair::{
    Language, RepairFacts, RepairOperation, covered_row_repair,
};
use anyhow::Context as _;
use hwp_cli::cli::SpecFormatArg;
use hwp_cli::document_spec::SpecInputFormat;
use hwp_cli::template_spec::{
    self, ExpandedOutput, ExpandedTemplate, TemplateError, TemplateMode, TemplateReport,
    TemplateVersion, ValidationStatus,
};
use sha2::{Digest as _, Sha256};

use crate::commands::output::SnapshotOutputMode;

struct InputHashes {
    template: String,
    data: String,
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    template_path: &Path,
    data_path: &Path,
    output: &Path,
    template_format: Option<SpecFormatArg>,
    data_format: Option<SpecFormatArg>,
    dry_run: bool,
    print_report: bool,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) -> anyhow::Result<()> {
    let template_input = read_bounded(
        template_path,
        template_spec::MAX_TEMPLATE_BYTES,
        "TemplateSpec",
    )?;
    let data_input = read_bounded(data_path, template_spec::MAX_DATA_BYTES, "TemplateData")?;
    let template_format = template_format
        .map(spec_format)
        .map(Ok)
        .unwrap_or_else(|| template_spec::infer_input_format(template_path))
        .map_err(template_error)?;
    let data_format = data_format
        .map(spec_format)
        .map(Ok)
        .unwrap_or_else(|| template_spec::infer_input_format(data_path))
        .map_err(template_error)?;
    let base_dir = hwp_cli::asset_snapshot::parent_dir(template_path);
    let sources = [template_path.to_path_buf(), data_path.to_path_buf()];
    let report = execute_text(
        &template_input,
        template_format,
        &data_input,
        data_format,
        base_dir,
        output,
        dry_run,
        &sources,
        &[],
    )?;
    if print_report || dry_run {
        println!("{}", serialize_report(&report)?);
    } else {
        use hwp_cli::i18n::{Lang, ReportLabel as Label};
        let label = Label::GeneratedTemplate.text(policy.language());
        let regions = report.expansion.regions.len();
        let detail = match policy.language() {
            Lang::En => format!("{regions} regions"),
            Lang::Ko => format!("영역 {regions}개"),
        };
        policy.confirmation(&format!("{label}: {} ({detail})", output.display()))?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn execute_text(
    template_input: &str,
    template_format: SpecInputFormat,
    data_input: &str,
    data_format: SpecInputFormat,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    source_paths: &[PathBuf],
    roots: &[PathBuf],
) -> anyhow::Result<TemplateReport> {
    execute_text_with_fonts(
        template_input,
        template_format,
        data_input,
        data_format,
        base_dir,
        output,
        dry_run,
        source_paths,
        None,
        roots,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_text_with_fonts(
    template_input: &str,
    template_format: SpecInputFormat,
    data_input: &str,
    data_format: SpecInputFormat,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    source_paths: &[PathBuf],
    font_files: Option<&[PathBuf]>,
    roots: &[PathBuf],
) -> anyhow::Result<TemplateReport> {
    let template =
        template_spec::parse_template(template_input, template_format).map_err(template_error)?;
    let data = template_spec::parse_data(data_input, data_format).map_err(template_error)?;
    let expanded = template_spec::expand_template(&template, &data, base_dir, roots)
        .map_err(template_error)?;
    let mut immutable_inputs = source_paths
        .iter()
        .map(PathBuf::as_path)
        .collect::<Vec<_>>();
    match &expanded.output {
        ExpandedOutput::Reference { path, .. }
        | ExpandedOutput::ReferenceRegenerate { path, .. } => immutable_inputs.push(path),
        ExpandedOutput::Compose(_) => {}
    }
    let accepted = crate::commands::output::reject_output_aliases(output, &immutable_inputs);

    let input_hashes = InputHashes {
        template: template_spec::sha256_hex(template_input.as_bytes()),
        data: template_spec::sha256_hex(data_input.as_bytes()),
    };
    (accepted.and_then(|()| {
        execute_expanded(
            expanded,
            &template,
            base_dir,
            output,
            dry_run,
            input_hashes,
            font_files,
            roots,
        )
    }))
    .map_err(|error| {
        // The output is looked up, and a reference document copied, outside the steps that redact.
        if super::output::staging_name_too_long(&error) {
            return sanitize_failure(error, "", "");
        }
        error
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_expanded(
    expanded: ExpandedTemplate,
    template: &template_spec::TemplateSpec,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    input_hashes: InputHashes,
    font_files: Option<&[PathBuf]>,
    roots: &[PathBuf],
) -> anyhow::Result<TemplateReport> {
    let mode = expanded.mode.clone();
    let plan = expanded.plan.clone();
    ensure_report_budget(&plan)?;
    let mut reference_hash = None;
    let mut compose_report = None;
    let (semantic_validation, package_validation) = match &expanded.output {
        ExpandedOutput::Compose(document) => {
            let report = crate::commands::compose::execute_spec_with_source_and_fonts(
                document, base_dir, output, dry_run, false, None, font_files, roots,
            )
            .map_err(|error| sanitize_failure(error, "compose_rejected", "/source/document"))?;
            let validation = if dry_run {
                ValidationStatus::NotRun
            } else {
                ValidationStatus::Passed
            };
            compose_report = Some(report);
            (validation, validation)
        }
        ExpandedOutput::Reference {
            path,
            placeholders,
            fields,
        } => {
            require_hwpx_output(output)?;
            recheck_reference(path, base_dir, roots)?;
            let output_mode = if dry_run {
                SnapshotOutputMode::ValidateOnly
            } else {
                SnapshotOutputMode::Publish
            };
            let (hash, _) = crate::commands::output::write_with_private_input_snapshot(
                crate::commands::output::Emitted::Hwpx,
                output,
                path,
                hwpx::NATIVE_PACKAGE_LIMITS.max_total_uncompressed_bytes,
                output_mode,
                |snapshot, staged, _| {
                    // #904: on the bounded snapshot, after its size limit, in every output mode.
                    refuse_covered_row_reference(snapshot, output)?;
                    hwpx::patch::fill_template_values(snapshot, staged, placeholders, fields)
                        .map_err(|error| {
                            sanitize_failure(
                                error.into(),
                                "reference_fill_rejected",
                                "/source/bindings",
                            )
                        })
                },
                |staged, counts| {
                    validate_reference_counts(template, counts).map_err(template_error)?;
                    verify_reference_output(staged).map_err(|_| {
                        sanitized_downstream("reference_fill_rejected", "/source/bindings")
                    })
                },
            )?;
            reference_hash = Some(hash);
            (ValidationStatus::Passed, ValidationStatus::Passed)
        }
        ExpandedOutput::ReferenceRegenerate {
            path,
            strict_unsupported_objects,
            document,
        } => {
            if !strict_unsupported_objects {
                return Err(template_error(TemplateError::single(
                    "strict_gate_required",
                    "/source/strict_unsupported_objects",
                    "reference regeneration requires the strict gate",
                )));
            }
            recheck_reference(path, base_dir, roots)?;
            let output_mode = if dry_run {
                SnapshotOutputMode::PlanOnly
            } else {
                SnapshotOutputMode::Publish
            };
            let (hash, mut report) = crate::commands::output::write_with_private_input_snapshot(
                crate::commands::output::Emitted::hwpx_if(
                    crate::commands::output::is_hwpx_destination(output),
                ),
                output,
                path,
                hwpx::NATIVE_PACKAGE_LIMITS.max_total_uncompressed_bytes,
                output_mode,
                |snapshot, staged, _| {
                    // #904: on the bounded snapshot, after its size limit, in every output mode.
                    refuse_covered_row_reference(snapshot, output)?;
                    strict_reference_gate(snapshot, staged).map_err(|error| {
                        sanitize_failure(
                            error,
                            "unsupported_reference_object",
                            "/source/strict_unsupported_objects",
                        )
                    })?;
                    crate::commands::compose::execute_spec_with_source_and_fonts(
                        document, base_dir, staged, dry_run, false, None, font_files, roots,
                    )
                    .map_err(|error| {
                        sanitize_failure(error, "compose_rejected", "/source/document")
                    })
                },
                |_, _| Ok(()),
            )?;
            reference_hash = Some(hash);
            report.output = output.display().to_string();
            let validation = if dry_run {
                ValidationStatus::NotRun
            } else {
                ValidationStatus::Passed
            };
            compose_report = Some(report);
            (validation, validation)
        }
    };

    let output_hash = if dry_run {
        None
    } else {
        Some(hash_file(output)?)
    };
    let (changed_regions, generated_regions) = match mode {
        TemplateMode::ReferencePackagePreserving => (plan.regions.clone(), Vec::new()),
        TemplateMode::Compose | TemplateMode::ReferenceRegenerate => {
            (Vec::new(), plan.regions.clone())
        }
    };
    Ok(TemplateReport {
        schema_version: TemplateVersion::V1,
        data_schema_version: TemplateVersion::V1,
        output: output.display().to_string(),
        dry_run,
        deterministic: true,
        mode,
        template_sha256: input_hashes.template,
        data_sha256: input_hashes.data,
        reference_sha256: reference_hash,
        output_sha256: output_hash,
        provided_variables: expanded.provided_variables,
        defaulted_variables: expanded.defaulted_variables,
        expansion: plan,
        changed_regions,
        generated_regions,
        unsupported: Vec::new(),
        fallback: Vec::new(),
        dropped: Vec::new(),
        template_validation: ValidationStatus::Passed,
        data_validation: ValidationStatus::Passed,
        semantic_validation,
        package_validation,
        compose: compose_report,
    })
}

pub(crate) fn serialize_report(report: &TemplateReport) -> anyhow::Result<String> {
    let serialized = serde_json::to_string_pretty(report)?;
    if serialized.len() > template_spec::MAX_REPORT_BYTES {
        return Err(template_error(TemplateError::single(
            "report_limit_exceeded",
            "/expansion",
            "template report exceeds the response byte budget",
        )));
    }
    Ok(serialized)
}

fn ensure_report_budget(plan: &template_spec::ExpansionPlan) -> anyhow::Result<()> {
    const FIXED_REPORT_RESERVE: usize = 1024 * 1024;
    let compact = serde_json::to_vec(plan)?;
    let estimated = compact
        .len()
        .checked_mul(4)
        .and_then(|bytes| bytes.checked_add(FIXED_REPORT_RESERVE))
        .unwrap_or(usize::MAX);
    if estimated > template_spec::MAX_REPORT_BYTES {
        return Err(template_error(TemplateError::single(
            "report_limit_exceeded",
            "/expansion",
            "template report exceeds the response byte budget",
        )));
    }
    Ok(())
}

fn verify_reference_output(path: &Path) -> anyhow::Result<()> {
    let read = hwpx::read_document(path).context("reference output semantic read failed")?;
    reject_read_warnings("template", &read.warnings)?;
    let validation = crate::commands::validate::validate_json(path);
    if validation.get("valid").and_then(serde_json::Value::as_bool) != Some(true) {
        anyhow::bail!("reference output package validation failed");
    }
    Ok(())
}

fn validate_reference_counts(
    template: &template_spec::TemplateSpec,
    counts: &hwpx::patch::TemplateFillCounts,
) -> Result<(), TemplateError> {
    let template_spec::TemplateSource::ReferenceHwpx { bindings, .. } = &template.source else {
        return Ok(());
    };
    let mut issues = Vec::new();
    for (index, binding) in bindings.iter().enumerate() {
        let count = match binding.target {
            template_spec::ReferenceTarget::Placeholder => {
                counts.placeholders.get(&binding.name).copied().unwrap_or(0)
            }
            template_spec::ReferenceTarget::Field => {
                counts.fields.get(&binding.name).copied().unwrap_or(0)
            }
        };
        let valid = match binding.target {
            template_spec::ReferenceTarget::Placeholder => count > 0,
            template_spec::ReferenceTarget::Field => count == 1,
        };
        if !valid {
            issues.push(template_spec::TemplateIssue {
                code: "reference_target_missing".to_string(),
                pointer: format!("/source/bindings/{index}"),
                message: "requested reference target was not found exactly as required".to_string(),
            });
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(TemplateError::new(issues))
    }
}

fn strict_reference_gate(input: &Path, output: &Path) -> anyhow::Result<()> {
    let read = hwpx::read_document(input).context("reference read failed")?;
    reject_read_warnings("template reference read", &read.warnings)?;
    // A discarded proof: the reference itself went through `refuse_covered_row_reference`.
    crate::commands::output::validate_without_publish(
        crate::commands::output::Emitted::Other,
        output,
        Some(input),
        |staged| {
            let mut report = hwpx::write_document_with_report(&read.document, staged)?;
            report.preservation.extend(
                crate::commands::preservation::inspect_same_format_container(input, staged)?,
            );
            Ok(report)
        },
        |staged, report| {
            crate::commands::reject_preservation_loss(
                "template reference regeneration",
                &report.preservation,
            )?;
            crate::commands::edit::verify_document(staged, &read.document)
                .context("reference strict semantic gate failed")
        },
    )?;
    Ok(())
}

fn reject_read_warnings(context: &str, warnings: &[String]) -> anyhow::Result<()> {
    if warnings.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "{context}: strict reference read emitted {} diagnostic(s)",
        warnings.len()
    )
}

fn recheck_reference(path: &Path, base_dir: &Path, roots: &[PathBuf]) -> anyhow::Result<()> {
    let base = std::fs::canonicalize(base_dir).context("template base directory recheck failed")?;
    let metadata = std::fs::symlink_metadata(path).context("reference recheck failed")?;
    let canonical = std::fs::canonicalize(path).context("reference canonical recheck failed")?;
    let outside_roots = !roots.is_empty() && !roots.iter().any(|root| canonical.starts_with(root));
    if metadata.file_type().is_symlink()
        || !metadata.file_type().is_file()
        || !canonical.starts_with(base)
        || outside_roots
    {
        return Err(sanitized_downstream("invalid_reference", "/source/path"));
    }
    Ok(())
}

/// #877: the shared input guard, inside the `template_spec` error envelope. A reference document
/// with a table `ahwp convert` repairs is refused before anything is staged, in a normal run and a
/// dry run alike, with content-free locations and the repair. `snapshot` holds the bytes to
/// check.
fn refuse_covered_row_reference(snapshot: &Path, output: &Path) -> anyhow::Result<()> {
    // #877 is HWPX-only: an `.hwp` destination keeps its previous gate outcome.
    if !output
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hwpx"))
    {
        return Ok(());
    }
    let Some(doc) = crate::commands::output::read_guard_input(snapshot) else {
        return Ok(());
    };
    let Some(tables) = crate::commands::output::covered_row_document_locations(&doc) else {
        return Ok(());
    };
    let repair = covered_row_repair(&RepairFacts::new(
        &doc,
        snapshot,
        RepairOperation::TemplateReference,
    ))
    .render(Language::English);
    // Bounded: the first table and a count, so the envelope stays under its diagnostic budget.
    let first = tables
        .first()
        .map(crate::commands::validate::CoveredRowTable::english)
        .unwrap_or_default();
    let locations = match tables.len() {
        0 | 1 => first,
        n => format!("{first}; and {} more table(s)", n - 1),
    };
    Err(template_error(TemplateError::single(
        "covered_row_table",
        "/source/path",
        format!(
            "the reference document has a table with a row in which no cell starts ({locations}); \
             Hancom cannot open such an .hwpx. {repair}"
        ),
    )))
}

fn require_hwpx_output(output: &Path) -> anyhow::Result<()> {
    if output.extension().and_then(|extension| extension.to_str()) == Some("hwpx") {
        Ok(())
    } else {
        Err(template_error(TemplateError::single(
            "invalid_output",
            "/output",
            "reference package-preserving mode requires a .hwpx output",
        )))
    }
}

pub(crate) fn read_bounded(path: &Path, limit: usize, label: &str) -> anyhow::Result<String> {
    let file = std::fs::File::open(path)
        .with_context(|| format!("{label}를 열 수 없습니다: {}", path.display()))?;
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .with_context(|| format!("{label}를 읽을 수 없습니다: {}", path.display()))?;
    if bytes.len() > limit {
        return Err(template_error(TemplateError::single(
            "limit_exceeded",
            "",
            format!("{label} exceeds {limit} bytes"),
        )));
    }
    String::from_utf8(bytes).map_err(|_| {
        template_error(TemplateError::single(
            "invalid_encoding",
            "",
            format!("{label} must be UTF-8"),
        ))
    })
}

fn hash_file(path: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("hash input open failed: {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn spec_format(format: SpecFormatArg) -> SpecInputFormat {
    match format {
        SpecFormatArg::Json => SpecInputFormat::Json,
        SpecFormatArg::Yaml => SpecInputFormat::Yaml,
    }
}

/// Redacts a failure, which can hold data. A path that is too long says nothing about the data, so it
/// keeps its own advice (#1072).
fn sanitize_failure(error: anyhow::Error, code: &str, pointer: &str) -> anyhow::Error {
    if !super::output::staging_name_too_long(&error) {
        return sanitized_downstream(code, pointer);
    }
    template_error(TemplateError::single(
        "output_name_too_long",
        "",
        "the path of the output is too long to stage a file beside it; give -o a shorter file name or directory",
    ))
}

fn sanitized_downstream(code: &str, pointer: &str) -> anyhow::Error {
    template_error(TemplateError::single(
        code,
        pointer,
        "native processing rejected the request; data-derived details are redacted",
    ))
}

fn template_error(error: TemplateError) -> anyhow::Error {
    let envelope = serde_json::json!({
        "error": "template_spec",
        "issues": error.issues(),
        "truncated": error.truncated(),
        "total_or_at_least": error.total_or_at_least(),
    });
    let serialized = serde_json::to_string_pretty(&envelope)
        .unwrap_or_else(|_| "template_spec validation failed".to_string());
    if serialized.len() <= template_spec::MAX_DIAGNOSTIC_BYTES {
        return anyhow::anyhow!(serialized);
    }
    anyhow::anyhow!(
        "{}",
        serde_json::json!({
            "error": "template_spec",
            "issues": [{
                "code": "diagnostics_truncated",
                "pointer": "",
                "message": "diagnostics exceeded the response byte budget"
            }],
            "truncated": true,
            "total_or_at_least": error.total_or_at_least()
        })
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitized_downstream_never_carries_source_error_or_secret() {
        let error = sanitized_downstream("compose_rejected", "/source/document");
        let display = format!("{error:#}");
        assert!(display.contains("compose_rejected"));
        assert!(!display.contains("TOPSECRET_CANARY"));
    }
}
