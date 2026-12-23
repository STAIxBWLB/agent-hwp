//! Write an HWPX package from the IR.
//!
//! Store mimetype first without compression. Deflate the remaining entries
//! in the order found in packages saved by Hangul.

pub mod covered_rows;
pub mod header;
pub mod section;
pub(crate) mod templates;

use std::fs::File;
use std::io::Write as _;
use std::path::Path;

use hwp_model::{Document, WriteReport};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::error::Result;
use crate::package::{PackageLimits, validate_output_entries};
use section::BinCollector;

/// Standard version.xml emitted when the document supplies none.
///
/// Exposed so readback verification can normalize only the exact default
/// materialized by the writer.
pub const DEFAULT_VERSION_XML: &str = templates::VERSION_XML;

/// Standard settings.xml emitted when the document supplies none.
pub const DEFAULT_SETTINGS_XML: &str = templates::SETTINGS_XML;

#[derive(Default)]
pub struct HwpxWriteOptions {
    /// Keep linesegarray only on unchanged round trips. Hangul warns about tampering
    /// when line layout disagrees with content. Hancom recommends removing it after
    /// edits, so the default is false.
    pub preserve_linesegs: bool,
}

/// Write HWPX without line layouts so Hangul recalculates them.
pub fn write_document(doc: &Document, path: &Path) -> Result<Vec<String>> {
    write_document_with_report(doc, path).map(WriteReport::into_legacy_warnings)
}

/// Write with the supplied options.
pub fn write_document_with(
    doc: &Document,
    path: &Path,
    opts: &HwpxWriteOptions,
) -> Result<Vec<String>> {
    write_document_with_report_with(doc, path, opts).map(WriteReport::into_legacy_warnings)
}

/// Write with explicit options and package resource limits.
pub fn write_document_with_limits(
    doc: &Document,
    path: &Path,
    opts: &HwpxWriteOptions,
    limits: &PackageLimits,
) -> Result<Vec<String>> {
    write_document_with_report_with_limits(doc, path, opts, limits)
        .map(WriteReport::into_legacy_warnings)
}

/// Writes an HWPX document and returns typed preservation diagnostics.
pub fn write_document_with_report(doc: &Document, path: &Path) -> Result<WriteReport> {
    write_document_with_report_with(doc, path, &HwpxWriteOptions::default())
}

/// Writes with options and returns typed preservation diagnostics.
pub fn write_document_with_report_with(
    doc: &Document,
    path: &Path,
    opts: &HwpxWriteOptions,
) -> Result<WriteReport> {
    write_document_with_report_with_limits(doc, path, opts, &PackageLimits::default())
}

