//! Content-free preservation accounting for native document publication.
//!
//! Paths, package entry names, document text, and payload hashes are used only
//! inside the comparison. Public reports contain stable codes and aggregate
//! counts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use hwp_model::{
    Control, Document, Paragraph, PreservationCode, PreservationDisposition, PreservationEvent,
    PreservationReport, PreservationResourceKind,
};
use sha2::{Digest as _, Sha256};

use crate::format::FileFormat;

/// Compare native containers after a same-format write.
pub(crate) fn inspect_same_format_container(
    source: &Path,
    output: &Path,
) -> anyhow::Result<PreservationReport> {
    inspect_same_format_container_with_binary_allowance(source, output, 0)
}

/// Compare native containers while allowing only the exact number of binary
/// entries deliberately removed by the requested edit.
pub(crate) fn inspect_same_format_container_with_binary_allowance(
    source: &Path,
    output: &Path,
    removed_binary_allowance: usize,
) -> anyhow::Result<PreservationReport> {
    let source_format = crate::format::detect(source)?;
    let output_format = crate::format::detect(output)?;
    if source_format != output_format {
        return Ok(PreservationReport::new());
    }
    match source_format {
        FileFormat::Hwp5 => inspect_hwp_container(source, output, removed_binary_allowance),
        FileFormat::Hwpx => inspect_hwpx_package(source, output, removed_binary_allowance),
    }
}

pub(crate) fn intentional_removed_binary_assets(source: &Document, edited: &Document) -> usize {
    removed_multiset_count(
        resolved_picture_asset_multiset(source),
        resolved_picture_asset_multiset(edited),
    )
}

/// Compare semantic resources for conversion, irrespective of container format.
pub(crate) fn inspect_conversion_semantics(
    source: &Document,
    output: &Document,
) -> PreservationReport {
    let mut report = PreservationReport::new();

    let removed_assets = removed_multiset_count(binary_multiset(source), binary_multiset(output));
    record_removed(
        &mut report,
        PreservationCode::BinaryAssetRemoved,
        PreservationResourceKind::BinaryAsset,
        removed_assets,
    );

    let source_controls = control_multiset(source);
    let output_controls = control_multiset(output);
    let removed_controls = removed_multiset_count(source_controls, output_controls);
    record_removed(
        &mut report,
        PreservationCode::ControlRemoved,
        PreservationResourceKind::Control,
        removed_controls,
    );

    let removed_relationships = resolved_picture_relationships(source)
        .saturating_sub(resolved_picture_relationships(output));
    record_removed(
        &mut report,
        PreservationCode::BinaryRelationshipRemoved,
        PreservationResourceKind::Relationship,
        removed_relationships,
    );

    let removed_metadata = metadata_values(source)
        .into_iter()
        .zip(metadata_values(output))
        .filter(|(source, output)| source.is_some() && source != output)
        .count()
        + usize::from(
            source.metadata.create_time.is_some()
                && source.metadata.create_time != output.metadata.create_time,
        )
        + usize::from(
            source.metadata.modify_time.is_some()
                && source.metadata.modify_time != output.metadata.modify_time,
        );
    record_removed(
        &mut report,
        PreservationCode::MetadataValueRemoved,
        PreservationResourceKind::Metadata,
        removed_metadata,
    );

    report
}

/// Account for package/container-level assets that a cross-format conversion
/// cannot carry, using only what the IR retained from the source container.
///
/// - hwpx → hwp: `Document::hwpx_extra_entries` (DocOptions, original
///   META-INF/* overrides, extra previews, scripts, ...) have no counterpart in
///   an HWP container and are dropped by the hwp5 writer. The hwpx reader
///   already excludes entries the writer regenerates byte-identically
///   (`is_writer_default_entry`), so every remaining entry is a genuine loss.
/// - hwp → hwpx: the `hwp5_xml_template`/`hwp5_doc_history` pass-through slots
///   have no HWPX package representation, so their streams (and owning
///   storages) disappear. Opaque CFB streams the IR never captured
///   (MemoExtended, Scripts, ...) stay invisible here by design — this phase
///   deliberately does not diff the raw container.
///
/// Same-format pairs return an empty report; the package-level same-format
/// inspector owns that case.
pub(crate) fn inspect_cross_format_container(
    source: &Document,
    source_format: FileFormat,
    target_format: FileFormat,
) -> PreservationReport {
    let mut report = PreservationReport::new();
    match (source_format, target_format) {
        (FileFormat::Hwpx, FileFormat::Hwp5) => record_removed(
            &mut report,
            PreservationCode::HwpxPackageEntryRemoved,
            PreservationResourceKind::PackageEntry,
            source.hwpx_extra_entries.len(),
        ),
        (FileFormat::Hwp5, FileFormat::Hwpx) => {
            record_removed(
                &mut report,
                PreservationCode::HwpContainerStreamRemoved,
                PreservationResourceKind::ContainerStream,
                source.hwp5_xml_template.len() + source.hwp5_doc_history.len(),
            );
            record_removed(
                &mut report,
                PreservationCode::HwpContainerStorageRemoved,
                PreservationResourceKind::ContainerStorage,
                usize::from(!source.hwp5_xml_template.is_empty())
                    + usize::from(!source.hwp5_doc_history.is_empty()),
            );
        }
        _ => {}
    }
    report
}

