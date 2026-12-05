//! Container-level file diagnostics.
//!
//! Info can diagnose documents with an unsupported or damaged body because it does not parse
//! body records unless explicitly requested.

use std::path::Path;

use hwp_cli::terminal_output::{OutputPolicy, Role};
use hwp_model::Metadata;
use serde_json::{Value, json};

use crate::format::{FileFormat, detect};

/// Serializes metadata as an object, or `null` when empty.
fn metadata_json(meta: &Metadata) -> Value {
    if meta.is_empty() {
        return Value::Null;
    }
    json!({
        "title": meta.title,
        "author": meta.author,
        "subject": meta.subject,
        "keywords": meta.keywords,
    })
}

/// Reads summary metadata or content.hpf without parsing the body.
fn read_metadata(path: &Path, format: FileFormat) -> Metadata {
    match format {
        FileFormat::Hwp5 => hwp5::Hwp5Container::open(path)
            .ok()
            .and_then(|mut c| c.read_stream_raw("/\u{5}HwpSummaryInformation").ok())
            .map(|raw| hwp5::parse_summary(&raw))
            .unwrap_or_default(),
        FileFormat::Hwpx => hwpx::HwpxPackage::open(path)
            .ok()
            .and_then(|mut p| p.read_entry_string("Contents/content.hpf").ok())
            .map(|xml| hwpx::parse_content_meta(&xml))
            .unwrap_or_default(),
    }
}

/// Builds the container-level JSON report shared by the CLI and MCP.
pub fn info_json(path: &Path) -> anyhow::Result<Value> {
    if let Some(legacy) = crate::format::detect_legacy(path)? {
        // Read-only legacy input (GJ-2/GJ-3): no container layer, so report what the IR
        // lowering yields.
        let doc = crate::commands::cat::load_document(path)?;
        return Ok(json!({
            "file": path.display().to_string(),
            "format": doc.meta.source_format,
            "format_label": legacy.label(),
            "read_only": true,
            "version": doc.meta.source_version,
            "sections": doc.sections.len(),
            "metadata": metadata_json(&doc.metadata),
        }));
    }
    match detect(path)? {
        FileFormat::Hwp5 => {
            let container = hwp5::Hwp5Container::open(path)?;
            let header = container.file_header();
            let streams = container.list_streams();
            Ok(json!({
                "file": path.display().to_string(),
                "format": "hwp5",
                "version": header.version.to_string(),
                "attributes": header.attribute_names(),
                "compressed": header.is_compressed(),
                "encrypted": header.is_encrypted(),
                "distribution": header.is_distribution(),
                "protection": super::protection::json(&header.protection()),
                "sections": container.body_sections().len(),
                "metadata": metadata_json(&read_metadata(path, FileFormat::Hwp5)),
                "streams": streams.iter().map(|s| json!({
                    "path": s.path,
                    "size": s.size,
                })).collect::<Vec<_>>(),
            }))
        }
        FileFormat::Hwpx => {
            let mut pkg = hwpx::HwpxPackage::open(path)?;
            let version = pkg.version_info()?;
            let entries = pkg.entries()?;
            let sections = pkg.section_entries()?;
            let protection = super::protection::json(&pkg.protection()?);
            Ok(json!({
                "file": path.display().to_string(),
                "format": "hwpx",
                "version": version.iter().cloned().collect::<std::collections::BTreeMap<_, _>>(),
                "sections": sections.len(),
                "protection": protection,
                "metadata": metadata_json(&read_metadata(path, FileFormat::Hwpx)),
                "entries": entries.iter().map(|e| json!({
                    "name": e.name,
                    "size": e.size,
                    "compressed_size": e.compressed_size,
                })).collect::<Vec<_>>(),
            }))
        }
    }
}

/// Prints each nonempty metadata field.
fn print_metadata(meta: &Metadata, output: &OutputPolicy) -> anyhow::Result<()> {
    let rows = [
        ("제목", &meta.title),
        ("지은이", &meta.author),
        ("주제", &meta.subject),
        ("키워드", &meta.keywords),
    ];
    for (label, val) in rows {
        if let Some(v) = val.as_deref().filter(|v| !v.is_empty()) {
            output.report_row(Role::Key, label, format_args!(":   {v}"))?;
        }
    }
    Ok(())
}