/// Writes with options and package limits, returning typed preservation diagnostics.
pub fn write_document_with_report_with_limits(
    doc: &Document,
    path: &Path,
    opts: &HwpxWriteOptions,
    limits: &PackageLimits,
) -> Result<WriteReport> {
    // Refuse a table row past the u16 cell-count limit before any output is created, so a
    // document ahwp wrote always reads back (#901).
    check_table_row_cell_counts(doc)?;

    let mut report = WriteReport::new();

    // Serialize the body first to collect BinData.
    let mut bins = BinCollector::default();
    // Seed the collector with original OPF IDs and hrefs as in patch.rs.
    // Captured objects such as hp:container retain their binaryItemIDRef,
    // so those IDs must still point to the original bytes. Once every source
    // binary is seeded, the unreferenced binary pass below has nothing to add.
    if !doc.hwpx_bin_manifest.is_empty() {
        let mut used_ids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut seeded_hrefs: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
        for (id, href) in &doc.hwpx_bin_manifest {
            let Some(stream) = doc.bin_streams.iter().find(|s| s.name == *href) else {
                continue; // No stream to seed for a manifest-only entry.
            };
            if !seeded_hrefs.insert(stream.name.as_str()) {
                continue;
            }
            let mut candidate = id.clone();
            let mut n = 2u32;
            while !used_ids.insert(candidate.clone()) {
                candidate = format!("{id}_{n}");
                n += 1;
            }
            let (_, mime) = section::sniff(&stream.data);
            bins.seed(
                candidate,
                href.clone(),
                mime.to_string(),
                stream.data.clone(),
            );
        }
    }
    // One object id state for the whole document, so fresh object ids do not repeat across
    // sections (#850).
    let mut object_ids = section::ObjectIds::default();
    // The section writer reserves its own captures. Reserve all later sections
    // once up front so the first section also avoids their IDs.
    for later in doc.sections.iter().skip(1) {
        object_ids.reserve_raw_in(later, &doc.hwpx_section_xmlns);
    }
    let sections: Vec<String> = doc
        .sections
        .iter()
        .map(|s| {
            section::write_section_with_object_ids(
                doc,
                s,
                opts.preserve_linesegs,
                &mut bins,
                &mut report,
                &mut object_ids,
            )
        })
        .collect();
    let header_xml = header::write_header(&doc.header, doc.sections.len().max(1), &mut report);

    // Preview the first 1,000 characters.
    let mut preview = doc.plain_text();
    preview.truncate(
        preview
            .char_indices()
            .nth(1000)
            .map_or(preview.len(), |(i, _)| i),
    );

    // Restore binaries the collector did not visit. For HWPX BinData entries,
    // match both name and bytes so equal bytes under another name cannot
    // erase the original entry. For streams without package names (including
    // HWP5), use the byte comparison from BinCollector. Keep original HWPX
    // paths and place other file names under BinData/, adding _2, _3 and
    // higher suffixes to avoid collisions.
    let mut written_names: std::collections::BTreeSet<String> = bins
        .items
        .iter()
        .map(|(_, href, _, _)| href.clone())
        .collect();
    let mut used_ids: std::collections::BTreeSet<String> =
        bins.items.iter().map(|(id, ..)| id.clone()).collect();
    // The content.hpf manifest and the package share (id, href, mime, bytes).
    let mut passthrough_bins: Vec<(String, String, String, &[u8])> = Vec::new();
    for stream in &doc.bin_streams {
        if stream.name.starts_with("BinData/") {
            let represented = bins
                .items
                .iter()
                .any(|(_, href, _, bytes)| *href == stream.name && *bytes == stream.data)
                || passthrough_bins
                    .iter()
                    .any(|(_, href, _, bytes)| *href == stream.name && *bytes == stream.data);
            if represented {
                continue;
            }
        } else if bins.items.iter().any(|(.., bytes)| *bytes == stream.data) {
            continue;
        }
        let (_, mime) = section::sniff(&stream.data);
        let base = if stream.name.starts_with("BinData/") {
            stream.name.clone()
        } else {
            let fname = stream.name.rsplit('/').next().unwrap_or(&stream.name);
            format!("BinData/{}", sanitize_bin_name(fname))
        };
        let (dir, stem, ext) = split_dir_stem_ext(&base);
        let mut href = base.clone();
        let mut id = stem.clone();
        let mut n = 2u32;
        while written_names.contains(&href) || used_ids.contains(&id) {
            href = format!("{dir}{stem}_{n}{ext}");
            id = format!("{stem}_{n}");
            n += 1;
        }
        written_names.insert(href.clone());
        used_ids.insert(id.clone());
        passthrough_bins.push((id, href, mime.to_string(), &stream.data));
    }

    let bin_meta: Vec<(String, String, String)> = bins
        .items
        .iter()
        .map(|(id, href, mime, _)| (id.clone(), href.clone(), mime.clone()))
        .chain(
            passthrough_bins
                .iter()
                .map(|(id, href, mime, _)| (id.clone(), href.clone(), mime.clone())),
        )
        .collect();

    let content_hpf = templates::content_hpf(
        sections.len(),
        &bin_meta,
        &doc.hwpx_opf_extra_items,
        &doc.metadata,
    );
    let version_xml = doc
        .hwpx_version_xml
        .as_deref()
        .unwrap_or(templates::VERSION_XML);
    let settings_xml = doc
        .hwpx_settings_xml
        .as_deref()
        .unwrap_or(templates::SETTINGS_XML);

    // Preserve extra package entries. Restore the three original META-INF files
    // in place and append the remaining entries in source order.
    let extra_map: std::collections::BTreeMap<&str, &[u8]> = doc
        .hwpx_extra_entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let container_rdf = extra_map
        .get("META-INF/container.rdf")
        .copied()
        .unwrap_or(templates::CONTAINER_RDF.as_bytes());
    let container_xml = extra_map
        .get("META-INF/container.xml")
        .copied()
        .unwrap_or(templates::CONTAINER_XML.as_bytes());
    let manifest_xml = extra_map
        .get("META-INF/manifest.xml")
        .copied()
        .unwrap_or(templates::MANIFEST_XML.as_bytes());
    // Entries outside the standard sequence, in source order.
    let standard_names: std::collections::BTreeSet<&str> = [
        "mimetype",
        "version.xml",
        "META-INF/container.rdf",
        "META-INF/container.xml",
        "META-INF/manifest.xml",
        "Contents/content.hpf",
        "Contents/header.xml",
        "Preview/PrvText.txt",
        "Preview/PrvImage.png",
        "settings.xml",
    ]
    .into_iter()
    .collect();
    let trailing_extras: Vec<(&str, &[u8])> = doc
        .hwpx_extra_entries
        .iter()
        .filter(|(name, _)| {
            !standard_names.contains(name.as_str())
                && !name.starts_with("Contents/section")
                && !written_names.contains(name)
        })
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();

    // Before creating the output, apply the same size and duplicate checks as the reader
    // using only the serialized XML and the collected binary data.
    let mut output_entries: Vec<(String, u64)> = vec![
        ("mimetype".to_string(), templates::MIMETYPE.len() as u64),
        ("version.xml".to_string(), version_xml.len() as u64),
        (
            "META-INF/container.rdf".to_string(),
            container_rdf.len() as u64,
        ),
        (
            "META-INF/container.xml".to_string(),
            container_xml.len() as u64,
        ),
        (
            "META-INF/manifest.xml".to_string(),
            manifest_xml.len() as u64,
        ),
        ("Contents/content.hpf".to_string(), content_hpf.len() as u64),
        ("Contents/header.xml".to_string(), header_xml.len() as u64),
    ];
    output_entries.extend(
        sections
            .iter()
            .enumerate()
            .map(|(i, xml)| (format!("Contents/section{i}.xml"), xml.len() as u64)),
    );
    output_entries.extend(
        bins.items
            .iter()
            .map(|(_, href, _, bytes)| (href.clone(), bytes.len() as u64)),
    );
    output_entries.extend(
        passthrough_bins
            .iter()
            .map(|(_, href, _, bytes)| (href.clone(), bytes.len() as u64)),
    );
    output_entries.push(("Preview/PrvText.txt".to_string(), preview.len() as u64));
    if let Some(preview_image) = &doc.hwpx_preview_image {
        output_entries.push((
            "Preview/PrvImage.png".to_string(),
            preview_image.len() as u64,
        ));
    }
    output_entries.push(("settings.xml".to_string(), settings_xml.len() as u64));
    output_entries.extend(
        trailing_extras
            .iter()
            .map(|(name, bytes)| (name.to_string(), bytes.len() as u64)),
    );
    validate_output_entries(output_entries, limits)?;

    let file = File::create(path)?;
    let mut zip = zip::ZipWriter::new(file);
    // Compose must produce identical bytes for identical input. Some zip features
    // default to the current time. Pin new entries to the DOS ZIP epoch (1980-01-01
    // 00:00:00). The patch path copies existing entries directly, preserving their
    // original timestamps independently of this writer.
    let fixed_timestamp = zip::DateTime::default();
    let stored = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(fixed_timestamp);
    let deflated = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(fixed_timestamp);

    // Store mimetype first and uncompressed.
    zip.start_file("mimetype", stored)?;
    zip.write_all(templates::MIMETYPE.as_bytes())?;

    let put = |zip: &mut zip::ZipWriter<File>, name: &str, data: &[u8]| -> Result<()> {
        zip.start_file(name, deflated)?;
        zip.write_all(data)?;
        Ok(())
    };

    // Use the original version.xml when present, otherwise the default bytes.
    put(&mut zip, "version.xml", version_xml.as_bytes())?;
    // Prefer the three original META-INF entries to their default templates.
    put(&mut zip, "META-INF/container.rdf", container_rdf)?;
    put(&mut zip, "META-INF/container.xml", container_xml)?;
    put(&mut zip, "META-INF/manifest.xml", manifest_xml)?;
    put(&mut zip, "Contents/content.hpf", content_hpf.as_bytes())?;
    put(&mut zip, "Contents/header.xml", header_xml.as_bytes())?;
    for (i, xml) in sections.iter().enumerate() {
        put(
            &mut zip,
            &format!("Contents/section{i}.xml"),
            xml.as_bytes(),
        )?;
    }
    for (_, href, _, bytes) in &bins.items {
        put(&mut zip, href, bytes)?;
    }
    // Restore unreferenced source binaries the collector did not visit.
    for (_, href, _, bytes) in &passthrough_bins {
        put(&mut zip, href, bytes)?;
    }
    put(&mut zip, "Preview/PrvText.txt", preview.as_bytes())?;
    if let Some(preview_image) = &doc.hwpx_preview_image {
        put(&mut zip, "Preview/PrvImage.png", preview_image)?;
    }
    // Use the original settings.xml when present, otherwise the default bytes.
    put(&mut zip, "settings.xml", settings_xml.as_bytes())?;
    // Pass through entries the writer does not regenerate (DocOptions, scripts,
    // and others) in their original order with their original bytes.
    for (name, bytes) in &trailing_extras {
        put(&mut zip, name, bytes)?;
    }

    zip.finish()?;
    Ok(report)
}