/// Turns `hwp_convert::document_merge::MergeLoss` values into typed
/// `PreservationEvent`s (D-14). Emits code, resource, disposition and count
/// only — never a field name's content, a title string or any document text.
pub(crate) fn inspect_document_merge_losses(
    losses: &[hwp_convert::document_merge::MergeLoss],
) -> PreservationReport {
    let mut report = PreservationReport::new();
    for loss in losses {
        match loss {
            hwp_convert::document_merge::MergeLoss::PackagePassthroughDropped {
                fields, ..
            } => {
                record_removed(
                    &mut report,
                    PreservationCode::DocumentPackagePassthroughDropped,
                    PreservationResourceKind::PackageEntry,
                    fields.len(),
                );
            }
            hwp_convert::document_merge::MergeLoss::MetadataSuperseded { .. } => {
                record_removed(
                    &mut report,
                    PreservationCode::DocumentMetadataSuperseded,
                    PreservationResourceKind::Metadata,
                    1,
                );
            }
            hwp_convert::document_merge::MergeLoss::GsoObjectIdRenumbered { count } => {
                record_changed(
                    &mut report,
                    PreservationCode::GsoObjectIdRenumbered,
                    PreservationResourceKind::Control,
                    *count,
                );
            }
            hwp_convert::document_merge::MergeLoss::BinDataDropped { count, .. } => {
                record_removed(
                    &mut report,
                    PreservationCode::BinaryAssetRemoved,
                    PreservationResourceKind::BinaryAsset,
                    *count,
                );
            }
            hwp_convert::document_merge::MergeLoss::SectionBorderFillRefUnresolvable {
                count,
                ..
            } => {
                record_changed(
                    &mut report,
                    PreservationCode::SectionBorderFillRefUnresolvable,
                    PreservationResourceKind::Control,
                    *count,
                );
            }
        }
    }
    report
}

/// Static recovery instructions must name the operation's real loss opt-in boundary.
fn font_type_info_acceptance_hint(context: &str) -> &'static str {
    match context {
        "convert" => {
            " 손실을 수용하려면 ahwp convert를 --strict 없이 다시 실행하거나 MCP hwp_convert에 strict: false를 지정하세요."
        }
        "merge" => {
            " 손실을 수용하려면 ahwp merge를 --strict 없이 다시 실행하거나 MCP hwp_merge에 strict: false를 지정하세요."
        }
        "edit" => {
            " 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 .hwpx 입력을 먼저 .hwp로 변환한 뒤, 변환된 파일로 ahwp edit 또는 MCP hwp_edit를 다시 실행하세요."
        }
        "fill" => {
            " 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 .hwpx 입력/템플릿을 먼저 .hwp로 변환한 뒤, 변환된 파일로 ahwp fill 또는 MCP hwp_fill을 다시 실행하세요."
        }
        "new" => {
            " 손실을 수용하려면 ahwp new로 .hwpx 결과를 먼저 생성한 뒤, ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 그 결과를 .hwp로 변환하세요."
        }
        "compose" => {
            " 손실을 수용하려면 ahwp compose로 .hwpx 결과를 먼저 생성한 뒤, ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 그 결과를 .hwp로 변환하세요."
        }
        "split" => {
            " ahwp split은 입력 형식을 유지합니다. 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 .hwpx 원본을 먼저 .hwp로 변환한 뒤, 변환된 파일로 ahwp split 또는 MCP hwp_split을 다시 실행하세요."
        }
        "corpus" => {
            " 손실을 수용하려면 corpus 매니페스트를 .hwpx 산출물로 구성해 ahwp corpus를 실행한 뒤, 검증 게이트 밖에서 ahwp convert를 --strict 없이 실행해 해당 산출물을 .hwp로 변환하세요. corpus 게이트의 손실 검사는 우회하지 마세요."
        }
        "apply_form_bindings" => {
            " 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 .hwpx 원본을 먼저 .hwp로 변환하세요. 변환으로 원본 해시가 달라지므로 변환된 파일에서 discovery와 바인딩 계획을 새로 만들고 apply_form_bindings를 다시 실행하세요."
        }
        _ => {
            " 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 .hwpx 입력을 먼저 .hwp로 변환한 뒤, 변환된 파일로 원래 작업을 다시 실행하세요."
        }
    }
}