pub fn run(
    path: &Path,
    as_json: bool,
    body_stats: bool,
    output: &OutputPolicy,
) -> anyhow::Result<()> {
    if as_json {
        let mut out = info_json(path)?;
        if body_stats {
            let (total, inline, floating) = body_table_stats(path)?;
            out["body"] = json!({
                "tables": total,
                "tables_inline": inline,
                "tables_floating": floating,
            });
        }
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    if let Some(legacy) = crate::format::detect_legacy(path)? {
        let doc = crate::commands::cat::load_document(path)?;
        output.report_row(
            Role::Key,
            "포맷:",
            format_args!("   {} (읽기 전용)", legacy.label()),
        )?;
        if !doc.meta.source_version.is_empty() {
            output.report_row(
                Role::Key,
                "버전:",
                format_args!("   {}", doc.meta.source_version),
            )?;
        }
        output.report_row(
            Role::Key,
            "구역:",
            format_args!("   {}개", doc.sections.len()),
        )?;
        print_metadata(&doc.metadata, output)?;
    } else {
        match detect(path)? {
            FileFormat::Hwp5 => info_hwp5_text(path, output)?,
            FileFormat::Hwpx => info_hwpx_text(path, output)?,
        }
    }
    if body_stats {
        let (total, inline, floating) = body_table_stats(path)?;
        output.report_row(
            Role::Key,
            "표:",
            format_args!("     {total}개 (인라인 {inline}, 부유 {floating})"),
        )?;
    }
    Ok(())
}

/// Counts the inline and floating tables only when `--body-stats` opts into parsing the body.
fn body_table_stats(path: &Path) -> anyhow::Result<(usize, usize, usize)> {
    let mut doc = crate::commands::cat::load_document(path)?;
    Ok(hwp_convert::table_placement_stats(&mut doc))
}

fn info_hwp5_text(path: &Path, output: &OutputPolicy) -> anyhow::Result<()> {
    let container = hwp5::Hwp5Container::open(path)?;
    let header = container.file_header();
    let streams = container.list_streams();

    output.report_row(Role::Header, "파일:", format_args!("   {}", path.display()))?;
    output.report_row(Role::Key, "포맷:", format_args!("   HWP 5.0 (바이너리)"))?;
    output.report_row(Role::Key, "버전:", format_args!("   {}", header.version))?;
    let attrs = header.attribute_names();
    let attrs = if attrs.is_empty() {
        "(없음)".to_owned()
    } else {
        attrs.join(", ")
    };
    output.report_row(Role::Key, "속성:", format_args!("   {attrs}"))?;
    output.report_row(
        Role::Key,
        "섹션:",
        format_args!("   {}개", container.body_sections().len()),
    )?;
    print_metadata(&read_metadata(path, FileFormat::Hwp5), output)?;
    output.section("스트림", streams.len())?;
    for s in &streams {
        output.report_entry(&s.path, s.size)?;
    }
    Ok(())
}

fn info_hwpx_text(path: &Path, output: &OutputPolicy) -> anyhow::Result<()> {
    let mut pkg = hwpx::HwpxPackage::open(path)?;
    let version = pkg.version_info()?;
    let entries = pkg.entries()?;
    let sections = pkg.section_entries()?;

    output.report_row(Role::Header, "파일:", format_args!("   {}", path.display()))?;
    output.report_row(Role::Key, "포맷:", format_args!("   HWPX (OWPML)"))?;
    if !version.is_empty() {
        let pairs: Vec<String> = version.iter().map(|(k, v)| format!("{k}={v}")).collect();
        output.report_row(Role::Key, "버전:", format_args!("   {}", pairs.join(" ")))?;
    }
    output.report_row(Role::Key, "섹션:", format_args!("   {}개", sections.len()))?;
    print_metadata(&read_metadata(path, FileFormat::Hwpx), output)?;
    output.section("엔트리", entries.len())?;
    for e in &entries {
        output.report_entry(&e.name, e.size)?;
    }
    Ok(())
}
