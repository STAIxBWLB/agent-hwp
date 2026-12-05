//! Container-level file diagnostics.
//!
//! Info can diagnose documents with an unsupported or damaged body because it does not parse
//! body records unless explicitly requested.

use std::path::Path;

use hwp_cli::i18n::{Lang, ReportLabel as Label};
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

/// Collects each nonempty metadata field for the aligned report.
fn metadata_facts(meta: &Metadata) -> impl Iterator<Item = (Label, String)> + '_ {
    [
        (Label::Title, &meta.title),
        (Label::Author, &meta.author),
        (Label::Subject, &meta.subject),
        (Label::Keywords, &meta.keywords),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        value
            .as_ref()
            .filter(|value| !value.is_empty())
            .map(|value| (label, value.clone()))
    })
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
        let read_only = match output.language() {
            Lang::En => "read-only",
            Lang::Ko => "읽기 전용",
        };
        let mut facts = vec![
            (Label::File, path.display().to_string()),
            (Label::Format, format!("{} ({read_only})", legacy.label())),
        ];
        if !doc.meta.source_version.is_empty() {
            facts.push((Label::Version, doc.meta.source_version));
        }
        facts.push((Label::Sections, doc.sections.len().to_string()));
        facts.extend(metadata_facts(&doc.metadata));
        output.report_facts(Label::Info, &facts)?;
    } else {
        match detect(path)? {
            FileFormat::Hwp5 => info_hwp5_text(path, output)?,
            FileFormat::Hwpx => info_hwpx_text(path, output)?,
        }
    }
    if body_stats {
        let (total, inline, floating) = body_table_stats(path)?;
        let stats = match output.language() {
            Lang::En => format!("{total} ({inline} inline, {floating} floating)"),
            Lang::Ko => format!("{total}개 (인라인 {inline}, 부유 {floating})"),
        };
        let label = Label::Tables.text(output.language());
        output.report_row(Role::Key, &format!("{label}:"), format_args!(" {stats}"))?;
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

    let attrs = header.attribute_names();
    let binary = match output.language() {
        Lang::En => "HWP 5.0 (binary)",
        Lang::Ko => "HWP 5.0 (바이너리)",
    };
    let mut facts = vec![
        (Label::File, path.display().to_string()),
        (Label::Format, binary.to_owned()),
        (Label::Version, header.version.to_string()),
        (
            Label::Properties,
            if attrs.is_empty() {
                "-".to_owned()
            } else {
                attrs.join(", ")
            },
        ),
        (Label::Sections, container.body_sections().len().to_string()),
    ];
    facts.extend(metadata_facts(&read_metadata(path, FileFormat::Hwp5)));
    output.report_facts(Label::Info, &facts)?;
    output.section(Label::Streams, streams.len())?;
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

    let mut facts = vec![
        (Label::File, path.display().to_string()),
        (Label::Format, "HWPX (OWPML)".to_owned()),
    ];
    if !version.is_empty() {
        let pairs: Vec<String> = version.iter().map(|(k, v)| format!("{k}={v}")).collect();
        facts.push((Label::Version, pairs.join(" ")));
    }
    facts.push((Label::Sections, sections.len().to_string()));
    facts.extend(metadata_facts(&read_metadata(path, FileFormat::Hwpx)));
    output.report_facts(Label::Info, &facts)?;
    output.section(Label::Entries, entries.len())?;
    for e in &entries {
        output.report_entry(&e.name, e.size)?;
    }
    Ok(())
}