/// Recovery for `text_wrap_unrepresentable` (rule B20, #633). It arises in either direction (an
/// HWPX TIGHT/THROUGH wrap written to .hwp, an unmeasured HWP5 wrap code written to .hwpx), so
/// the text names no direction. Contexts that can raise it:
/// - `convert` (the `write_validated` reject) and `merge`: cross-format writers.
/// - `edit` (`reject_edit_preservation_loss`) and `fill`: edit writes the other format, and
///   fill's zero-match and part fills convert to the other format.
/// - A `.hwp` whose default picture stamp `merge` or a table clone renumbered out of the
///   generated range reaches it on a later convert or edit to `.hwpx`.
/// - `new` (CLI `--from <JSON IR>`, MCP `hwp_new` with `document_json`): the JSON can carry any
///   wrap. Its own advice: TIGHT/THROUGH keep only in `.hwpx` and codes 4-7 only in `.hwp`, so
///   create that format and `convert` it without strict. A table's code outside 4-7 fits
///   neither format, so the text asks for a named wrap or a code 4-7 instead (a picture's is
///   refused before this). JSON holding both kinds has no such
///   format: setting the TIGHT/THROUGH pictures' and tables' `"text_wrap"` to `"Square"`
///   lets `.hwp` keep the codes 4-7 (with or without `common_data`), and a later non-strict `convert` reaches
///   `.hwpx`. No other command writes `.hwp` or `.hwpx` from JSON IR: `cat`, `render` and `edit`
///   load it, but `edit` cannot write from it (it needs a source `.hwp` or `.hwpx`), and
///   `convert`, `split`, `merge` and `fill` (CLI and MCP) refuse it as input. `--toc` takes
///   Markdown only. A picture with neither `extras` nor
///   `placement` never raises it: both writers ignore its raw header, as on main (see
///   `hwp5_wrap_loss` in the HWPX writer). The advice also warns that following it to `.hwp`
///   can lose an image when a picture read from `.hwp` and a synthesized one share it (#702).
///   Remove that warning when #702 is fixed.
/// - `merge` keeps the option to merge to the input's format, with a warning: merging several
///   `.hwp` inputs to `.hwp` can give a later input's picture another image (#701). Remove that
///   warning when #701 is fixed.
///
/// It cannot arise from `compose` or `corpus` (they build from a spec; the only wraps they set
/// are SQUARE, TOP_AND_BOTTOM (generated tables) or no placement, which both formats store), nor
/// from `split`, `redact`, `template` or `apply_form_bindings` (same format in and out).
fn text_wrap_recovery(context: &str) -> &'static str {
    match context {
        "convert" => {
            "\n해결: 그림이나 표의 본문 배치 방식(어울림, 자리 차지 등)을 출력 형식에 그대로 기록할 수 없습니다. 배치 방식을 보존하려면 입력과 같은 형식으로 출력하세요. 변경을 수용하려면 ahwp convert를 --strict 없이 다시 실행하거나 MCP hwp_convert에 strict: false를 지정하세요."
        }
        "new" => {
            "\n해결: 그림이나 표의 본문 배치 방식(어울림, 자리 차지 등)을 출력 형식에 그대로 기록할 수 없습니다. 배치 방식을 보존하려면 \"Tight\"/\"Through\" 그림이나 표는 .hwpx로, {\"Hwp5Code\": n}(n은 4~7) 그림이나 표는 .hwp로 출력하세요. n이 4~7이 아니면 두 형식 모두 저장할 수 없으니 \"Square\" 같은 이름 있는 배치 방식이나 4~7로 바꾸세요. 변경을 수용하려면 ahwp new(MCP hwp_new)로 그 형식을 먼저 만든 뒤 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 원하는 형식으로 변환하세요. 두 종류가 한 JSON에 함께 있으면 \"Tight\"/\"Through\" 그림이나 표의 \"text_wrap\"을 \"Square\"로 바꾸고(배치 방식이 Square로 바뀝니다) .hwp로 만든 뒤, .hwpx가 필요하면 같은 방법으로 변환하세요. 손실된 것이 그림일 때는 현재 .hwp로 만들 때 기존 그림과 새로 만드는 그림이 같은 이미지를 쓰면 기존 그림의 이미지가 빠질 수 있으니(#702), 결과에서 그림마다 이미지를 확인하세요."
        }
        "merge" => {
            "\n해결: 그림이나 표의 본문 배치 방식(어울림, 자리 차지 등)을 출력 형식에 그대로 기록할 수 없습니다. 손실되는 그림이나 표의 배치 방식을 보존하려면 그 그림이나 표가 든 입력 파일과 같은 형식으로 병합 출력하세요(다른 입력에서 손실이 생길 수 있습니다). 변경을 수용하려면 ahwp merge를 --strict 없이 다시 실행하거나 MCP hwp_merge에 strict: false를 지정하세요. 병합한 .hwp를 나중에 .hwpx로 바꿀 때도 같은 손실이 생길 수 있습니다. 손실된 것이 그림일 때는 현재 .hwp 입력 여러 개를 .hwp로 병합하면 뒤쪽 입력의 그림이 다른 이미지로 바뀔 수 있으니(#701), 병합 결과에서 그림마다 이미지를 확인하세요."
        }
        _ => {
            "\n해결: 그림이나 표의 본문 배치 방식(어울림, 자리 차지 등)을 출력 형식에 그대로 기록할 수 없습니다. 배치 방식을 보존하려면 입력과 같은 형식으로 출력하세요. 변경을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 입력(병합한 .hwp 포함)을 먼저 출력 형식으로 변환한 뒤, 변환된 파일로 원래 작업을 다시 실행하세요."
        }
    }
}