/// Split a package path into directory prefix, file stem and extension.
/// For example, `BinData/image1.png` yields ("BinData/", "image1", ".png").
fn split_dir_stem_ext(name: &str) -> (String, String, String) {
    let (dir, fname) = match name.rsplit_once('/') {
        Some((d, f)) => (format!("{d}/"), f),
        None => (String::new(), name),
    };
    match fname.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (dir, stem.to_string(), format!(".{ext}")),
        _ => (dir, fname.to_string(), String::new()),
    }
}

/// Refuses a table whose row holds more than u16::MAX starting cells, recursively through
/// nested tables, captions and object paragraph lists. The error names the owning body
/// paragraph (구역 N 문단 M), as [`crate::write::covered_rows::CoveredRowFormula`] does.
///
/// Cells with `row >= table.rows` are skipped, matching the reader, which counts only rows
/// inside the declared grid: a cell past the grid neither fills a `row_cell_counts` slot nor
/// refuses a write, so a table the reader accepts always writes back (#901).
///
/// Both HWPX writers run this before publishing anything: `write_document_with_report_with_limits`
/// and `patch::rewrite_document_staged`, so a document `ahwp` wrote always reads back.
///
/// The walk covers tables held in the model. A table that exists only inside a
/// verbatim `hwpx_raw_xml` capture in hand-written JSON IR is never parsed by
/// this check, so it is not counted; widening it would need a second XML
/// parser for raw captures (#901).
pub(crate) fn check_table_row_cell_counts(doc: &Document) -> Result<()> {
    use hwp_model::{Control, Paragraph, Table};
    fn check_table(table: &Table, location: &str) -> Result<()> {
        let mut counts: std::collections::HashMap<u16, u64> = std::collections::HashMap::new();
        for cell in &table.cells {
            if cell.row >= table.rows {
                continue;
            }
            let count = counts.entry(cell.row).or_default();
            *count += 1;
            if *count > u64::from(u16::MAX) {
                return Err(crate::error::HwpxError::TableRowCellCountOverflow {
                    row: cell.row,
                    count: *count,
                    location: location.to_string(),
                });
            }
        }
        if let Some(caption) = &table.caption {
            check_paragraphs(&caption.paragraphs, location)?;
        }
        for cell in &table.cells {
            check_paragraphs(&cell.paragraphs, location)?;
        }
        Ok(())
    }
    fn check_paragraphs(paragraphs: &[Paragraph], location: &str) -> Result<()> {
        for paragraph in paragraphs {
            for control in &paragraph.controls {
                match control {
                    Control::Table(table) => check_table(table, location)?,
                    Control::Picture(picture) => {
                        if let Some(caption) = &picture.caption {
                            check_paragraphs(&caption.paragraphs, location)?;
                        }
                    }
                    Control::Generic(generic) => {
                        if let Some(caption) = &generic.caption {
                            check_paragraphs(&caption.paragraphs, location)?;
                        }
                        for list in &generic.paragraph_lists {
                            check_paragraphs(&list.paragraphs, location)?;
                        }
                    }
                    Control::SectionDef(_) => {}
                }
            }
        }
        Ok(())
    }
    for (section, paragraphs) in doc.sections.iter().enumerate() {
        for (paragraph, body) in paragraphs.paragraphs.iter().enumerate() {
            check_paragraphs(
                std::slice::from_ref(body),
                &format!(" (구역 {section} 문단 {paragraph}의 표)"),
            )?;
        }
    }
    Ok(())
}

/// Sanitize a stream name without a package path (such as HWP5) for an OPC part.
fn sanitize_bin_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