pub(crate) fn reject_loss(context: &str, report: &PreservationReport) -> anyhow::Result<()> {
    if report.is_lossless() {
        return Ok(());
    }
    let mut remedy = if report
        .events
        .iter()
        .any(|event| event.code == PreservationCode::ParagraphRangeTagUnrepresentable)
    {
        let accept_loss = match context {
            "merge" => {
                " 손실을 수용하려면 ahwp merge를 --strict 없이 다시 실행하거나 MCP hwp_merge에 strict: false를 지정하세요."
            }
            "convert" => {
                " 손실을 수용하려면 ahwp convert를 --strict 없이 다시 실행하거나 MCP hwp_convert에 strict: false를 지정하세요."
            }
            "edit" | "fill" => {
                " 손실을 수용하려면 ahwp convert를 --strict 없이 실행하거나 MCP hwp_convert에 strict: false를 지정해 먼저 .hwpx로 변환한 뒤 변환된 파일로 원래 작업을 다시 실행하세요."
            }
            _ => "",
        };
        format!(
            "\n해결: .hwp 출력 경로를 사용하거나 한글에서 구간 표시를 제거한 뒤 다시 실행하세요.{accept_loss}"
        )
    } else {
        String::new()
    };
    if report
        .events
        .iter()
        .any(|event| event.code == PreservationCode::FontTypeInfoUnrepresentable)
    {
        remedy.push_str("\n해결: 글꼴 분류 정보의 HWP5 변환 매핑이 확인되지 않았습니다. 원본 정보를 보존하려면 .hwpx 형식을 유지하세요.");
        remedy.push_str(font_type_info_acceptance_hint(context));
    }
    if report
        .events
        .iter()
        .any(|event| event.code == PreservationCode::TextWrapUnrepresentable)
    {
        remedy.push_str(text_wrap_recovery(context));
    }
    if report
        .events
        .iter()
        .any(|event| event.code == PreservationCode::LegacyContentOmitted)
    {
        remedy.push_str("\n해결: 충실하게 변환하려면 한글에서 원본을 .hwp 또는 .hwpx로 다시 저장한 뒤 그 파일을 변환하세요. 위 손실을 수용하려면 ahwp convert를 --strict 없이 다시 실행하거나 MCP hwp_convert에 strict: false를 지정하세요.");
    }
    anyhow::bail!(
        "{context}: 보존 불가 데이터 {}건을 제거하거나 변경할 수 없어 출력을 게시하지 않습니다\n{}{remedy}",
        report.events.iter().map(|event| event.count).sum::<usize>(),
        report
            .events
            .iter()
            .map(|event| format!("  - {}: {} item(s)", event.code, event.count))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

pub(crate) fn print_report(
    report: &PreservationReport,
    policy: &hwp_cli::terminal_output::OutputPolicy,
) {
    use hwp_cli::i18n::{Lang, ReportLabel};
    for event in &report.events {
        let resource = match event.resource {
            PreservationResourceKind::ContainerStream => "container_stream",
            PreservationResourceKind::ContainerStorage => "container_storage",
            PreservationResourceKind::PackageEntry => "package_entry",
            PreservationResourceKind::Control => "control",
            PreservationResourceKind::BinaryAsset => "binary_asset",
            PreservationResourceKind::Relationship => "relationship",
            PreservationResourceKind::Metadata => "metadata",
        };
        let disposition = match event.disposition {
            PreservationDisposition::Removed => "removed",
            PreservationDisposition::ChangedNonTarget => "changed_non_target",
            PreservationDisposition::Unrepresentable => "unrepresentable",
        };
        let detail = match policy.language() {
            Lang::En => format!(
                "{}: {} affected ({resource}, {disposition})",
                event.code, event.count
            ),
            Lang::Ko => format!(
                "{}: {}건 영향 ({resource}, {disposition})",
                event.code, event.count
            ),
        };
        policy.warning(ReportLabel::Preservation, &detail);
    }
}

fn inspect_hwp_container(
    source: &Path,
    output: &Path,
    removed_binary_allowance: usize,
) -> anyhow::Result<PreservationReport> {
    let mut source_container = hwp5::Hwp5Container::open(source)?;
    let mut output_container = hwp5::Hwp5Container::open(output)?;
    let source_streams = source_container
        .list_streams()
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    let output_streams = output_container
        .list_streams()
        .into_iter()
        .map(|entry| entry.path)
        .collect::<BTreeSet<_>>();
    let source_storages = source_container
        .list_storages()
        .into_iter()
        .collect::<BTreeSet<_>>();
    let output_storages = output_container
        .list_storages()
        .into_iter()
        .collect::<BTreeSet<_>>();

    let mut report = PreservationReport::new();
    let removed_streams = source_streams.difference(&output_streams);
    let (removed_binary_streams, removed_other_streams): (Vec<_>, Vec<_>) =
        removed_streams.partition(|path| path.starts_with("/BinData/"));
    record_removed(
        &mut report,
        PreservationCode::HwpContainerStreamRemoved,
        PreservationResourceKind::ContainerStream,
        removed_other_streams.len()
            + removed_binary_streams
                .len()
                .saturating_sub(removed_binary_allowance),
    );
    record_removed(
        &mut report,
        PreservationCode::HwpContainerStorageRemoved,
        PreservationResourceKind::ContainerStorage,
        source_storages.difference(&output_storages).count(),
    );

    let changed = source_streams
        .intersection(&output_streams)
        .filter(|path| is_hwp_opaque_stream(path))
        .try_fold(0usize, |count, path| {
            let source_bytes = source_container.read_stream_raw(path)?;
            let output_bytes = output_container.read_stream_raw(path)?;
            Ok::<_, hwp5::Hwp5Error>(count + usize::from(source_bytes != output_bytes))
        })?;
    record_changed(
        &mut report,
        PreservationCode::HwpOpaqueStreamChanged,
        PreservationResourceKind::ContainerStream,
        changed,
    );
    Ok(report)
}

fn inspect_hwpx_package(
    source: &Path,
    output: &Path,
    removed_binary_allowance: usize,
) -> anyhow::Result<PreservationReport> {
    let mut source_package = hwpx::HwpxPackage::open(source)?;
    let mut output_package = hwpx::HwpxPackage::open(output)?;
    let source_entries = source_package
        .entries()?
        .into_iter()
        .map(|entry| entry.name)
        .filter(|name| !name.ends_with('/'))
        .collect::<BTreeSet<_>>();
    let output_entries = output_package
        .entries()?
        .into_iter()
        .map(|entry| entry.name)
        .filter(|name| !name.ends_with('/'))
        .collect::<BTreeSet<_>>();

    let mut report = PreservationReport::new();
    let removed_entries = source_entries.difference(&output_entries);
    let (removed_binary_entries, removed_other_entries): (Vec<_>, Vec<_>) =
        removed_entries.partition(|name| name.starts_with("BinData/"));
    record_removed(
        &mut report,
        PreservationCode::HwpxPackageEntryRemoved,
        PreservationResourceKind::PackageEntry,
        removed_other_entries.len()
            + removed_binary_entries
                .len()
                .saturating_sub(removed_binary_allowance),
    );

    let changed = source_entries
        .intersection(&output_entries)
        .filter(|name| is_hwpx_opaque_entry(name))
        .try_fold(0usize, |count, name| {
            let source_bytes = source_package.read_entry(name)?;
            let output_bytes = output_package.read_entry(name)?;
            Ok::<_, hwpx::HwpxError>(count + usize::from(source_bytes != output_bytes))
        })?;
    record_changed(
        &mut report,
        PreservationCode::HwpxOpaqueEntryChanged,
        PreservationResourceKind::PackageEntry,
        changed,
    );
    Ok(report)
}

fn is_hwp_opaque_stream(path: &str) -> bool {
    path != "/FileHeader"
        && path != "/DocInfo"
        && !path.starts_with("/BodyText/")
        && !path.starts_with("/BinData/")
        && path != "/\u{5}HwpSummaryInformation"
        && path != "/PrvText"
        && path != "/PrvImage"
}

fn is_hwpx_opaque_entry(name: &str) -> bool {
    name != "mimetype"
        && name != "version.xml"
        && name != "settings.xml"
        && name != "META-INF/container.xml"
        && name != "META-INF/manifest.xml"
        && name != "Contents/header.xml"
        && name != "Contents/content.hpf"
        && !name.starts_with("Contents/section")
        && !name.starts_with("BinData/")
        && !name.starts_with("Preview/")
}

fn record_removed(
    report: &mut PreservationReport,
    code: PreservationCode,
    resource: PreservationResourceKind,
    count: usize,
) {
    if count > 0 {
        report.record(PreservationEvent::new(
            code,
            resource,
            PreservationDisposition::Removed,
            count,
        ));
    }
}

fn record_changed(
    report: &mut PreservationReport,
    code: PreservationCode,
    resource: PreservationResourceKind,
    count: usize,
) {
    if count > 0 {
        report.record(PreservationEvent::new(
            code,
            resource,
            PreservationDisposition::ChangedNonTarget,
            count,
        ));
    }
}

fn binary_multiset(document: &Document) -> BTreeMap<[u8; 32], usize> {
    let mut values = BTreeMap::new();
    for stream in &document.bin_streams {
        let digest: [u8; 32] = Sha256::digest(&stream.data).into();
        *values.entry(digest).or_default() += 1;
    }
    values
}

fn control_multiset(document: &Document) -> BTreeMap<[u8; 4], usize> {
    let mut values = BTreeMap::new();
    for paragraph in document
        .sections
        .iter()
        .flat_map(|section| section.paragraphs.iter())
    {
        collect_paragraph_controls(paragraph, &mut values, None);
    }
    values
}

fn resolved_picture_relationships(document: &Document) -> usize {
    let mut count = 0usize;
    for paragraph in document
        .sections
        .iter()
        .flat_map(|section| section.paragraphs.iter())
    {
        let mut ignored = BTreeMap::new();
        collect_paragraph_controls(paragraph, &mut ignored, Some((document, &mut count)));
    }
    count
}

fn resolved_picture_asset_multiset(document: &Document) -> BTreeMap<[u8; 32], usize> {
    fn visit(document: &Document, paragraph: &Paragraph, values: &mut BTreeMap<[u8; 32], usize>) {
        for control in &paragraph.controls {
            if let Control::Picture(picture) = control
                && let Some(bytes) = document.resolve_bin(&picture.bin_ref)
            {
                let digest: [u8; 32] = Sha256::digest(bytes).into();
                *values.entry(digest).or_default() += 1;
            }
            let mut visit_nested = |paragraph: &Paragraph| visit(document, paragraph, values);
            match control {
                Control::Table(table) => {
                    for cell in &table.cells {
                        for paragraph in &cell.paragraphs {
                            visit_nested(paragraph);
                        }
                    }
                    if let Some(caption) = &table.caption {
                        for paragraph in &caption.paragraphs {
                            visit_nested(paragraph);
                        }
                    }
                }
                Control::Picture(picture) => {
                    if let Some(caption) = &picture.caption {
                        for paragraph in &caption.paragraphs {
                            visit_nested(paragraph);
                        }
                    }
                }
                Control::Generic(generic) => {
                    for list in &generic.paragraph_lists {
                        for paragraph in &list.paragraphs {
                            visit_nested(paragraph);
                        }
                    }
                    if let Some(caption) = &generic.caption {
                        for paragraph in &caption.paragraphs {
                            visit_nested(paragraph);
                        }
                    }
                }
                Control::SectionDef(_) => {}
            }
        }
    }

    let mut values = BTreeMap::new();
    for paragraph in document
        .sections
        .iter()
        .flat_map(|section| section.paragraphs.iter())
    {
        visit(document, paragraph, &mut values);
    }
    values
}

fn collect_paragraph_controls(
    paragraph: &Paragraph,
    values: &mut BTreeMap<[u8; 4], usize>,
    mut relationships: Option<(&Document, &mut usize)>,
) {
    for control in &paragraph.controls {
        *values.entry(control.ctrl_id()).or_default() += 1;
        if let Control::Picture(picture) = control
            && let Some((document, count)) = relationships.as_mut()
            && document.resolve_bin(&picture.bin_ref).is_some()
        {
            **count += 1;
        }
        let mut visit = |nested: &Paragraph| {
            collect_paragraph_controls(
                nested,
                values,
                relationships
                    .as_mut()
                    .map(|(document, count)| (*document, &mut **count)),
            );
        };
        match control {
            Control::Table(table) => {
                for cell in &table.cells {
                    for nested in &cell.paragraphs {
                        visit(nested);
                    }
                }
                if let Some(caption) = &table.caption {
                    for nested in &caption.paragraphs {
                        visit(nested);
                    }
                }
            }
            Control::Picture(picture) => {
                if let Some(caption) = &picture.caption {
                    for nested in &caption.paragraphs {
                        visit(nested);
                    }
                }
            }
            Control::Generic(generic) => {
                for list in &generic.paragraph_lists {
                    for nested in &list.paragraphs {
                        visit(nested);
                    }
                }
                if let Some(caption) = &generic.caption {
                    for nested in &caption.paragraphs {
                        visit(nested);
                    }
                }
            }
            Control::SectionDef(_) => {}
        }
    }
}

fn metadata_values(document: &Document) -> [Option<&str>; 6] {
    [
        document.metadata.title.as_deref(),
        document.metadata.author.as_deref(),
        document.metadata.subject.as_deref(),
        document.metadata.keywords.as_deref(),
        document.metadata.description.as_deref(),
        document.metadata.last_saved_by.as_deref(),
    ]
}

fn removed_multiset_count<K: Ord>(source: BTreeMap<K, usize>, output: BTreeMap<K, usize>) -> usize {
    source
        .into_iter()
        .map(|(key, count)| count.saturating_sub(output.get(&key).copied().unwrap_or(0)))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_convert::document_merge::MergeLoss;
    use hwp_model::{BinStream, Metadata};

    #[test]
    fn document_merge_package_passthrough_loss_becomes_one_typed_event() {
        let losses = vec![MergeLoss::PackagePassthroughDropped {
            input_index: 1,
            fields: vec!["hwpx_settings_xml", "hwpx_version_xml"],
        }];
        let report = inspect_document_merge_losses(&losses);
        assert_eq!(report.events.len(), 1);
        assert_eq!(
            report.events[0].code,
            PreservationCode::DocumentPackagePassthroughDropped
        );
        assert_eq!(
            report.events[0].resource,
            PreservationResourceKind::PackageEntry
        );
        assert_eq!(
            report.events[0].disposition,
            PreservationDisposition::Removed
        );
        assert_eq!(report.events[0].count, 2);
        // Content-free: never a field name, a title or document text.
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("hwpx_settings_xml"));
    }

    #[test]
    fn document_merge_metadata_superseded_loss_becomes_one_typed_event() {
        let losses = vec![MergeLoss::MetadataSuperseded { input_index: 1 }];
        let report = inspect_document_merge_losses(&losses);
        assert_eq!(report.events.len(), 1);
        assert_eq!(
            report.events[0].code,
            PreservationCode::DocumentMetadataSuperseded
        );
        assert_eq!(
            report.events[0].resource,
            PreservationResourceKind::Metadata
        );
    }

    #[test]
    fn document_merge_gso_renumbering_becomes_one_typed_changed_event() {
        let losses = vec![MergeLoss::GsoObjectIdRenumbered { count: 3 }];
        let report = inspect_document_merge_losses(&losses);
        assert_eq!(report.events.len(), 1);
        assert_eq!(
            report.events[0].code,
            PreservationCode::GsoObjectIdRenumbered
        );
        assert_eq!(report.events[0].resource, PreservationResourceKind::Control);
        assert_eq!(
            report.events[0].disposition,
            PreservationDisposition::ChangedNonTarget
        );
        assert_eq!(report.events[0].count, 3);
    }

    #[test]
    fn document_merge_no_losses_stays_lossless() {
        assert!(inspect_document_merge_losses(&[]).is_lossless());
    }

    /// #180: an unshiftable non-numeric `borderFillIDRef` passthrough is a
    /// recorded non-target change on the section's control, not a removal.
    #[test]
    fn document_merge_unresolvable_border_fill_ref_becomes_one_typed_changed_event() {
        let losses = vec![MergeLoss::SectionBorderFillRefUnresolvable {
            input_index: 1,
            count: 2,
        }];
        let report = inspect_document_merge_losses(&losses);
        assert_eq!(report.events.len(), 1);
        assert_eq!(
            report.events[0].code,
            PreservationCode::SectionBorderFillRefUnresolvable
        );
        assert_eq!(report.events[0].resource, PreservationResourceKind::Control);
        assert_eq!(
            report.events[0].disposition,
            PreservationDisposition::ChangedNonTarget
        );
        assert_eq!(report.events[0].count, 2);
        // Content-free: the malformed attribute value never leaks.
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(serialized.contains("section_border_fill_ref_unresolvable"));
    }

    #[test]
    fn semantic_report_is_content_free_and_counts_removed_resources() {
        let source = Document {
            metadata: Metadata {
                title: Some("private title".to_string()),
                create_time: Some(123),
                ..Metadata::default()
            },
            bin_streams: vec![BinStream {
                name: "private/name.png".to_string(),
                data: b"private bytes".to_vec(),
            }],
            ..Document::default()
        };
        let output = Document::default();
        let report = inspect_conversion_semantics(&source, &output);

        assert_eq!(report.events.len(), 2);
        assert!(report.events.iter().any(|event| {
            event.code == PreservationCode::BinaryAssetRemoved
                && event.resource == PreservationResourceKind::BinaryAsset
                && event.count == 1
        }));
        assert!(report.events.iter().any(|event| {
            event.code == PreservationCode::MetadataValueRemoved
                && event.resource == PreservationResourceKind::Metadata
                && event.count == 2
        }));
        assert!(report.events.iter().all(|event| {
            !event.code.as_str().contains("private") && !event.code.as_str().contains('/')
        }));
    }

    fn wrap_recovery(context: &str) -> String {
        let mut report = PreservationReport::new();
        report.record(PreservationEvent::new(
            PreservationCode::TextWrapUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            1,
        ));
        reject_loss(context, &report).unwrap_err().to_string()
    }

    /// Rule B20 (#633): every context that can raise `text_wrap_unrepresentable` says how to
    /// keep the wrap and how to accept the change, with that context's real opt-in.
    #[test]
    fn wrap_recovery_names_each_contexts_way_out() {
        for (context, expected) in [
            (
                "convert",
                &[
                    "입력과 같은 형식",
                    "ahwp convert를 --strict 없이 다시 실행",
                    "hwp_convert에 strict: false",
                ][..],
            ),
            (
                "merge",
                &[
                    "그 그림이나 표가 든 입력 파일과 같은 형식",
                    "ahwp merge를 --strict 없이 다시 실행",
                    "hwp_merge에 strict: false",
                    "병합한 .hwp를 나중에 .hwpx로",
                    "손실된 것이 그림일 때는 현재 .hwp 입력 여러 개를 .hwp로 병합하면 뒤쪽 입력의 그림이 다른 이미지로 바뀔 수 있으니(#701), 병합 결과에서 그림마다 이미지를 확인하세요.",
                ][..],
            ),
            (
                "edit",
                &[
                    "입력과 같은 형식",
                    "ahwp convert를 --strict 없이 실행",
                    "변환된 파일로 원래 작업을 다시 실행",
                ][..],
            ),
            (
                "fill",
                &[
                    "입력과 같은 형식",
                    "ahwp convert를 --strict 없이 실행",
                    "변환된 파일로 원래 작업을 다시 실행",
                ][..],
            ),
            (
                "new",
                &[
                    "\"Tight\"/\"Through\" 그림이나 표는 .hwpx로",
                    "{\"Hwp5Code\": n}(n은 4~7) 그림이나 표는 .hwp로",
                    "hwp_convert에 strict: false",
                    "\"text_wrap\"을 \"Square\"로",
                    "손실된 것이 그림일 때는 현재 .hwp로 만들 때 기존 그림과 새로 만드는 그림이 같은 이미지를 쓰면 기존 그림의 이미지가 빠질 수 있으니(#702), 결과에서 그림마다 이미지를 확인하세요.",
                ][..],
            ),
        ] {
            let error = wrap_recovery(context);
            assert!(
                error.contains("text_wrap_unrepresentable: 1 item(s)"),
                "{error}"
            );
            for text in expected {
                assert!(
                    error.contains(text),
                    "{context} wrap recovery must name {text}: {error}"
                );
            }
            if context == "merge" || context == "new" {
                assert!(
                    !error.contains("입력과 같은 형식") && !error.contains("원래 작업을 다시"),
                    "{context} has its own advice: {error}"
                );
            }
            if context == "merge" {
                assert!(
                    !error.contains("ahwp convert"),
                    "merge names its own opt-in: {error}"
                );
            }
        }
    }

    /// A table's TIGHT/THROUGH wrap is the same code as a picture's, but the refusal must not
    /// name a floating picture: a table-only strict refusal still names 그림이나 표.
    #[test]
    fn wrap_recovery_names_tables_as_well_as_pictures() {
        let error = wrap_recovery("convert");
        assert!(
            error.contains("그림이나 표의 본문 배치 방식"),
            "table wrap loss must name tables too: {error}"
        );
        assert!(
            !error.contains("떠 있는 그림"),
            "table wrap loss must not name only floating pictures: {error}"
        );
    }

    /// A table-only strict refusal names the same workarounds as a picture one, for `new` and
    /// `merge` too: a TIGHT table keeps its wrap only in .hwpx, and a Hwp5Code table only in
    /// .hwp, so the advice must not send a table-only refusal after pictures alone.
    #[test]
    fn wrap_recovery_new_and_merge_name_tables() {
        let new = wrap_recovery("new");
        for text in [
            "\"Tight\"/\"Through\" 그림이나 표는 .hwpx로",
            "{\"Hwp5Code\": n}(n은 4~7) 그림이나 표는 .hwp로",
            "\"text_wrap\"을 \"Square\"로 바꾸고",
        ] {
            assert!(
                new.contains(text),
                "new table refusal must name {text}: {new}"
            );
        }
        let merge = wrap_recovery("merge");
        assert!(
            merge.contains("손실되는 그림이나 표의 배치 방식"),
            "merge table refusal must name tables: {merge}"
        );
        assert!(
            merge.contains("그 그림이나 표가 든 입력 파일과 같은 형식"),
            "merge table refusal must name tables: {merge}"
        );
    }

    fn assert_font_recovery(context: &str, expected: &[&str]) {
        let mut report = PreservationReport::new();
        report.record(PreservationEvent::new(
            PreservationCode::FontTypeInfoUnrepresentable,
            PreservationResourceKind::Metadata,
            PreservationDisposition::Unrepresentable,
            2,
        ));
        let error = reject_loss(context, &report).unwrap_err().to_string();
        assert!(error.contains("font_type_info_unrepresentable: 2 item(s)"));
        assert!(
            error.contains(".hwpx"),
            "the preservation alternative must remain"
        );
        for text in expected {
            assert!(
                error.contains(text),
                "{context} font loss recovery must name {text}: {error}"
            );
        }
    }

    #[test]
    fn font_recovery_convert_names_its_loss_opt_in() {
        assert_font_recovery(
            "convert",
            &[
                "ahwp convert를 --strict 없이 다시 실행",
                "MCP hwp_convert에 strict: false",
            ],
        );
    }

    #[test]
    fn font_recovery_merge_names_its_loss_opt_in() {
        assert_font_recovery(
            "merge",
            &[
                "ahwp merge를 --strict 없이 다시 실행",
                "MCP hwp_merge에 strict: false",
            ],
        );
    }

    #[test]
    fn font_recovery_edit_requires_conversion_before_retry() {
        assert_font_recovery(
            "edit",
            &[
                "ahwp convert를 --strict 없이",
                ".hwpx 입력을 먼저 .hwp로 변환",
                "변환된 파일로 ahwp edit",
                "MCP hwp_edit",
            ],
        );
    }

    #[test]
    fn font_recovery_fill_requires_conversion_before_retry() {
        assert_font_recovery(
            "fill",
            &[
                "ahwp convert를 --strict 없이",
                ".hwpx 입력/템플릿을 먼저 .hwp로 변환",
                "변환된 파일로 ahwp fill",
                "MCP hwp_fill",
            ],
        );
    }

    #[test]
    fn font_recovery_new_generates_hwpx_before_conversion() {
        assert_font_recovery(
            "new",
            &[
                "ahwp new로 .hwpx 결과를 먼저 생성",
                "ahwp convert를 --strict 없이",
                "그 결과를 .hwp로 변환",
            ],
        );
    }

    #[test]
    fn font_recovery_compose_generates_hwpx_before_conversion() {
        assert_font_recovery(
            "compose",
            &[
                "ahwp compose로 .hwpx 결과를 먼저 생성",
                "ahwp convert를 --strict 없이",
                "그 결과를 .hwp로 변환",
            ],
        );
    }

    #[test]
    fn font_recovery_split_keeps_source_format_and_converts_before_retry() {
        assert_font_recovery(
            "split",
            &[
                "ahwp split은 입력 형식을 유지",
                "ahwp convert를 --strict 없이",
                "변환된 파일로 ahwp split",
            ],
        );
    }

    #[test]
    fn font_recovery_corpus_keeps_acceptance_outside_the_gate() {
        assert_font_recovery(
            "corpus",
            &[
                "매니페스트를 .hwpx 산출물로 구성",
                "ahwp corpus",
                "검증 게이트 밖에서 ahwp convert를 --strict 없이",
                ".hwp로 변환",
            ],
        );
    }

    #[test]
    fn font_recovery_form_bindings_requires_new_discovery_and_plan() {
        assert_font_recovery(
            "apply_form_bindings",
            &[
                "ahwp convert를 --strict 없이",
                "원본 해시가 달라지므로",
                "discovery와 바인딩 계획을 새로",
                "apply_form_bindings를 다시 실행",
            ],
        );
    }

    #[test]
    fn reject_loss_uses_only_bounded_event_codes() {
        let mut report = PreservationReport::new();
        record_removed(
            &mut report,
            PreservationCode::ControlRemoved,
            PreservationResourceKind::Control,
            3,
        );
        let error = reject_loss("convert", &report).unwrap_err().to_string();
        assert!(error.contains("control_removed: 3 item(s)"));
    }

    #[test]
    fn cross_format_hwpx_extra_entries_have_no_hwp_representation() {
        let source = Document {
            hwpx_extra_entries: vec![
                (
                    "DocOptions/Layout.xml".to_string(),
                    b"private layout".to_vec(),
                ),
                ("Scripts/custom.js".to_string(), b"private script".to_vec()),
            ],
            ..Document::default()
        };

        let report = inspect_cross_format_container(&source, FileFormat::Hwpx, FileFormat::Hwp5);
        assert_eq!(report.events.len(), 1);
        assert_eq!(
            report.events[0].code,
            PreservationCode::HwpxPackageEntryRemoved
        );
        assert_eq!(
            report.events[0].resource,
            PreservationResourceKind::PackageEntry
        );
        assert_eq!(
            report.events[0].disposition,
            PreservationDisposition::Removed
        );
        assert_eq!(report.events[0].count, 2);
        // Entry 이름(구조 정보)도 공개 보고서에는 싣지 않는다 — 코드·건수만.
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("DocOptions"));
        assert!(!serialized.contains("private"));

        // 같은 포맷 쌍은 패키지 수준 same-format 검사기가 담당한다.
        assert!(
            inspect_cross_format_container(&source, FileFormat::Hwpx, FileFormat::Hwpx)
                .is_lossless()
        );
    }

    #[test]
    fn cross_format_hwp5_opaque_slots_have_no_hwpx_representation() {
        let source = Document {
            hwp5_xml_template: vec![
                ("/XMLTemplate/Schema.xml".to_string(), b"x".to_vec()),
                ("/XMLTemplate/Instance.xml".to_string(), b"y".to_vec()),
            ],
            hwp5_doc_history: vec![("/DocHistory/LastDoc.xml".to_string(), b"z".to_vec())],
            ..Document::default()
        };

        let report = inspect_cross_format_container(&source, FileFormat::Hwp5, FileFormat::Hwpx);
        assert_eq!(report.events.len(), 2);
        assert!(report.events.iter().any(|event| {
            event.code == PreservationCode::HwpContainerStreamRemoved
                && event.resource == PreservationResourceKind::ContainerStream
                && event.count == 3
        }));
        assert!(report.events.iter().any(|event| {
            event.code == PreservationCode::HwpContainerStorageRemoved
                && event.resource == PreservationResourceKind::ContainerStorage
                && event.count == 2
        }));

        assert!(
            inspect_cross_format_container(&source, FileFormat::Hwp5, FileFormat::Hwp5)
                .is_lossless()
        );
        // 슬롯이 비어 있으면 이벤트도 없다.
        assert!(
            inspect_cross_format_container(
                &Document::default(),
                FileFormat::Hwp5,
                FileFormat::Hwpx,
            )
            .is_lossless()
        );
    }
}
