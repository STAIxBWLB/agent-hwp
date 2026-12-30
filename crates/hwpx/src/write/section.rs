//! [`Section`] → `Contents/sectionN.xml`.
//!
//! Run state machine: streams text while switching `<hp:run>` at char-shape
//! boundaries, and serializes tables, pictures, headers etc. at extended-control positions.
//! Unsupported controls are omitted only with a typed preservation event.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use hwp_model::{
    BinRef, Caption, CaptionDirection, CaptionSide, Cell, Control, Document, Equation,
    GenericControl, HwpChar, PageDef, Paragraph, ParagraphList, Picture, PreservationCode,
    PreservationDisposition, PreservationResourceKind, Section, SectionDef, ShapeKind, Table,
    WriteReport,
};

use crate::write::templates::{color_attr, esc};
use quick_xml::events::BytesStart;

// HWP5 range-tag record id (HWP 5.0 §4.3.5); the payload has no verified HWPX mapping.
const PARA_RANGE_TAG: u16 = 0x10 + 54;

/// How the section writer emits a Generic whose `hwpx_raw_xml` is set (rule B20, #633),
/// following its match arms in order: `Some(in_ctrl)` when the captured XML is copied as is
/// (a memo `fieldBegin` inside `<hp:ctrl>`, a chart capture, or the final pass-through arm,
/// e.g. `hp:container`), `None` when an earlier arm writes the control from the IR. The `.hwpx`
/// check in `new` uses this to know which pictures `.hwpx` output takes from the raw XML.
pub fn writes_hwpx_raw_xml(g: &hwp_model::GenericControl) -> Option<bool> {
    g.hwpx_raw_xml.as_ref()?;
    let id = &g.ctrl_id;
    if id == b"cold" || id == b"head" || id == b"foot" {
        return None;
    }
    if *id == *b"%unk" && hwp_convert::memo_raw_ids(g).is_some() {
        return Some(true);
    }
    if hwp_convert::field::is_memo_anchor(g)
        || hwp_convert::field::is_field_ctrl_id(id)
        || id == b"bokm"
        || (id == b"pgnp" && g.data.len() >= 12)
        || (id == b"pghd" && g.data.len() >= 4)
        || (id == b"nwno" && g.data.len() >= 6)
        || id == b"atno"
        || id == b"gso "
        || id == b"fn  "
        || id == b"en  "
    {
        return None;
    }
    if g.chart.is_some() {
        return Some(false);
    }
    if g.equation.is_some() {
        return None;
    }
    Some(false)
}

/// Collector for bundled binaries (images).
#[derive(Default)]
pub struct BinCollector {
    /// (item id, href, mime, bytes)
    pub items: Vec<(String, String, String, Vec<u8>)>,
}

impl BinCollector {
    /// Seed for surgical rewrites: pre-register binaries already in the source package under
    /// their original id/href. Pictures referencing seeded bytes keep their original
    /// `binaryItemIDRef`, so the reserialized section and the content.hpf manifest (raw-copied
    /// or regenerated) share the same id scheme.
    pub(crate) fn seed(&mut self, id: String, href: String, mime: String, bytes: Vec<u8>) {
        self.items.push((id, href, mime, bytes));
    }

    /// Resolve a BinRef, register it as a package item and return the item id.
    fn register(&mut self, doc: &Document, bin_ref: &BinRef) -> Option<String> {
        let bytes = doc.resolve_bin(bin_ref)?.to_vec();
        // Reuse identical bytes (seeds included)
        if let Some((id, ..)) = self.items.iter().find(|(.., b)| *b == bytes) {
            return Some(id.clone());
        }
        let (ext, mime) = sniff(&bytes);
        Some(self.allocate(ext, mime, bytes))
    }

    fn register_chart(&mut self, doc: &Document, chart: &hwp_model::Chart) -> Option<String> {
        let data = chart.data.as_deref()?;
        data.validate().ok()?;
        let bytes = crate::chart::write(data, chart.reversed_categories);
        if bytes.len() > crate::chart::MAX_PART {
            return None;
        }
        let mut n = 1;
        loop {
            let id = format!("chart{n}");
            let href = format!("Chart/{id}.xml");
            if !self
                .items
                .iter()
                .any(|(key, path, ..)| *key == id || *path == href)
                && !doc
                    .hwpx_opf_extra_items
                    .iter()
                    .any(|(key, path, _)| *key == id || *path == href)
                && !doc.hwpx_extra_entries.iter().any(|(path, _)| *path == href)
            {
                self.items
                    .push((id.clone(), href, crate::chart::MIME.to_owned(), bytes));
                return Some(id);
            }
            n += 1;
        }
    }

    /// Add an item under a fresh name whose id/href collides with no seeded or collected
    /// item, and return its id. Without seeds the order is image1, image2, … as before.
    pub(crate) fn allocate(&mut self, ext: &str, mime: &str, bytes: Vec<u8>) -> String {
        let mut n = self.items.len() + 1;
        loop {
            let id = format!("image{n}");
            let href = format!("BinData/{id}.{ext}");
            if !self
                .items
                .iter()
                .any(|(taken_id, taken_href, ..)| *taken_id == id || *taken_href == href)
            {
                self.items.push((id.clone(), href, mime.to_string(), bytes));
                return id;
            }
            n += 1;
        }
    }
}

pub(crate) fn sniff(data: &[u8]) -> (&'static str, &'static str) {
    match data {
        [0x89, b'P', b'N', b'G', ..] => ("png", "image/png"),
        [0xFF, 0xD8, ..] => ("jpg", "image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => ("gif", "image/gif"),
        [b'B', b'M', ..] => ("bmp", "image/bmp"),
        _ => ("bin", "application/octet-stream"),
    }
}

pub fn write_section(
    doc: &Document,
    section: &Section,
    preserve_linesegs: bool,
    bins: &mut BinCollector,
    warnings: &mut Vec<String>,
) -> String {
    let mut report = WriteReport::new();
    let output = write_section_with_report(doc, section, preserve_linesegs, bins, &mut report);
    warnings.extend(report.into_legacy_warnings());
    output
}

/// Serializes one section while retaining typed preservation events.
///
/// The section is written on its own: fresh object ids are unique within it only. A caller
/// writing several sections of one document uses [`write_section_with_object_ids`] so they
/// stay unique across the document (#850).
pub fn write_section_with_report(
    doc: &Document,
    section: &Section,
    preserve_linesegs: bool,
    bins: &mut BinCollector,
    report: &mut WriteReport,
) -> String {
    write_section_with_object_ids(
        doc,
        section,
        preserve_linesegs,
        bins,
        report,
        &mut ObjectIds::default(),
    )
}

/// Drawing-object ids unavailable to fresh objects: ids written in earlier sections
/// (tables, pictures, equations, shapes, charts and raw captured objects), or held in the package
/// sections a surgical rewrite leaves alone. A fresh object id skips them, so object ids stay
/// unique across the document (#850). Field and memo ids are not covered.
#[derive(Default, Debug, Clone)]
pub struct ObjectIds {
    taken: BTreeSet<u32>,
}

/// HWPX elements whose `id` is a drawing-object id: tables, pictures, equations, shapes,
/// containers, OLE objects, charts and the other `AbstractShapeObject` kinds.
const OBJECT_ELEMENTS: &[&str] = &[
    "tbl",
    "pic",
    "equation",
    "rect",
    "ellipse",
    "line",
    "polygon",
    "curve",
    "arc",
    "container",
    "ole",
    "chart",
    "connectLine",
    "textart",
    "video",
];

impl ObjectIds {
    /// Also avoid the ids of the raw captured objects (`hwpx_raw_xml`) in `section`, which are
    /// written as they are. The package writers also reserve later sections in advance.
    pub fn reserve_raw(&mut self, section: &Section) {
        self.reserve_raw_in(section, &[]);
    }

    pub(crate) fn reserve_raw_in(&mut self, section: &Section, xmlns: &[String]) {
        fn walk(paragraphs: &[Paragraph], ids: &mut ObjectIds, root: &BytesStart<'_>) {
            for para in paragraphs {
                for control in &para.controls {
                    if let Control::Generic(g) = control
                        && let Some(raw) = &g.hwpx_raw_xml
                        && writes_hwpx_raw_xml(g).is_some()
                    {
                        ids.reserve_xml_in(raw, Some(root));
                    }
                    for list in object_lists(control) {
                        walk(list, ids, root);
                    }
                }
            }
        }
        // The fragment alone cannot distinguish a paragraph alias from a vendor prefix.
        let root = BytesStart::from_content(format!("sec {}", xmlns.join(" ")), 3);
        walk(&section.paragraphs, self, &root);
    }

    /// Also avoid every object id written in `section_xml`: the `id` of each element in
    /// [`OBJECT_ELEMENTS`], raw captured objects included. A surgical rewrite passes the source
    /// XML of the sections it leaves alone.
    pub fn reserve_xml(&mut self, section_xml: &str) {
        self.reserve_xml_in(section_xml, None);
    }

    fn reserve_xml_in(&mut self, section_xml: &str, root: Option<&BytesStart<'_>>) {
        use quick_xml::{XmlVersion, events::Event, name::ResolveResult, reader::NsReader};

        let mut reader = NsReader::from_str(section_xml);
        if let Some(root) = root {
            // Reuse the declarations carried onto the emitted section.
            let _ = reader.resolver_mut().push(root);
        }
        while let Ok((namespace, event)) = reader.read_resolved_event() {
            let tag = match event {
                Event::Start(tag) | Event::Empty(tag) => tag,
                Event::Eof => break,
                _ => continue,
            };
            let paragraph = match namespace {
                ResolveResult::Bound(ns) => ns.as_ref() == crate::patch::HWPX_PARAGRAPH_NAMESPACE,
                // The writer always supplies hp on the section, outside raw captures.
                ResolveResult::Unknown(prefix) => prefix == "hp",
                ResolveResult::Unbound => false,
            };
            if !paragraph || !OBJECT_ELEMENTS.contains(&tag.local_name().as_ref()) {
                continue;
            }
            if let Ok(Some(attr)) = tag.try_get_attribute("id")
                && let Ok(value) = attr.normalized_value(XmlVersion::Implicit1_0)
                && let Ok(id) = value.trim().parse::<u32>()
            {
                self.taken.insert(id);
            }
        }
    }

    /// The object ids of every section of `doc` other than those at `rewritten`, as the model
    /// holds them (the reader keeps each HWPX object `id`).
    pub fn outside(doc: &Document, rewritten: &[usize]) -> Self {
        let mut taken = BTreeSet::new();
        for (index, section) in doc.sections.iter().enumerate() {
            if !rewritten.contains(&index) {
                collect_object_ids(&section.paragraphs, &mut taken);
            }
        }
        Self { taken }
    }
}

fn collect_object_ids(paragraphs: &[Paragraph], out: &mut BTreeSet<u32>) {
    for para in paragraphs {
        for control in &para.controls {
            out.extend(hwp_model::object_instance_id(control));
            for list in object_lists(control) {
                collect_object_ids(list, out);
            }
        }
    }
}

/// Every paragraph list the HWPX writer emits inside `control`: captions, cells, and all
/// generic lists, memo bodies included.
fn object_lists(control: &Control) -> Vec<&[Paragraph]> {
    let mut lists: Vec<&[Paragraph]> = Vec::new();
    match control {
        Control::Table(table) => {
            if let Some(caption) = &table.caption {
                lists.push(&caption.paragraphs);
            }
            lists.extend(table.cells.iter().map(|cell| cell.paragraphs.as_slice()));
        }
        Control::Picture(picture) => {
            if let Some(caption) = &picture.caption {
                lists.push(&caption.paragraphs);
            }
        }
        Control::Generic(generic) => {
            lists.extend(
                generic
                    .paragraph_lists
                    .iter()
                    .map(|l| l.paragraphs.as_slice()),
            );
            if let Some(caption) = &generic.caption {
                lists.push(&caption.paragraphs);
            }
        }
        Control::SectionDef(_) => {}
    }
    lists
}

/// [`write_section_with_report`] with the object ids held outside this section; the ids this
/// section writes are added to `objects` for the next section.
pub fn write_section_with_object_ids(
    doc: &Document,
    section: &Section,
    preserve_linesegs: bool,
    bins: &mut BinCollector,
    report: &mut WriteReport,
    objects: &mut ObjectIds,
) -> String {
    let projected = (doc.meta.source_format == "hwp5")
        .then(|| project_hwp5_memos(section))
        .flatten();
    let section = projected.as_ref().unwrap_or(section);
    let mut out = String::with_capacity(16 * 1024);
    out.push_str(
        r##"<?xml version="1.0" encoding="UTF-8" standalone="yes" ?><hs:sec xmlns:hs="http://www.hancom.co.kr/hwpml/2011/section" xmlns:hp="http://www.hancom.co.kr/hwpml/2011/paragraph" xmlns:hc="http://www.hancom.co.kr/hwpml/2011/core""##,
    );
    // Carry over the extra xmlns declarations of the source section root. If a raw-captured
    // object uses an extension prefix declared only on the root, the re-emitted XML is not
    // namespace-well-formed without it. An empty slot (hwp5-origin or synthetic) yields the old byte-identical root.
    for decl in &doc.hwpx_section_xmlns {
        out.push(' ');
        out.push_str(decl);
    }
    out.push('>');
    // Both full and surgical writes can allocate an ID before reaching a raw
    // object later in this section. Its verbatim ID cannot be reassigned.
    objects.reserve_raw_in(section, &doc.hwpx_section_xmlns);
    let mut ids = IdSeq {
        elsewhere: std::mem::take(&mut objects.taken),
        ..IdSeq::default()
    };
    // Retained memo fieldBegins keep their saved ids, so fresh ids must avoid them.
    reserve_memo_ids(&section.paragraphs, &mut ids.reserved);
    // Kept object ids too (#831).
    let counts = object_id_counts(doc);
    ids.kept = counts
        .iter()
        .filter(|&(_, &count)| count == 1)
        .map(|(&id, _)| id)
        .collect();
    ids.duplicated = counts
        .iter()
        .filter(|&(_, &count)| count > 1)
        .map(|(&id, _)| id)
        .collect();
    ids.reserved.extend(ids.kept.iter().copied());
    // A fresh object id must not give a previously unresolved cross-reference a target (#831).
    ids.reserved.extend(hwp_model::referenced_object_ids(doc));
    for (pi, para) in section.paragraphs.iter().enumerate() {
        // Inject a default secPr when the first paragraph has no section definition
        let inject = pi == 0
            && !para
                .controls
                .iter()
                .any(|c| matches!(c, Control::SectionDef(_)));
        write_paragraph(
            &mut out,
            doc,
            para,
            &mut ids,
            bins,
            inject,
            preserve_linesegs,
            report,
        );
    }
    out.push_str("</hs:sec>");
    objects.taken = ids.elsewhere;
    objects.taken.extend(ids.written);
    // Raw captured objects keep the ids of their source XML; read them from the output.
    objects.reserve_xml(&out);
    out
}

/// Join the HWP5 section's numbered memo bodies to their field anchors for HWPX synthesis.
fn project_hwp5_memos(section: &Section) -> Option<Section> {
    use hwp_model::memo::{
        MEMO_LIST_TAG, complete_hwp5_memo_body_paragraphs, decode_hwp5_memo_paragraph,
    };

    let extras = &section.paragraphs.last()?.extras;
    let mut bodies = std::collections::BTreeMap::new();
    for (index, record) in extras.iter().enumerate() {
        if record.tag != MEMO_LIST_TAG {
            continue;
        }
        let Some(number) = record
            .data
            .first_chunk::<4>()
            .copied()
            .map(u32::from_le_bytes)
        else {
            continue;
        };
        let Some(paragraphs) = complete_hwp5_memo_body_paragraphs(&extras[index + 1..])
            .filter(|paragraphs| !paragraphs.is_empty())
            .and_then(|paragraphs| {
                paragraphs
                    .iter()
                    .map(decode_hwp5_memo_paragraph)
                    .collect::<Option<Vec<_>>>()
            })
        else {
            continue;
        };
        bodies.insert(number, paragraphs);
    }
    if bodies.is_empty() {
        return None;
    }
    fn attach(
        paragraphs: &mut [Paragraph],
        bodies: &std::collections::BTreeMap<u32, Vec<Paragraph>>,
    ) {
        for paragraph in paragraphs {
            let local_controls: BTreeSet<_> = hwp_model::memo::local_field_pairs(paragraph)
                .into_iter()
                .map(|(control, _, _)| control)
                .collect();
            for (index, control) in paragraph.controls.iter_mut().enumerate() {
                if local_controls.contains(&(index as u32))
                    && let Control::Generic(generic) = control
                    && let Some(body) =
                        hwp_model::memo::memo_number(generic).and_then(|number| bodies.get(&number))
                {
                    generic.paragraph_lists = vec![hwp_model::ParagraphList {
                        header_data: Vec::new(),
                        paragraphs: body.clone(),
                    }];
                    continue;
                }
                for list in hwp_model::memo::nested_paragraph_lists_mut(control) {
                    attach(list, bodies);
                }
            }
        }
    }
    let mut projected = section.clone();
    attach(&mut projected.paragraphs, &bodies);
    Some(projected)
}

#[derive(Default)]
struct IdSeq {
    next: u32,
    /// IDs already taken by verbatim memo fieldBegins, kept object IDs and source references;
    /// `next` never returns one.
    reserved: std::collections::BTreeSet<u32>,
    /// Object ids written as they are (held by one object, see [`object_id_counts`]), so a
    /// cross-reference keeps pointing at its object (#831).
    kept: std::collections::BTreeSet<u32>,
    /// Object ids that several objects of the document share; none of them is kept.
    duplicated: std::collections::BTreeSet<u32>,
    /// Object IDs held by raw captures or other sections. A fresh object ID skips them.
    elsewhere: std::collections::BTreeSet<u32>,
    /// Object ids this section writes.
    written: std::collections::BTreeSet<u32>,
    /// Footnote/endnote numbers (per kind, starting at 1, used for footNote@number and autoNum@num).
    footnote: u32,
    endnote: u32,
}

impl IdSeq {
    /// The `id` of a table, picture or equation: its stored instance id when that id is kept,
    /// otherwise a fresh one.
    fn object(&mut self, instance_id: Option<u32>) -> u32 {
        let id = match instance_id {
            Some(id) if self.kept.contains(&id) => id,
            _ => loop {
                let id = self.next();
                if !self.elsewhere.contains(&id) {
                    break id;
                }
            },
        };
        self.written.insert(id);
        id
    }

    fn next(&mut self) -> u32 {
        loop {
            self.next += 1;
            if !self.reserved.contains(&self.next) {
                return self.next;
            }
        }
    }
}

/// One open field in [`write_paragraph`]: what its FIELD_END must emit.
enum OpenField {
    /// A fieldBegin written with a fresh id.
    Fresh(u32),
    /// A fieldBegin closed with an explicit (id, fieldid): a verbatim memo with its saved ids,
    /// or a cross-reference with Hancom's constant fieldid.
    Memo(String, String),
    /// A dropped memo: its FIELD_END is dropped too.
    Dropped,
}

/// Collects the numeric ids of retained memo fieldBegins anywhere in `paragraphs` (cells,
/// captions and other nested lists included), so fresh ids cannot collide with them.
fn reserve_memo_ids(paragraphs: &[Paragraph], reserved: &mut std::collections::BTreeSet<u32>) {
    for para in paragraphs {
        for control in &para.controls {
            if let Control::Generic(g) = control
                && let Some((id, fieldid)) = hwp_convert::memo_raw_ids(g)
            {
                reserved.extend([id, fieldid].iter().filter_map(|v| v.parse::<u32>().ok()));
            }
            for list in hwp_model::memo::nested_paragraph_lists(control) {
                reserve_memo_ids(list, reserved);
            }
        }
    }
}

/// How many tables, pictures and equations of the document hold each object instance id, across
/// all sections and every list the writer emits (memo bodies included). An id held once is
/// written as the HWPX object `id`; an id held more than once is not kept, and those objects get
/// fresh ids. A fresh id is unique in the document only when every section is written with one
/// [`ObjectIds`] (#850).
fn object_id_counts(doc: &Document) -> std::collections::BTreeMap<u32, u32> {
    fn walk(paragraphs: &[Paragraph], counts: &mut std::collections::BTreeMap<u32, u32>) {
        for para in paragraphs {
            for control in &para.controls {
                if let Some(id) = hwp_model::object_instance_id(control) {
                    *counts.entry(id).or_default() += 1;
                }
                for list in object_lists(control) {
                    walk(list, counts);
                }
            }
        }
    }
    let mut counts = std::collections::BTreeMap::new();
    for section in &doc.sections {
        walk(&section.paragraphs, &mut counts);
    }
    counts
}

/// The `fieldid` every Hancom-saved cross-reference fieldBegin carries: `0x25787266`, the
/// little-endian bytes of `frx%` (#831).
const CROSSREF_FIELD_ID: u32 = 0x2578_7266;

/// The `fieldid` every Hancom-saved memo fieldBegin carries: `0x25256d65`, the little-endian
/// bytes of `em%%`, identical in all four fixtures.
const MEMO_FIELD_ID: &str = "623209829";

/// Emits one op-created memo as `<hp:ctrl><hp:fieldBegin type="MEMO">` with the seven parameters
/// a Hancom-saved memo carries and an inline `hp:subList` body (07 L2). The caller has already
/// pushed the matching [`OpenField::Memo`] so the FIELD_END echoes these ids.
#[allow(clippy::too_many_arguments)]
fn write_synthesized_memo(
    out: &mut String,
    doc: &Document,
    generic: &hwp_model::GenericControl,
    id: u32,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let Some((memo, command)) = hwp_model::memo::memo_anchor_command(generic) else {
        return;
    };
    let created = memo.filetime.unwrap_or_else(hwp_model::memo::filetime_now);
    let _ = write!(
        out,
        r##"<hp:ctrl><hp:fieldBegin id="{id}" type="MEMO" name="" editable="1" dirty="1" zorder="{}" fieldid="{MEMO_FIELD_ID}" metaTag=""><hp:parameters cnt="7" name=""><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">{}</hp:stringParam><hp:stringParam name="ID">memo{}</hp:stringParam><hp:integerParam name="Number">{}</hp:integerParam><hp:stringParam name="Author">{}</hp:stringParam><hp:stringParam name="MemoShapeIDRef">65535</hp:stringParam><hp:stringParam name="CreateDateTime">{}</hp:stringParam></hp:parameters><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
        memo.number,
        esc(&command),
        memo.number,
        memo.number,
        esc(&memo.author),
        hwp_model::memo::filetime_to_rfc3339(created),
    );
    for list in &generic.paragraph_lists {
        for paragraph in &list.paragraphs {
            write_paragraph(
                out,
                doc,
                paragraph,
                ids,
                bins,
                false,
                preserve_linesegs,
                report,
            );
        }
    }
    out.push_str("</hp:subList></hp:fieldBegin></hp:ctrl>");
}

/// Maximum drawing shapes emitted in one run. Hangul renders only the first ~21 shapes per
/// run and drops the rest (hardware-confirmed), so split the run past this number with margin.
const SHAPE_RUN_LIMIT: usize = 12;

/// Count top-level drawing shape elements in an emitted XML fragment. `<hp:line ` has a trailing
/// space to tell it from `<hp:lineShape`, `<hp:lineseg`, `<hp:lineBreak` (shape elements always have attributes).
/// Equations count too, being objects. Whether Hangul's per-run limit includes them is unconfirmed,
/// but overcounting only splits runs earlier while undercounting loses objects, so take the safe side.
fn count_shape_tags(s: &str) -> usize {
    const OPENS: [&str; 9] = [
        "<hp:rect ",
        "<hp:ellipse ",
        "<hp:line ",
        "<hp:arc ",
        "<hp:polygon ",
        "<hp:curve ",
        "<hp:pic ",
        "<hp:connectLine ",
        "<hp:equation ",
    ];
    OPENS.iter().map(|t| s.matches(t).count()).sum()
}

/// Serialize one paragraph. With `inject_secpr`, put a default section definition in the first run.
#[allow(clippy::too_many_arguments)]
fn write_paragraph(
    out: &mut String,
    doc: &Document,
    para: &Paragraph,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    inject_secpr: bool,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    // Count opaque records, not decoded ranges: no genuine HWPX mapping is established.
    let range_tags = para
        .extras
        .iter()
        .filter(|record| record.tag == PARA_RANGE_TAG)
        .count();
    if range_tags > 0 {
        report.loss(
            PreservationCode::ParagraphRangeTagUnrepresentable,
            PreservationResourceKind::Metadata,
            PreservationDisposition::Unrepresentable,
            range_tags,
        );
    }
    let _ = write!(
        out,
        r##"<hp:p id="{}" paraPrIDRef="{}" styleIDRef="{}" pageBreak="{}" columnBreak="{}" merged="0">"##,
        ids.next(),
        para.para_shape.0,
        para.style.0,
        u8::from(para.header.break_type & 0x04 != 0),
        u8::from(para.header.break_type & 0x08 != 0),
    );

    let first_shape = para.char_shape_runs.first().map_or(0, |(_, id)| id.0);
    let mut run_open = false;
    let mut cur_shape = first_shape;
    let mut text_buf = String::new();
    let mut wchar_pos = 0u32;
    let mut emitted_any_run = false;
    let local_hwp5_fields = std::cell::OnceCell::<BTreeSet<u32>>::new();
    // Open fields, innermost last. Each FIELD_START pushes one entry and each FIELD_END pops
    // it, so a field nested in another (a hyperlink inside a memo) closes with its own ids.
    let mut open_fields: Vec<OpenField> = Vec::new();
    // Drawing shapes emitted in the current run. Hangul draws only the first ~21 per run and drops
    // the rest (annual p.6 ring not rendered, hardware-confirmed: 35 shapes/run, ellipses after the 22nd lost).
    // Force a run split before the limit so every shape renders.
    let mut run_shapes = 0usize;
    // For InlineCtrl(9), compose takes the type and leader from the measured payload.
    // Imported or unmeasured tabs fall back to the paragraph tab definition by ordinal.
    // Queue the XML and put a tab sentinel in the text buffer. flush_text replaces it
    // inside <hp:t> because Hangul treats a sibling <hp:tab> as zero width (D3).
    let mut pending_tabs: Vec<String> = Vec::new();
    let mut tab_ordinal = 0usize;

    macro_rules! open_run {
        ($shape:expr) => {
            if !run_open || cur_shape != $shape {
                if run_open {
                    flush_text(out, &mut text_buf, &mut pending_tabs);
                    out.push_str("</hp:run>");
                }
                let _ = write!(out, r##"<hp:run charPrIDRef="{}">"##, $shape);
                run_open = true;
                emitted_any_run = true;
                cur_shape = $shape;
                run_shapes = 0;
            }
        };
    }

    // Call before emitting a shape: if the current run hit the shape limit, open a new run with the same char_shape.
    macro_rules! shape_break {
        () => {
            if run_open && run_shapes >= SHAPE_RUN_LIMIT {
                out.push_str("</hp:run>");
                let _ = write!(out, r##"<hp:run charPrIDRef="{}">"##, cur_shape);
                run_shapes = 0;
            }
        };
    }

    if inject_secpr {
        open_run!(first_shape);
        write_default_sec_pr(out, None);
        write_col_ctrl(out, None);
    }

    for ch in &para.chars {
        match ch {
            HwpChar::Text(c) => {
                let shape = shape_id_at(para, wchar_pos);
                open_run!(shape);
                text_buf.push(*c);
            }
            HwpChar::CharCtrl(code) => match *code {
                // Forced line break: genuine Hangul puts <hp:lineBreak/> **inside** <hp:t>
                // (`<hp:t>before<hp:lineBreak/>after</hp:t>`). Outside t, Hangul does not treat it as a line
                // break (hardware-confirmed). Push a '\n' sentinel into the buffer and flush_text turns it
                // into <hp:lineBreak/> inside <hp:t> (normal text has no '\n').
                10 => {
                    open_run!(cur_shape);
                    text_buf.push('\n');
                }
                24 => {
                    open_run!(cur_shape);
                    text_buf.push('-');
                }
                30 => {
                    open_run!(cur_shape);
                    text_buf.push(' ');
                }
                31 => {
                    open_run!(cur_shape);
                    text_buf.push(' ');
                }
                _ => {}
            },
            HwpChar::InlineCtrl { code, payload } => match *code {
                9 => {
                    // Queue the resolved XML for flush_text to emit inside <hp:t>.
                    open_run!(cur_shape);
                    pending_tabs.push(tab_xml(doc, para, tab_ordinal, payload));
                    tab_ordinal += 1;
                    text_buf.push('\t');
                }
                4 => {
                    // FIELD_END, linked to the preceding fieldBegin via beginIDRef.
                    match open_fields.pop() {
                        Some(OpenField::Dropped) | None => {}
                        Some(OpenField::Memo(id, fieldid)) => {
                            open_run!(cur_shape);
                            flush_text(out, &mut text_buf, &mut pending_tabs);
                            let _ = write!(
                                out,
                                r##"<hp:ctrl><hp:fieldEnd beginIDRef="{}" fieldid="{}"/></hp:ctrl>"##,
                                esc(&id),
                                esc(&fieldid),
                            );
                        }
                        Some(OpenField::Fresh(fid)) => {
                            open_run!(cur_shape);
                            flush_text(out, &mut text_buf, &mut pending_tabs);
                            let _ = write!(
                                out,
                                r##"<hp:ctrl><hp:fieldEnd beginIDRef="{fid}" fieldid="{fid}"/></hp:ctrl>"##,
                            );
                        }
                    }
                }
                _ => {}
            },
            HwpChar::ExtCtrl { ctrl_index, .. } => {
                let Some(control) = ctrl_index.and_then(|i| para.controls.get(i as usize)) else {
                    wchar_pos += ch.wchar_width();
                    continue;
                };
                match control {
                    Control::SectionDef(def) => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        write_default_sec_pr(out, Some(def));
                    }
                    Control::Generic(g) if g.ctrl_id == *b"cold" => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        write_col_ctrl(out, g.column_def.as_ref());
                    }
                    Control::Generic(g) if g.ctrl_id == *b"head" || g.ctrl_id == *b"foot" => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        write_header_footer(out, doc, g, ids, bins, preserve_linesegs, report);
                    }
                    Control::Table(table) => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        write_table(out, doc, table, ids, bins, preserve_linesegs, report);
                    }
                    Control::Picture(pic) => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let before = out.len();
                        write_picture(out, doc, pic, ids, bins, report);
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(g)
                        if g.ctrl_id == *b"%unk" && hwp_convert::memo_raw_ids(g).is_some() =>
                    {
                        // Memo anchor read from HWPX: re-emit its fieldBegin (with the inline
                        // subList body) verbatim; the matching FIELD_END echoes its ids.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let (id, fieldid) = hwp_convert::memo_raw_ids(g).expect("guard");
                        open_fields.push(OpenField::Memo(id, fieldid));
                        let _ = write!(
                            out,
                            "<hp:ctrl>{}</hp:ctrl>",
                            g.hwpx_raw_xml.as_deref().expect("memo_raw_ids guard")
                        );
                    }
                    Control::Generic(g)
                        if matches!(doc.meta.source_format.as_str(), "hwp5" | "hwpx")
                            && g.raw_children.is_empty()
                            && g.hwpx_raw_xml.is_none()
                            && hwp_convert::field::is_memo_anchor(g)
                            && !g.paragraph_lists.is_empty()
                            && (doc.meta.source_format != "hwp5"
                                || ctrl_index.is_some_and(|index| {
                                    local_hwp5_fields
                                        .get_or_init(|| {
                                            hwp_model::memo::local_field_pairs(para)
                                                .into_iter()
                                                .map(|(control, _, _)| control)
                                                .collect()
                                        })
                                        .contains(&index)
                                })) =>
                    {
                        // A projected or op-created memo: emit the measured fieldBegin with
                        // its seven parameters and an inline subList body, the same shape a
                        // Hancom-saved memo carries (07 L2). The FIELD_END echoes these ids.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let fid = ids.next();
                        open_fields
                            .push(OpenField::Memo(fid.to_string(), MEMO_FIELD_ID.to_string()));
                        write_synthesized_memo(
                            out,
                            doc,
                            g,
                            fid,
                            ids,
                            bins,
                            preserve_linesegs,
                            report,
                        );
                    }
                    Control::Generic(g) if hwp_convert::field::is_memo_anchor(g) => {
                        // An unprojectable or missing body cannot produce a valid memo field.
                        // Keep the anchor text and drop the field pair. The
                        // conversion's semantic check reports the dropped control as
                        // control_removed.
                        open_fields.push(OpenField::Dropped);
                    }
                    Control::Generic(g)
                        if g.ctrl_id == *b"%xrf"
                            && hwp_convert::field::field_meta(control)
                                .1
                                .as_deref()
                                .and_then(hwp_convert::field::CrossRef::parse)
                                .is_some_and(|r| {
                                    r.owpml_ref_type().is_some() && r.owpml_content_type().is_some()
                                }) =>
                    {
                        // A cross-reference to a table, picture or equation: the attributes and
                        // the eight parameters Hancom writes, in its order and spelling
                        // (`Fiexde` is Hancom's), #831.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let (name, command) = hwp_convert::field::field_meta(control);
                        let command = command.expect("guard");
                        let reference =
                            hwp_convert::field::CrossRef::parse(&command).expect("guard");
                        if ids.duplicated.contains(&reference.object_id) {
                            // Several objects held the target id, so none keeps it (#850).
                            report.warning(format!(
                                "상호참조 대상 개체 {}를 하나로 정할 수 없어 참조를 그대로 기록했습니다. 한글에서 상호참조를 확인하세요",
                                reference.object_id
                            ));
                        } else if !ids.kept.contains(&reference.object_id) {
                            // Written unchanged: no object holds the target id, so Hancom may
                            // not find it (#831).
                            report.warning(format!(
                                "상호참조 대상 개체 {}를 찾을 수 없어 참조를 그대로 기록했습니다. 한글에서 상호참조를 확인하세요",
                                reference.object_id
                            ));
                        }
                        let fid = ids.next();
                        // Hancom closes a cross-reference with the same constant fieldid.
                        open_fields.push(OpenField::Memo(
                            fid.to_string(),
                            CROSSREF_FIELD_ID.to_string(),
                        ));
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:fieldBegin id="{fid}" type="CROSSREF" name="{}" editable="0" dirty="0" zorder="-1" fieldid="{CROSSREF_FIELD_ID}" metaTag=""><hp:parameters cnt="8" name=""><hp:booleanParam name="Fiexde">1</hp:booleanParam><hp:integerParam name="Prop">0</hp:integerParam><hp:stringParam name="Command">{}</hp:stringParam><hp:stringParam name="RefPath">?#{};</hp:stringParam><hp:stringParam name="RefType">{}</hp:stringParam><hp:stringParam name="RefContentType">{}</hp:stringParam><hp:booleanParam name="RefHyperLink">{}</hp:booleanParam><hp:stringParam name="RefOpenType">HWPHYPERLINK_JUMP_CURRENTTAB</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl>"##,
                            esc(name.as_deref().unwrap_or("")),
                            esc(&command),
                            reference.object_id,
                            reference.owpml_ref_type().expect("guard"),
                            reference.owpml_content_type().expect("guard"),
                            reference.hyperlink,
                        );
                    }
                    Control::Generic(g) if hwp_convert::field::is_field_ctrl_id(&g.ctrl_id) => {
                        // Field (click-here, formula, hyperlink etc.): emit fieldBegin. The value text follows as
                        // <hp:t> from the next Text, and FIELD_END (InlineCtrl 4) closes it as fieldEnd.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let (name, command) = hwp_convert::field::field_meta(control);
                        let fid = ids.next();
                        open_fields.push(OpenField::Fresh(fid));
                        let ty = hwp_convert::field::owpml_field_type(&g.ctrl_id);
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:fieldBegin id="{fid}" type="{ty}" name="{}" editable="1" dirty="0" zorder="-1" fieldid="{fid}" metaTag="""##,
                            esc(name.as_deref().unwrap_or("")),
                        );
                        if let Some(cmd) = &command {
                            let _ = write!(
                                out,
                                r##"><hp:parameters cnt="1" name=""><hp:stringParam name="Command">{}</hp:stringParam></hp:parameters></hp:fieldBegin></hp:ctrl>"##,
                                esc(cmd),
                            );
                        } else {
                            out.push_str("/></hp:ctrl>");
                        }
                    }
                    Control::Generic(g) if g.ctrl_id == *b"bokm" => {
                        // Bookmark (point marker): <hp:bookmark name="…"/>. Unlike fields, no END.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let name =
                            hwp_convert::bookmark::bookmark_name(control).unwrap_or_default();
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:bookmark name="{}"/></hp:ctrl>"##,
                            esc(&name)
                        );
                    }
                    Control::Generic(g) if g.ctrl_id == *b"pgnp" && g.data.len() >= 12 => {
                        // Page number position: inverse of reader build_pgnp (12B: props[format|pos<<8] +
                        // 6B zero + side_char u16). Ground truth: Hangul-exported <hp:pageNum>.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let props =
                            u32::from_le_bytes([g.data[0], g.data[1], g.data[2], g.data[3]]);
                        let side = u16::from_le_bytes([g.data[10], g.data[11]]);
                        let side_s = char::from_u32(u32::from(side))
                            .filter(|c| *c != '\0')
                            .map(String::from)
                            .unwrap_or_default();
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:pageNum pos="{}" formatType="DIGIT" sideChar="{}"/></hp:ctrl>"##,
                            page_num_pos_name(((props >> 8) & 0xFF) as u8),
                            esc(&side_s),
                        );
                    }
                    Control::Generic(g) if g.ctrl_id == *b"pghd" && g.data.len() >= 4 => {
                        // Page hiding: inverse of reader build_pghd (4B bitmap).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let mask = u32::from_le_bytes([g.data[0], g.data[1], g.data[2], g.data[3]]);
                        let b = |bit: u32| u8::from(mask & (1 << bit) != 0);
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:pageHiding hideHeader="{}" hideFooter="{}" hideMasterPage="{}" hideBorder="{}" hideFill="{}" hidePageNum="{}"/></hp:ctrl>"##,
                            b(0),
                            b(1),
                            b(2),
                            b(3),
                            b(4),
                            b(5),
                        );
                    }
                    Control::Generic(g) if g.ctrl_id == *b"nwno" && g.data.len() >= 6 => {
                        // New number assignment: inverse of reader build_nwno (kind u32 + num u16).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        let num = u16::from_le_bytes([g.data[4], g.data[5]]);
                        let _ = write!(
                            out,
                            r##"<hp:ctrl><hp:newNum num="{num}" numType="PAGE"/></hp:ctrl>"##,
                        );
                    }
                    Control::Generic(g) if g.ctrl_id == *b"atno" => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        out.push_str(&auto_num_xml(&g.data));
                    }
                    Control::Generic(g)
                        if !g.gso_shapes.is_empty()
                            && g.hwpx_raw_xml.is_none()
                            && g.container_box.is_none() =>
                    {
                        // hwpx-origin structured shapes (rect/ellipse/line/…): reserialize ShapeGeom.
                        // Objects with a raw capture (hp:container parses child shapes into gso_shapes but
                        // reserializes from the raw source) are handled by the pass-through arm below.
                        // A container whose raw source was cleared (invalidated by an edit helper) has child
                        // coordinates relative to the container, so synthesizing would misplace them. Stay fail-closed
                        // (it falls to the OpaqueControlUnrepresentable typed loss below).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let before = out.len();
                        write_ir_shapes(out, doc, g, ids, bins, preserve_linesegs, report);
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(g)
                        if g.hwpx_raw_xml.is_none()
                            && g.container_box
                                .as_ref()
                                .is_some_and(|c| c.authored && c.skipped_objects == 0) =>
                    {
                        // A group built from the model (#879).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let before = out.len();
                        write_group(out, doc, g, ids, bins, preserve_linesegs, report);
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(g) if g.ctrl_id == *b"gso " => {
                        // hwp5-origin gso: emit both text boxes (rect+drawText, preserving text/fields/bookmarks)
                        // and decorative shapes (SHAPE_COMPONENT to shape elements).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let before = out.len();
                        write_gso(out, doc, g, ids, bins, preserve_linesegs, report);
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(g) if g.ctrl_id == *b"fn  " || g.ctrl_id == *b"en  " => {
                        // Footnote/endnote: <hp:footNote>/<hp:endNote> + body subList. The reader ignores
                        // attributes and only collects subList paragraphs, so emit standard attributes.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        write_foot_end_note(out, doc, g, ids, bins, preserve_linesegs, report);
                    }
                    Control::Generic(g) if g.chart.is_some() => {
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let chart = g.chart.as_deref().expect("checked chart");
                        if let Some(raw) = &g.hwpx_raw_xml {
                            out.push_str(raw);
                        } else if let Some(key) = bins.register_chart(doc, chart) {
                            out.push_str(&chart_wrapper(
                                chart,
                                &format!("Chart/{key}.xml"),
                                ids.object(None),
                            ));
                        } else {
                            report.loss(
                                PreservationCode::OpaqueControlUnrepresentable,
                                PreservationResourceKind::Control,
                                PreservationDisposition::Unrepresentable,
                                1,
                            );
                        }
                    }
                    Control::Generic(g) if g.equation.is_some() => {
                        // Equation: a run-level object, not hp:ctrl (inverse of reader parse_equation).
                        // Both hwpx origin (hp:script) and hwp5 origin (EQEDIT script, parse_eqed)
                        // fill IR Equation, so they share this emission path.
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let eq = g.equation.as_ref().expect("is_some 가드");
                        let before = out.len();
                        write_equation(out, doc, g, eq, ids, bins, report);
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(g) if g.hwpx_raw_xml.is_some() => {
                        // Raw pass-through of hwpx run-level objects (hp:container etc.):
                        // emit the XML the reader captured as-is, with no semantic interpretation.
                        // Count shapes for bookkeeping like the picture arm (the raw source may nest
                        // object elements such as hp:pic).
                        open_run!(cur_shape);
                        flush_text(out, &mut text_buf, &mut pending_tabs);
                        shape_break!();
                        let before = out.len();
                        out.push_str(g.hwpx_raw_xml.as_deref().expect("is_some 가드"));
                        run_shapes += count_shape_tags(&out[before..]);
                    }
                    Control::Generic(_) => {
                        report.loss(
                            PreservationCode::OpaqueControlUnrepresentable,
                            PreservationResourceKind::Control,
                            PreservationDisposition::Unrepresentable,
                            1,
                        );
                    }
                }
            }
        }
        wchar_pos += ch.wchar_width();
    }

    if run_open {
        flush_text(out, &mut text_buf, &mut pending_tabs);
        out.push_str("</hp:run>");
    }
    // Preserve line layout info (unmodified round trip only. Default strips it and Hangul recomputes)
    if preserve_linesegs && !para.line_segs.is_empty() {
        out.push_str("<hp:linesegarray>");
        for seg in &para.line_segs {
            let _ = write!(
                out,
                r##"<hp:lineseg textpos="{}" vertpos="{}" vertsize="{}" textheight="{}" baseline="{}" spacing="{}" horzpos="{}" horzsize="{}" flags="{}"/>"##,
                seg.text_start,
                seg.v_pos,
                seg.line_height,
                seg.text_height,
                seg.baseline_gap,
                seg.line_spacing,
                seg.col_start,
                seg.seg_width,
                seg.flags,
            );
        }
        out.push_str("</hp:linesegarray>");
    }
    if !emitted_any_run {
        // Even an empty paragraph needs one run (reference sample pattern)
        let _ = write!(
            out,
            r##"<hp:run charPrIDRef="{first_shape}"><hp:t/></hp:run>"##
        );
    }
    out.push_str("</hp:p>");
}

/// Hangul writes LEFT, RIGHT, CENTER and DECIMAL as inline types 1 through 4 (#896).
fn tab_type_attr(kind: u8) -> u8 {
    kind.saturating_add(1)
}

/// The inline leader is the native fill byte. Unknown fills still use DASH (#896).
pub(super) fn tab_leader_attr(fill: u8) -> u8 {
    match fill {
        0..=11 => fill,
        _ => 3,
    }
}

/// HWPX placeholder in HWPUNIT. Hangul lays out tabs on opening the
/// cacheless HWPX probes. Cached HWPX was not measured (#902).
const DEFAULT_TAB_WIDTH: i32 = 4000;

/// `<hp:tab .../>` XML for the paragraph's `ordinal`th (0-based) tab.
///
/// Compose fills the #902 payload with the reached stop's one-based type
/// and leader. Imported controls can describe an earlier layout, so retain
/// the ordinal rule for those. Without a measurement, use the definition item
/// or the default left tab. Keep the cacheless HWPX width and attribute order.
fn tab_xml(doc: &Document, para: &Paragraph, ordinal: usize, payload: &[u8]) -> String {
    let definition = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map(|ps| ps.tab_def_id)
        .and_then(|id| doc.header.tab_stops.get(id as usize));
    let Some(definition) = definition.filter(|def| !def.items.is_empty()) else {
        return DEFAULT_TAB_XML.to_owned();
    };
    let (kind, fill) = match (doc.meta.source_format.as_str(), payload) {
        (
            "document-spec-v1" | "document-spec-v2",
            [_, _, _, _, fill, wire @ 1..=4, 32, 0, 32, 0, 32, 0],
        ) => (wire - 1, *fill),
        _ => definition
            .items
            .get(ordinal)
            .map_or((0, 0), |it| (it.kind, it.fill)),
    };
    format!(
        r##"<hp:tab width="{}" leader="{}" type="{}"/>"##,
        DEFAULT_TAB_WIDTH,
        tab_leader_attr(fill),
        tab_type_attr(kind),
    )
}

/// Default inline tab XML (fallback when the pending queue has no match, e.g. raw 0x09 from formerly corrupted IR).
const DEFAULT_TAB_XML: &str = r##"<hp:tab width="4000" leader="0" type="1"/>"##;

fn flush_text(out: &mut String, buf: &mut String, pending_tabs: &mut Vec<String>) {
    if buf.is_empty() {
        return;
    }
    // On the normal path buf holds text + '\n' (forced line break sentinel) + '\t' (tab sentinel).
    // '\t' is replaced **inside** <hp:t> with the queued <hp:tab .../> (genuine mixed content),
    // and other C0 control chars are removed. Raw 0x09 inside <hp:t> makes Hangul fail to open the
    // file (D3 hang), and a sibling tab outside t is ignored as zero width (D3 tight spacing).
    let mut t_open = false;
    let mut seg = String::new();
    // Pending tabs consumed by this flush (drop that many from the queue front at the end).
    let mut tabs_used = 0usize;
    macro_rules! ensure_t {
        () => {
            if !t_open {
                out.push_str(r##"<hp:t xml:space="preserve">"##);
                t_open = true;
            }
        };
    }
    for c in buf.chars() {
        match c {
            // Forced line break sentinel: <hp:lineBreak/> inside <hp:t>.
            '\n' => {
                ensure_t!();
                out.push_str(&esc(&seg));
                seg.clear();
                out.push_str("<hp:lineBreak/>");
            }
            // Tab sentinel: flush preceding text, then emit a nested <hp:tab .../> in the same <hp:t>.
            // Take this tab's XML from the pending queue in order. With no match (fallback for raw tabs
            // from formerly corrupted IR), emit a default tab in the same form.
            '\t' => {
                ensure_t!();
                out.push_str(&esc(&seg));
                seg.clear();
                match pending_tabs.get(tabs_used) {
                    Some(x) => {
                        out.push_str(x);
                        tabs_used += 1;
                    }
                    None => out.push_str(DEFAULT_TAB_XML),
                }
            }
            // Remove other C0 control chars, which break the document.
            c if (c as u32) < 0x20 => {}
            c => seg.push(c),
        }
    }
    if !seg.is_empty() {
        ensure_t!();
        out.push_str(&esc(&seg));
    }
    if t_open {
        out.push_str("</hp:t>");
    }
    pending_tabs.drain(0..tabs_used);
    buf.clear();
}

fn shape_id_at(para: &Paragraph, pos: u32) -> u16 {
    para.char_shape_runs
        .iter()
        .rev()
        .find(|(start, _)| *start <= pos)
        .map(|(_, id)| id.0)
        .unwrap_or(0)
}

/// Default A4 PageDef (guard for documents without a section definition).
fn default_page() -> PageDef {
    PageDef {
        width: hwp_model::HwpUnit(59528),
        height: hwp_model::HwpUnit(84186),
        margin_left: hwp_model::HwpUnit(8504),
        margin_right: hwp_model::HwpUnit(8504),
        margin_top: hwp_model::HwpUnit(5668),
        margin_bottom: hwp_model::HwpUnit(4252),
        margin_header: hwp_model::HwpUnit(4252),
        margin_footer: hwp_model::HwpUnit(4252),
        gutter: hwp_model::HwpUnit(0),
        attr: 0,
    }
}

/// Opening `<hp:secPr>` tag (constant attributes), shared by the raw pass-through and constant template paths.
const SEC_PR_OPEN: &str = r##"<hp:secPr id="" textDirection="HORIZONTAL" spaceColumns="1134" tabStop="8000" tabStopVal="4000" tabStopUnit="HWPUNIT" outlineShapeIDRef="1" memoShapeIDRef="0" textVerticalWidthHead="0" masterPageCnt="0">"##;

const DEFAULT_SEC_PR_HEAD_CHILDREN: [&str; 4] = [
    r##"<hp:grid lineGrid="0" charGrid="0" wonggojiFormat="0"/>"##,
    r##"<hp:startNum pageStartsOn="BOTH" page="0" pic="0" tbl="0" equation="0"/>"##,
    r##"<hp:visibility hideFirstHeader="0" hideFirstFooter="0" hideFirstMasterPage="0" border="SHOW_ALL" fill="SHOW_ALL" hideFirstPageNum="0" hideFirstEmptyLine="0" showLineNumber="0"/>"##,
    r##"<hp:lineNumberShape restartType="0" countBy="0" distance="0" startNumber="0"/>"##,
];

/// Emit `<hp:pagePr>`+`<hp:margin>` from the page definition (byte-identical format to the constant template).
fn write_page_pr(out: &mut String, p: &PageDef) {
    let landscape = if p.attr & 1 != 0 {
        "NARROWLY"
    } else {
        "WIDELY"
    };
    let gutter_type = match p.attr >> 1 & 3 {
        1 => "LEFT_RIGHT",
        2 => "TOP_BOTTOM",
        _ => "LEFT_ONLY",
    };
    let _ = write!(
        out,
        r##"<hp:pagePr landscape="{landscape}" width="{}" height="{}" gutterType="{gutter_type}"><hp:margin header="{}" footer="{}" gutter="{}" left="{}" right="{}" top="{}" bottom="{}"/></hp:pagePr>"##,
        p.width.0,
        p.height.0,
        p.margin_header.0,
        p.margin_footer.0,
        p.gutter.0,
        p.margin_left.0,
        p.margin_right.0,
        p.margin_top.0,
        p.margin_bottom.0,
    );
}

/// Emit the head of `<hp:secPr>` (grid/startNum/visibility/lineNumberShape/pagePr).
/// Shared by the constant template path and the hwp5 raw interpretation path (same output byte format).
fn write_sec_pr_head(out: &mut String, p: &PageDef) {
    out.push_str(SEC_PR_OPEN);
    for child in DEFAULT_SEC_PR_HEAD_CHILDREN {
        out.push_str(child);
    }
    write_page_pr(out, p);
}

/// Constant footnote shape (measured from the hello_world sample), safe value when hwp5 raw is absent.
const CONST_FOOT_NOTE_PR: &str = r##"<hp:footNotePr><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="0"/><hp:noteLine length="-1" type="SOLID" width="0.12 mm" color="#000000"/><hp:noteSpacing betweenNotes="283" belowLine="567" aboveLine="850"/><hp:numbering type="CONTINUOUS" newNum="1"/><hp:placement place="EACH_COLUMN" beneathText="0"/></hp:footNotePr>"##;

/// Constant endnote shape (measured from the hello_world sample), safe value when hwp5 raw is absent.
const CONST_END_NOTE_PR: &str = r##"<hp:endNotePr><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="0"/><hp:noteLine length="14692344" type="SOLID" width="0.12 mm" color="#000000"/><hp:noteSpacing betweenNotes="0" belowLine="567" aboveLine="850"/><hp:numbering type="CONTINUOUS" newNum="1"/><hp:placement place="END_OF_DOCUMENT" beneathText="0"/></hp:endNotePr>"##;

/// Constant page border/background trio (BOTH/EVEN/ODD), safe value when hwp5 raw is absent.
const CONST_PAGE_BORDER_FILL: [&str; 3] = [
    r##"<hp:pageBorderFill type="BOTH" borderFillIDRef="1" textBorder="PAPER" headerInside="0" footerInside="0" fillArea="PAPER"><hp:offset left="1417" right="1417" top="1417" bottom="1417"/></hp:pageBorderFill>"##,
    r##"<hp:pageBorderFill type="EVEN" borderFillIDRef="1" textBorder="PAPER" headerInside="0" footerInside="0" fillArea="PAPER"><hp:offset left="1417" right="1417" top="1417" bottom="1417"/></hp:pageBorderFill>"##,
    r##"<hp:pageBorderFill type="ODD" borderFillIDRef="1" textBorder="PAPER" headerInside="0" footerInside="0" fillArea="PAPER"><hp:offset left="1417" right="1417" top="1417" bottom="1417"/></hp:pageBorderFill>"##,
];

/// Whether this is an exact-known raw child produced when the reader re-reads the writer's
/// fallback secPr. User raw/extension children differ in any way, return false and survive opaque verification.
pub fn is_generated_default_secpr_children(children: &[String]) -> bool {
    if children.len() != 10 {
        return false;
    }
    children[..4]
        .iter()
        .map(String::as_str)
        .eq(DEFAULT_SEC_PR_HEAD_CHILDREN)
        && children[4] == hwp_model::SECPR_PAGEPR_SLOT
        && children[5] == CONST_FOOT_NOTE_PR
        && children[6] == CONST_END_NOTE_PR
        && children[7..]
            .iter()
            .map(String::as_str)
            .eq(CONST_PAGE_BORDER_FILL)
}

/// Emit `<hp:secPr>`.
///
/// Single emission per origin (never emit twice):
/// 1. With `secpr_raw_children` (hwpx origin), pass the raw children through in order and
///    regenerate pagePr from the page definition only at the [`SECPR_PAGEPR_SLOT`] position (GC-5).
/// 2. With hwp5 raw fields (FOOTNOTE_SHAPE, PAGE_BORDER_FILL) (hwp5 origin), rebuild the measured
///    footNotePr/endNotePr/pageBorderFill instead of constants, blocking cross-conversion loss.
/// 3. With neither (synthetic, legacy IR, secPr injection), emit the old constant template. Output bytes unchanged.
fn write_default_sec_pr(out: &mut String, def: Option<&SectionDef>) {
    let fallback = default_page();
    let p = def.and_then(|d| d.page.as_ref()).unwrap_or(&fallback);

    // 1) hwpx-origin raw pass-through.
    if let Some(d) = def
        && !d.secpr_raw_children.is_empty()
    {
        out.push_str(SEC_PR_OPEN);
        for child in &d.secpr_raw_children {
            if child == hwp_model::SECPR_PAGEPR_SLOT {
                write_page_pr(out, p);
            } else {
                out.push_str(child);
            }
        }
        out.push_str("</hp:secPr>");
        return;
    }

    // 2) hwp5-origin raw interpretation.
    if let Some(d) = def
        && (d.footnote_shape_raw.is_some()
            || d.endnote_shape_raw.is_some()
            || !d.page_border_fills_raw.is_empty())
    {
        write_sec_pr_head(out, p);
        write_note_pr(out, "hp:footNotePr", d.footnote_shape_raw.as_deref(), false);
        write_note_pr(out, "hp:endNotePr", d.endnote_shape_raw.as_deref(), true);
        write_page_border_fills(out, &d.page_border_fills_raw);
        out.push_str("</hp:secPr>");
        return;
    }

    // 3) Constant template, byte-identical to the old output.
    write_sec_pr_head(out, p);
    out.push_str(CONST_FOOT_NOTE_PR);
    out.push_str(CONST_END_NOTE_PR);
    for s in CONST_PAGE_BORDER_FILL {
        out.push_str(s);
    }
    out.push_str("</hp:secPr>");
}

/// Rebuild `<hp:footNotePr>`/`<hp:endNotePr>` from the FOOTNOTE_SHAPE (28B) raw.
/// Layout (confirmed by the gc23 survey, measured over all genuine files): attr u32, WCHAR×3 (user symbol/prefix/suffix),
/// start number u16, separator length HWPUNIT (i32), margins u16×3 (above/below/between notes), separator kind u8,
/// width u8, color COLORREF. Missing or corrupt raw falls back to constant defaults (keeps secPr valid).
fn write_note_pr(out: &mut String, tag: &str, raw: Option<&[u8]>, is_end: bool) {
    let Some(r) = raw.filter(|b| b.len() >= 28) else {
        out.push_str(if is_end {
            CONST_END_NOTE_PR
        } else {
            CONST_FOOT_NOTE_PR
        });
        return;
    };
    let attr = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
    let user_char = u16::from_le_bytes([r[4], r[5]]);
    let prefix_char = u16::from_le_bytes([r[6], r[7]]);
    let suffix_char = u16::from_le_bytes([r[8], r[9]]);
    let start_num = u16::from_le_bytes([r[10], r[11]]);
    let line_len = i32::from_le_bytes([r[12], r[13], r[14], r[15]]);
    let above = u16::from_le_bytes([r[16], r[17]]);
    let below = u16::from_le_bytes([r[18], r[19]]);
    let between = u16::from_le_bytes([r[20], r[21]]);
    let line_type = r[22];
    let line_width = r[23];
    let color = u32::from_le_bytes([r[24], r[25], r[26], r[27]]);

    let num_fmt = note_num_format(attr & 0xFF);
    let supscript = (attr >> 12) & 1;
    let numbering = match (attr >> 10) & 0x3 {
        1 => "ON_SECTION",
        2 => "ON_PAGE",
        _ => "CONTINUOUS",
    };
    // Endnote placement is not multi-column (bits8-9) but the end-of-document convention (genuine: END_OF_DOCUMENT).
    let place = if is_end {
        "END_OF_DOCUMENT"
    } else {
        match (attr >> 8) & 0x3 {
            1 => "MERGED_COLUMN",
            2 => "RIGHT_MARGIN",
            _ => "EACH_COLUMN",
        }
    };
    let _ = write!(
        out,
        r##"<{tag}><hp:autoNumFormat type="{num_fmt}" userChar="{}" prefixChar="{}" suffixChar="{}" supscript="{supscript}"/><hp:noteLine length="{line_len}" type="{}" width="{}" color="{}"/><hp:noteSpacing betweenNotes="{between}" belowLine="{below}" aboveLine="{above}"/><hp:numbering type="{numbering}" newNum="{start_num}"/><hp:placement place="{place}" beneathText="0"/></{tag}>"##,
        wchar_attr(user_char),
        wchar_attr(prefix_char),
        wchar_attr(suffix_char),
        note_line_type(line_type),
        note_line_width_mm(line_width),
        note_line_color(color),
    );
}

/// Emit the PAGE_BORDER_FILL (14B) raw list as three `<hp:pageBorderFill>` (BOTH/EVEN/ODD).
/// Layout (gc23-confirmed): attr u32 (bit0 relative to paper, bit1 header, bit2 footer, bits3-4 fill area)
/// then gap u16×4 (left/right/top/bottom), then border ID u16 (1-based). Order is BOTH/EVEN/ODD.
/// Border ID maps 1:1 to hwpx borderFillIDRef (same as the table cell border inheritance rule, GE-7 precedent).
/// Missing raw or fewer than 3 entries are padded with constants so all three are always emitted.
fn write_page_border_fills(out: &mut String, raws: &[Vec<u8>]) {
    const TYPES: [&str; 3] = ["BOTH", "EVEN", "ODD"];
    for (i, ty) in TYPES.iter().enumerate() {
        let Some(r) = raws.get(i).filter(|b| b.len() >= 14) else {
            out.push_str(CONST_PAGE_BORDER_FILL[i]);
            continue;
        };
        let attr = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
        let left = u16::from_le_bytes([r[4], r[5]]);
        let right = u16::from_le_bytes([r[6], r[7]]);
        let top = u16::from_le_bytes([r[8], r[9]]);
        let bottom = u16::from_le_bytes([r[10], r[11]]);
        let bf_id = u16::from_le_bytes([r[12], r[13]]).max(1);
        let text_border = if attr & 1 != 0 { "PAPER" } else { "PAGE" };
        let header_inside = (attr >> 1) & 1;
        let footer_inside = (attr >> 2) & 1;
        let fill_area = match (attr >> 3) & 0x3 {
            1 => "PAGE",
            2 => "BORDER",
            _ => "PAPER",
        };
        let _ = write!(
            out,
            r##"<hp:pageBorderFill type="{ty}" borderFillIDRef="{bf_id}" textBorder="{text_border}" headerInside="{header_inside}" footerInside="{footer_inside}" fillArea="{fill_area}"><hp:offset left="{left}" right="{right}" top="{top}" bottom="{bottom}"/></hp:pageBorderFill>"##,
        );
    }
}

/// The text margins an HWP5 text box stores in its text LIST_HEADER (@8/@10/@12/@14 left,
/// right, top, bottom; HWP 5.0 §4.3.9), the same fields the renderer lays the text out
/// inside (rule B19, #672). `None` for a header too short to hold them.
fn hwp5_list_text_margins(lists: &[ParagraphList]) -> Option<[u16; 4]> {
    let h = &lists.first()?.header_data;
    let at = |o: usize| Some(u16::from_le_bytes(h.get(o..o + 2)?.try_into().ok()?));
    Some([at(8)?, at(10)?, at(12)?, at(14)?])
}

/// hwp5 atno payload -> `<hp:ctrl><hp:autoNum/></hp:ctrl>`. A footnote, endnote, figure or table
/// number (kind 1, 2, 3 or 4, the kinds with Hancom bytes) writes its kind, number and
/// `hp:autoNumFormat`, the shape Hancom saved for `issue-672/notes-c.hwpx` and for figure and
/// table captions (#672, #675, #600 GE-6), so the number survives a re-read.
/// Every other kind, and a payload too short to read, keeps the standard `numType="PAGE"` form
/// the reader restores as the measured 12-byte payload.
fn auto_num_xml(data: &[u8]) -> String {
    const PAGE: &str = r##"<hp:ctrl><hp:autoNum numType="PAGE"/></hp:ctrl>"##;
    if data.len() < 12 {
        return PAGE.to_string();
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    let props = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    let num_type = match props & 0x0f {
        1 => "FOOTNOTE",
        2 => "ENDNOTE",
        3 => "PICTURE",
        4 => "TABLE",
        5 => "EQUATION",
        _ => return PAGE.to_string(),
    };
    format!(
        r##"<hp:ctrl><hp:autoNum num="{}" numType="{num_type}"><hp:autoNumFormat type="{}" userChar="{}" prefixChar="{}" suffixChar="{}" supscript="{}"/></hp:autoNum></hp:ctrl>"##,
        u16_at(4),
        crate::num_format::num_format_name((props >> 4) & 0xff),
        wchar_attr(u16_at(6)),
        wchar_attr(u16_at(8)),
        wchar_attr(u16_at(10)),
        (props >> 12) & 1,
    )
}

/// hwp5 footnote-shape number code -> `footNotePr/autoNumFormat@type` (HWP5 -> HWPX only; HWPX
/// input passes footNotePr through raw). Kept as it was: unlike the autoNum path (the shared
/// [`crate::num_format`] table, #675) there is no Hancom evidence yet for the footnote-shape
/// codes or for `CIRCLE_DIGIT` vs `CIRCLED_DIGIT` here, so it is left unchanged.
fn note_num_format(fmt: u32) -> &'static str {
    match fmt {
        0 => "DIGIT",
        1 => "CIRCLE_DIGIT",
        2 => "ROMAN_CAPITAL",
        3 => "ROMAN_SMALL",
        4 => "LATIN_CAPITAL",
        5 => "LATIN_SMALL",
        _ => "DIGIT",
    }
}

/// Separator kind code to hwpx noteLine@type. Unknown/0 is demoted to SOLID (the separator is always drawn).
fn note_line_type(code: u8) -> &'static str {
    match code {
        2 => "DASH",
        3 => "DOT",
        4 => "DASH_DOT",
        5 => "DASH_DOT_DOT",
        6 => "LONG_DASH",
        _ => "SOLID",
    }
}

/// Separator width index to "N mm" (reuses Hangul's width table). Integers as "1 mm", fractions
/// as "0.12 mm".
fn note_line_width_mm(code: u8) -> String {
    let line = hwp_model::BorderLine {
        line_type: 1,
        width: code,
        color: 0,
    };
    let mm = line.width_mm();
    if (mm - mm.round()).abs() < f32::EPSILON {
        format!("{} mm", mm.round() as i32)
    } else {
        format!("{mm} mm")
    }
}

/// Separator color COLORREF to "#rrggbb". None (0xFFFFFFFF) becomes black (the separator needs a color).
fn note_line_color(c: u32) -> String {
    if c == 0xFFFF_FFFF {
        "#000000".to_string()
    } else {
        color_attr(c)
    }
}

/// WCHAR (u16) to attribute value. 0 (none) is an empty string, otherwise convert to a char and XML-escape.
fn wchar_attr(wc: u16) -> String {
    if wc == 0 {
        return String::new();
    }
    match char::from_u32(u32::from(wc)) {
        Some(c) => esc(&c.to_string()),
        None => String::new(),
    }
}

fn write_col_ctrl(out: &mut String, col: Option<&hwp_model::ColumnDef>) {
    // Emit the ColumnDef values if present, else the single-column default (round-trip preserving).
    let (ty, layout, count, same, gap) = match col {
        Some(c) => (
            match c.kind {
                1 => "BALANCED",
                2 => "PARALLEL",
                _ => "NEWSPAPER",
            },
            match c.direction {
                1 => "RIGHT",
                2 => "MIRROR",
                _ => "LEFT",
            },
            c.count.max(1),
            u8::from(c.same_width),
            c.gap,
        ),
        None => ("NEWSPAPER", "LEFT", 1, 1, 0),
    };
    let mut children = String::new();
    // GG-17 emits a divider as hp:colLine.
    if let Some(d) = col.and_then(|c| c.divider.as_ref()) {
        let _ = write!(
            children,
            r##"<hp:colLine type="{}" width="{}" color="{}"/>"##,
            crate::write::header::edge_and_leader_name(d.line_type),
            crate::write::header::width_mm_attr(d),
            note_line_color(d.color),
        );
    }
    // Columns with their own widths follow the divider, as in Hangul's saves (#935). The numbers
    // go out as stored, whatever they add up to.
    if let Some(c) = col.filter(|c| !c.same_width) {
        for (i, width) in c.widths.iter().enumerate() {
            let gap = c.gaps.get(i).copied().unwrap_or(0);
            let _ = write!(children, r#"<hp:colSz width="{width}" gap="{gap}"/>"#);
        }
    }
    let _ = write!(
        out,
        r#"<hp:ctrl><hp:colPr id="" type="{ty}" layout="{layout}" colCount="{count}" sameSz="{same}" sameGap="{gap}""#,
    );
    if children.is_empty() {
        out.push_str("/></hp:ctrl>");
    } else {
        let _ = write!(out, ">{children}</hp:colPr></hp:ctrl>");
    }
}

/// Inverse mapping of header/footer apply page (applyPageType). Bits0-1 of the leading UINT32 of
/// `g.data` are the page kind (0=both, 1=even, 2=odd). hwp5 origin carries the CTRL_HEADER attribute (Table
/// 141), hwpx origin the 8B payload (apply@0) built by read-side `head_foot_data`. Both put the apply
/// page in the leading u32, so this simply inverts the read mapping.
fn header_footer_apply_page(data: &[u8]) -> &'static str {
    let apply = if data.len() >= 4 {
        u32::from_le_bytes([data[0], data[1], data[2], data[3]]) & 0x3
    } else {
        0
    };
    match apply {
        1 => "EVEN",
        2 => "ODD",
        _ => "BOTH",
    }
}

#[allow(clippy::too_many_arguments)]
fn write_header_footer(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let el = if g.ctrl_id == *b"head" {
        "header"
    } else {
        "footer"
    };
    let apply = header_footer_apply_page(&g.data);
    let _ = write!(
        out,
        r##"<hp:ctrl><hp:{el} id="{}" applyPageType="{apply}">"##,
        ids.next()
    );
    for list in &g.paragraph_lists {
        out.push_str(
            r##"<hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
        );
        for para in &list.paragraphs {
            write_paragraph(out, doc, para, ids, bins, false, preserve_linesegs, report);
        }
        out.push_str("</hp:subList>");
    }
    let _ = write!(out, "</hp:{el}></hp:ctrl>");
}

/// Footnote/endnote: `<hp:footNote>`/`<hp:endNote>` + body `<hp:subList>`.
/// The reader (section.rs) reads `footNote`/`endNote` back as `fn `/`en ` GenericControl and
/// collects subList paragraphs into paragraph_lists. It ignores attributes, so use standard values.
#[allow(clippy::too_many_arguments)]
fn write_foot_end_note(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    // Shape measured from Hangul-saved files (ground truth = committed fixture): number is a 1-based sequence per kind,
    // suffixChar="41", instId is document-unique (genuine files use arbitrary u32 too, synthesized from a large base).
    let foot = g.ctrl_id == *b"fn  ";
    let (el, num_type) = if foot {
        ids.footnote += 1;
        ("footNote", "FOOTNOTE")
    } else {
        ids.endnote += 1;
        ("endNote", "ENDNOTE")
    };
    let number = if foot { ids.footnote } else { ids.endnote };
    let inst_id = 0x4000_0000 + ids.next();
    let _ = write!(
        out,
        r##"<hp:ctrl><hp:{el} number="{number}" suffixChar="41" instId="{inst_id}">"##
    );
    for list in &g.paragraph_lists {
        out.push_str(
            r##"<hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
        );
        for para in &list.paragraphs {
            // The atno arm writes autoNum in the note body with constant numType="PAGE", so replace it
            // here with the kind and number (genuine: the number field in the note's first run).
            let mut buf = String::new();
            write_paragraph(
                &mut buf,
                doc,
                para,
                ids,
                bins,
                false,
                preserve_linesegs,
                report,
            );
            const PAGE_SNIP: &str = r##"<hp:ctrl><hp:autoNum numType="PAGE"/></hp:ctrl>"##;
            if buf.contains(PAGE_SNIP) {
                let note_snip = format!(
                    r##"<hp:ctrl><hp:autoNum num="{number}" numType="{num_type}"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar=")" supscript="0"/></hp:autoNum></hp:ctrl>"##
                );
                buf = buf.replacen(PAGE_SNIP, &note_snip, 1);
            }
            out.push_str(&buf);
        }
        out.push_str("</hp:subList>");
    }
    let _ = write!(out, "</hp:{el}></hp:ctrl>");
}

/// HWPX writes omitted cell/table margins as the unsigned 32-bit sentinel
/// `4294967295`. The IR keeps that meaning in `u16::MAX`; expand it only at
/// HWPX serialization time (HWP5 identity serialization remains untouched).
fn margin_attr(value: u16) -> u32 {
    if value == u16::MAX {
        u32::MAX
    } else {
        u32::from(value)
    }
}

/// Recognizes exactly the wrapper and chart payload emitted by our writer.
pub fn generated_chart_part<'a>(doc: &Document, control: &'a GenericControl) -> Option<&'a str> {
    let chart = control.chart.as_deref()?;
    let reference = chart.part_id.as_deref()?;
    let part = reference
        .strip_prefix("Chart/")
        .and_then(|path| path.strip_suffix(".xml"))
        .unwrap_or(reference);
    let suffix = part.strip_prefix("chart")?;
    if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let xml = control.hwpx_raw_xml.as_deref()?;
    let mut reader = quick_xml::Reader::from_str(xml);
    let quick_xml::events::Event::Start(tag) = reader.read_event().ok()? else {
        return None;
    };
    let id = crate::read::xml::attr_u32(&tag, "id")?;
    if xml != chart_wrapper(chart, reference, id) {
        return None;
    }
    let href = format!("Chart/{part}.xml");
    let data = chart.data.as_deref()?;
    let bytes = crate::chart::write(data, chart.reversed_categories);
    if doc
        .hwpx_opf_extra_items
        .iter()
        .any(|(id, path, mime)| id == part && *path == href && mime == crate::chart::MIME)
        && doc
            .hwpx_extra_entries
            .iter()
            .any(|(path, stored)| *path == href && *stored == bytes)
    {
        Some(part)
    } else {
        None
    }
}

/// True when a picture read from HWP5 carries exactly the object-common header the HWP5
/// writer synthesizes for a placement-less floating picture
/// ([`hwp_model::is_hwp5_generated_floating_picture_header`]), with any `placement` matching
/// it. Main wrote such a picture as
/// IN_FRONT_OF_TEXT, so it is not a reported wrap loss (rule B20, #633). The picture extras are
/// not compared: rebuilding them needs hwp5, and they do not carry the wrap mode.
fn is_hwp5_default_floating_picture(pic: &hwp_model::Picture) -> bool {
    hwp_model::is_hwp5_generated_floating_picture_header(pic)
}

/// True when a floating picture read from HWP5 carries a wrap code with no HWPX name (4-7,
/// rule B20, #633), which HWPX output writes as IN_FRONT_OF_TEXT and so must report. The code
/// comes from the read placement, or, when the reader kept none because a relation or
/// alignment code has no name, from the object-common attribute word itself (bits 21-23).
/// The word counts only for a picture that still has its native records (`extras`), the same
/// rule the HWP5 writer uses: without `extras` it builds a new header and ignores
/// `common_data`. So a picture with neither `extras` nor `placement` (hand-edited JSON IR) is
/// written as on main by both writers, with no report. Every reader and edit path that keeps a
/// native picture keeps its `extras`. The HWP5 writer's own default is exempt.
fn hwp5_wrap_loss(pic: &hwp_model::Picture) -> bool {
    let unnamed = match pic.placement.as_ref().map(|p| p.text_wrap) {
        Some(hwp_model::TextWrap::Hwp5Code(_)) => true,
        Some(_) => false,
        None => {
            !pic.extras.is_empty()
                && pic.common_data.get(..4).is_some_and(|b| {
                    (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) >> 21) & 0x7 >= 4
                })
        }
    };
    unnamed && !is_hwp5_default_floating_picture(pic)
}

/// Hancom macOS reads the chart data from the package path in chartIDRef.
fn chart_wrapper(chart: &hwp_model::Chart, reference: &str, id: u32) -> String {
    let placement = &chart.placement;
    let (treat, flow) = (
        u8::from(placement.treat_as_char),
        u8::from(placement.flow_with_text),
    );
    let comment = chart
        .description
        .as_deref()
        .map(|value| format!("<hp:shapeComment>{}</hp:shapeComment>", esc(value)))
        .unwrap_or_default();
    format!(
        r#"<hp:chart id="{id}" chartIDRef="{}" zOrder="{}" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None"><hp:sz width="{}" widthRelTo="ABSOLUTE" height="{}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="{treat}" affectLSpacing="0" flowWithText="{flow}" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="{}" horzRelTo="{}" vertAlign="TOP" horzAlign="LEFT" vertOffset="{}" horzOffset="{}"/>{comment}</hp:chart>"#,
        esc(reference),
        placement.z_order,
        placement.width,
        placement.height,
        vert_rel_to_name(placement.vert_rel_to),
        horz_rel_to_name(placement.horz_rel_to),
        pos_offset(placement.vert_offset),
        pos_offset(placement.horz_offset),
    )
}

/// Reconstruct equation attributes from the IR when there is no original HWPX
/// start tag. Source EQEDIT values feed the same attributes as native HWPX values.
fn generated_equation_attrs(g: &GenericControl, eq: &Equation) -> String {
    let treat_as_char = parse_gso_header(&g.data)
        .map(|header| header.0 & 1 != 0)
        .or_else(|| {
            eq.placement
                .as_ref()
                .map(|placement| placement.treat_as_char)
        })
        .unwrap_or(eq.inline);
    // The paired treat-as-character equation fixtures use this XML wrapping value.
    let wrap = if treat_as_char {
        "TOP_AND_BOTTOM"
    } else {
        "IN_FRONT_OF_TEXT"
    };
    let z = parse_gso_header(&g.data)
        .map_or_else(
            || {
                eq.placement
                    .as_ref()
                    .map_or(0, |placement| placement.z_order)
            },
            |header| header.5,
        )
        .max(0);
    let mode = if eq.props & 1 != 0 { "LINE" } else { "CHAR" };
    let mut attrs = format!(
        r#"zOrder="{z}" numberingType="EQUATION" textWrap="{wrap}" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" baseLine="{}" textColor="{}" baseUnit="{}" lineMode="{mode}""#,
        eq.baseline,
        color_hex(eq.text_color),
        eq.base_unit,
    );
    for (key, value) in [("version", &eq.version), ("font", &eq.font_name)] {
        if let Some(value) = value {
            let _ = write!(attrs, r#" {key}="{}""#, esc(value));
        }
    }
    attrs
}

fn generated_equation_props(g: &GenericControl, eq: &Equation) -> Vec<String> {
    // For hwp5 origin restore placement from the gso common header (same path as pictures and tables),
    // otherwise synthesize from explicit IR placement or the legacy inline default.
    let pos_xml = match parse_gso_header(&g.data) {
        Some((attr, voff, hoff, _, _, _)) => gso_pos_xml(attr, voff, hoff),
        None => {
            let default_placement = hwp_model::GsoPlacement {
                treat_as_char: eq.inline,
                flow_with_text: eq.inline,
                vert_rel_to: 2,
                horz_rel_to: 3,
                vert_offset: eq.y,
                horz_offset: eq.x,
                width: eq.width.max(0),
                height: eq.height.max(0),
                ..Default::default()
            };
            let placement = eq.placement.as_ref().unwrap_or(&default_placement);
            gso_pos_xml(
                placement.synth_attr(),
                placement.vert_offset,
                placement.horz_offset,
            )
        }
    };
    let [left, right, top, bottom] = eq
        .placement
        .as_ref()
        .map_or([0; 4], |placement| placement.out_margins);
    let mut properties = vec![
        format!(
            r##"<hp:sz width="{}" widthRelTo="ABSOLUTE" height="{}" heightRelTo="ABSOLUTE" protect="0"/>"##,
            eq.width.max(0),
            eq.height.max(0),
        ),
        pos_xml,
        format!(r#"<hp:outMargin left="{left}" right="{right}" top="{top}" bottom="{bottom}"/>"#),
    ];
    if let Some(description) = &eq.description {
        properties.push(format!(
            "<hp:shapeComment>{}</hp:shapeComment>",
            esc(description)
        ));
    }
    properties
}

/// Whether these are exactly the writer default attributes/children the HWPX reader materialized for a synthetic equation.
///
/// Custom raw attributes/properties from the user source differ by even one char, return false, and
/// stay preserved and compared in semantic verification.
pub fn is_materialized_generated_equation(g: &GenericControl, eq: &Equation) -> bool {
    eq.raw_attrs.as_deref() == Some(generated_equation_attrs(g, eq).as_str())
        && eq.raw_props == generated_equation_props(g, eq)
}

fn write_equation(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    eq: &Equation,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    report: &mut WriteReport,
) {
    let id = ids.object(hwp_model::equation_instance_id(g));
    let generated_attrs;
    let raw_attrs = match &eq.raw_attrs {
        Some(raw) => raw,
        None => {
            generated_attrs = generated_equation_attrs(g, eq);
            &generated_attrs
        }
    };
    let _ = write!(out, r##"<hp:equation id="{id}" {raw_attrs}>"##);

    let generated_props;
    let raw_props = if eq.raw_props.is_empty() {
        generated_props = generated_equation_props(g, eq);
        &generated_props
    } else {
        &eq.raw_props
    };
    for property in raw_props {
        out.push_str(property);
    }
    // A caption follows the shape comment and precedes the script, as Hancom writes it (#831).
    if let Some(caption) = &g.caption {
        write_caption(out, doc, caption, i64::from(eq.width), ids, bins, report);
    }
    let _ = write!(
        out,
        "<hp:script>{}</hp:script></hp:equation>",
        esc(&eq.script)
    );
}

/// hwp5 gso common object header (20B+): attr (u32)@0, vertical offset@4, horizontal offset@8, width@12, height@16,
/// **z-order@20**. Same layout as hwp5 `parse_picture_gso`/hwp-render `parse_gso_box` (copied locally since
/// the reverse dependency is forbidden). z-order is shape stacking order. Flattening it to `zOrder="0"` makes Hangul draw
/// multiple shapes in undefined order, so cover shapes hide content (cause of the blank annual cover). A short header
/// without z-order yields 0.
fn parse_gso_header(data: &[u8]) -> Option<(u32, i32, i32, i32, i32, i32)> {
    if data.len() < 20 {
        return None;
    }
    let rd = |o: usize| i32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    let zorder = if data.len() >= 24 { rd(20) } else { 0 };
    Some((rd(0) as u32, rd(4), rd(8), rd(12), rd(16), zorder))
}

/// Semantic HWP5 object description from the common GSO header. `data`
/// excludes the reversed four-byte control id, therefore the BSTR starts at
/// byte 40. Malformed data remains available through the raw IR and is simply
/// not promoted to `hp:shapeComment` during cross-format conversion.
fn parse_gso_description(data: &[u8]) -> Option<String> {
    let len = usize::from(u16::from_le_bytes([*data.get(40)?, *data.get(41)?]));
    if len == 0 {
        return None;
    }
    let bytes = data.get(42..42usize.checked_add(len.checked_mul(2)?)?)?;
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
        .collect::<Vec<_>>();
    String::from_utf16(&units)
        .ok()
        .filter(|value| !value.is_empty())
}

/// COLORREF (0x00BBGGRR) to "#RRGGBB" (inverse of reader `parse_color`).
fn color_hex(c: u32) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        c & 0xFF,
        (c >> 8) & 0xFF,
        (c >> 16) & 0xFF
    )
}

// gso placement/line style codes to OWPML names (inverse of reader vert_rel_to_code/line_style_code etc.).
fn wrap_name(wrap: hwp_model::TextWrap) -> &'static str {
    use hwp_model::TextWrap;
    match wrap {
        TextWrap::Square => "SQUARE",
        TextWrap::Tight => "TIGHT",
        TextWrap::Through => "THROUGH",
        TextWrap::TopAndBottom => "TOP_AND_BOTTOM",
        TextWrap::BehindText => "BEHIND_TEXT",
        TextWrap::InFrontOfText => "IN_FRONT_OF_TEXT",
        // An HWP5 code with no measured OWPML name is written as the default the
        // writer previously hardcoded; the code itself stays in the placement.
        TextWrap::Hwp5Code(_) => "TOP_AND_BOTTOM",
    }
}
fn vert_rel_to_name(code: u8) -> &'static str {
    match code {
        1 => "PAGE",
        2 => "PARA",
        _ => "PAPER",
    }
}
fn horz_rel_to_name(code: u8) -> &'static str {
    match code {
        1 => "PAGE",
        2 => "COLUMN",
        3 => "PARA",
        _ => "PAPER",
    }
}
fn vert_align_name(code: u8) -> &'static str {
    match code {
        1 => "CENTER",
        2 => "BOTTOM",
        _ => "TOP",
    }
}
fn horz_align_name(code: u8) -> &'static str {
    match code {
        1 => "CENTER",
        2 => "RIGHT",
        _ => "LEFT",
    }
}
fn line_style_name(code: u8) -> &'static str {
    match code {
        1 => "DASH",
        2 => "DOT",
        3 => "DASH_DOT",
        4 => "DASH_DOT_DOT",
        5 => "LONG_DASH",
        _ => "SOLID",
    }
}
fn arrow_name(code: u8) -> &'static str {
    if code == 0 { "NORMAL" } else { "ARROW" }
}

/// Common object children (offset/orgSz/curSz/flip/rotationInfo/identity matrix), copied from the genuine line/pic scaffold.
/// `at` is the place inside a group and `None` outside one. Hangul writes one scale/rotation pair
/// per nesting level, so a direct group child has two (#879).
fn write_obj_scaffold(
    out: &mut String,
    w: i32,
    h: i32,
    cur_w: i32,
    cur_h: i32,
    at: Option<(i32, i32)>,
) {
    const PAIR: &str = r##"<hc:scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/>"##;
    let (x, y) = at.unwrap_or((0, 0));
    let child_pair = if at.is_some() { PAIR } else { "" };
    let _ = write!(
        out,
        r##"<hp:offset x="{x}" y="{y}"/><hp:orgSz width="{w}" height="{h}"/><hp:curSz width="{cur_w}" height="{cur_h}"/><hp:flip horizontal="0" vertical="0"/><hp:rotationInfo angle="0" centerX="{}" centerY="{}" rotateimage="1"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="{x}" e4="0" e5="1" e6="{y}"/>{PAIR}{child_pair}</hp:renderingInfo>"##,
        w / 2,
        h / 2,
    );
}

/// Text box text: `<hp:drawText><hp:subList>paragraphs</hp:subList></hp:drawText>`.
/// Merge all paragraph_lists into one subList (v1 approximation for multi-column text boxes, text lossless).
/// Fields/bookmarks are emitted as fieldBegin/bookmark by the arms inside write_paragraph.
#[allow(clippy::too_many_arguments)]
fn write_draw_text(
    out: &mut String,
    doc: &Document,
    lists: &[ParagraphList],
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    width: i32,
    margins: [u16; 4],
    vert_align: &str,
    report: &mut WriteReport,
) {
    if lists.is_empty() {
        return;
    }
    // lastWidth=box width; vertAlign defaults to CENTER (measured on genuine files). Inner margin (textMargin) is also required.
    let _ = write!(
        out,
        r##"<hp:drawText lastWidth="{width}" name="" editable="0"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="{vert_align}" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
    );
    for list in lists {
        for para in &list.paragraphs {
            // Shape text always emits linesegarray (measured on genuine files: Hangul always stores line
            // layout for text box paragraphs). No-op without line_segs, so safe. Forced regardless of the body
            // (global preserve_linesegs) setting.
            write_paragraph(out, doc, para, ids, bins, false, true, report);
        }
    }
    // The read text margins (rule B19, #672) round-trip; a shape without them gets the standard 283.
    let [left, right, top, bottom] = margins;
    let _ = write!(
        out,
        r##"</hp:subList><hp:textMargin left="{left}" right="{right}" top="{top}" bottom="{bottom}"/></hp:drawText>"##,
    );
}

/// The `hp:textMargin` the writer emits for a text-bearing shape whose model carries none.
pub const DEFAULT_TEXT_MARGINS: [u16; 4] = [283; 4];

/// hwp5 page number position code to OWPML pos attribute (inverse of reader `build_pgnp`).
fn page_num_pos_name(code: u8) -> &'static str {
    match code {
        1 => "TOP_LEFT",
        2 => "TOP_CENTER",
        3 => "TOP_RIGHT",
        4 => "BOTTOM_LEFT",
        5 => "BOTTOM_CENTER",
        6 => "BOTTOM_RIGHT",
        7 => "OUTSIDE_TOP",
        8 => "OUTSIDE_BOTTOM",
        9 => "INSIDE_TOP",
        10 => "INSIDE_BOTTOM",
        _ => "NONE",
    }
}

/// `<hp:pos>` vertOffset/horzOffset text: the unsigned 32-bit two's-complement form Hancom
/// writes (-797 is stored as 4294966499). Non-negative values are unchanged.
fn pos_offset(v: i32) -> u32 {
    v as u32
}

/// Build `<hp:pos …/>` from gso common header attr bits + offsets (⑱ inverse mapping, verified against pairs).
fn gso_pos_xml(attr: u32, voff: i32, hoff: i32) -> String {
    let (voff, hoff) = (pos_offset(voff), pos_offset(hoff));
    let treat = attr & 1;
    let vrel = ((attr >> 3) & 0x3) as u8;
    let valign = ((attr >> 5) & 0x7) as u8;
    let hrel = ((attr >> 8) & 0x3) as u8;
    let halign = ((attr >> 10) & 0x7) as u8;
    // Floating shapes (treatAsChar=0) use flowWithText=0, allowOverlap=1 (measured on genuine files). With body flow (=1/0)
    // Hangul fails to place many shapes and shows a blank page. Inline (treatAsChar=1) keeps 1/0.
    let (flow, overlap) = if treat == 1 { (1, 0) } else { (0, 1) };
    format!(
        r##"<hp:pos treatAsChar="{treat}" affectLSpacing="0" flowWithText="{flow}" allowOverlap="{overlap}" holdAnchorAndSO="0" vertRelTo="{}" horzRelTo="{}" vertAlign="{}" horzAlign="{}" vertOffset="{voff}" horzOffset="{hoff}"/>"##,
        vert_rel_to_name(vrel),
        horz_rel_to_name(hrel),
        vert_align_name(valign),
        horz_align_name(halign),
    )
}

/// Emit one shape as an OWPML element (scaffold + lineShape + fill + points + optional drawText + sz/pos).
/// Both hwpx origin (Arm A) and hwp5 origin (write_gso) go through this function.
/// `pos_xml` is `None` for a group child: Hangul gives it a group level, its place in the
/// rendering matrix, and no `sz`/`pos`/`outMargin`/`caption`/`shapeComment` (#879).
#[allow(clippy::too_many_arguments)]
fn write_shape_element(
    out: &mut String,
    doc: &Document,
    s: &hwp_model::ShapeGeom,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    sz: (i32, i32),
    pos_xml: Option<&str>,
    zorder: i32,
    text: Option<&[ParagraphList]>,
    caption: Option<&Caption>,
    _preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let el = match s.kind {
        ShapeKind::Rect => "rect",
        ShapeKind::Ellipse => "ellipse",
        ShapeKind::Line => "line",
        ShapeKind::Polygon => "polygon",
        ShapeKind::Curve => "curve",
        ShapeKind::Arc => "arc",
    };
    // textWrap=IN_FRONT_OF_TEXT: measured on floating shapes in genuine 테스트2.hwpx. With TOP_AND_BOTTOM (body
    // flow insertion) Hangul fails to place many shapes and the page is blank (hardware-confirmed).
    let (id, numbering, wrap, level) = match pos_xml {
        Some(_) => (ids.object(None), "PICTURE", "IN_FRONT_OF_TEXT", 0),
        None => (0, "NONE", "TOP_AND_BOTTOM", 1),
    };
    let _ = write!(
        out,
        r##"<hp:{el} id="{id}" zOrder="{zorder}" numberingType="{numbering}" textWrap="{wrap}" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="{level}" instid="{}""##,
        ids.object(None),
    );
    // Per-shape extra open-tag attributes (measured on genuine files): Rect=ratio, Ellipse=three arc attributes, Arc=type.
    match s.kind {
        ShapeKind::Rect => {
            let _ = write!(out, r##" ratio="{}""##, s.round_ratio);
        }
        ShapeKind::Ellipse => {
            out.push_str(r##" intervalDirty="0" hasArcPr="0" arcType="NORMAL""##);
        }
        ShapeKind::Arc => {
            out.push_str(r##" type="NORMAL""##);
        }
        _ => {}
    }
    out.push('>');
    // curSz: genuine ellipses/arcs use (0,0) (marker for no preset size). Rectangles etc. keep (w,h).
    let (cur_w, cur_h) = match s.kind {
        ShapeKind::Ellipse | ShapeKind::Arc => (0, 0),
        _ if pos_xml.is_none() => (0, 0),
        _ => (sz.0, sz.1),
    };
    let at = pos_xml.is_none().then_some((s.x, s.y));
    write_obj_scaffold(out, sz.0, sz.1, cur_w, cur_h, at);
    if s.border_width <= 0 {
        // Even with no border (NONE), keep the source lineShape color attribute. Genuine files carry
        // the measured color on NONE borders too, and flattening it to #000000 breaks round trips.
        let _ = write!(
            out,
            r##"<hp:lineShape color="{}" width="0" style="NONE" endCap="FLAT" headStyle="NORMAL" tailStyle="NORMAL" headfill="1" tailfill="1" headSz="SMALL_SMALL" tailSz="SMALL_SMALL" outlineStyle="NORMAL" alpha="0"/>"##,
            color_hex(s.border_color),
        );
    } else {
        let _ = write!(
            out,
            r##"<hp:lineShape color="{}" width="{}" style="{}" endCap="FLAT" headStyle="{}" tailStyle="{}" headfill="1" tailfill="1" headSz="SMALL_SMALL" tailSz="SMALL_SMALL" outlineStyle="NORMAL" alpha="0"/>"##,
            color_hex(s.border_color),
            s.border_width,
            line_style_name(s.border_style),
            arrow_name(s.arrow_start),
            arrow_name(s.arrow_end),
        );
    }
    // Emit fillBrush **only when there is a fill**. Emitting no fill (s.fill=0xFFFF_FFFF) as opaque
    // white (bug ㉙) turns guide shapes that should be transparent into opaque white disks that cover
    // content behind them in Hangul (cause of the unrendered annual p.6 ring diagram, confirmed by comparing fill flags).
    // Donut holes are solid white (0x00FFFFFF) and keep fillBrush, only unfilled guide circles are transparent.
    if s.image_fill_dropped {
        // The source shape's `hc:imgBrush` was read without being modeled, so this shape is
        // re-emitted unfilled. Ledger the drop rather than silently publishing a shape whose
        // background image vanished (#452).
        report.loss(
            PreservationCode::ImageFillUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            1,
        );
    }
    if let Some(gr) = &s.fill_gradient {
        // Inverse of reader parse_gradation: type/angle attributes + color children.
        let _ = write!(
            out,
            r##"<hc:fillBrush><hc:gradation type="{}" angle="{}" centerX="{}" centerY="{}" step="{}" colorNum="{}" stepCenter="50" alpha="0">"##,
            if gr.radial { "RADIAL" } else { "LINEAR" },
            gr.angle_deg.round() as i32,
            gr.center_x,
            gr.center_y,
            gr.step,
            gr.stops.len(),
        );
        for (_, c) in &gr.stops {
            let _ = write!(out, r##"<hc:color value="{}"/>"##, color_hex(*c));
        }
        out.push_str("</hc:gradation></hc:fillBrush>");
    } else if s.fill != 0xFFFF_FFFF {
        let _ = write!(
            out,
            r##"<hc:fillBrush><hc:winBrush faceColor="{}" hatchColor="#000000" alpha="0"/></hc:fillBrush>"##,
            color_hex(s.fill),
        );
    }
    // shadow (type=NONE) is also a required element (measured on genuine files).
    out.push_str(r##"<hp:shadow type="NONE" color="#B2B2B2" offsetX="0" offsetY="0" alpha="0"/>"##);
    if let Some(lists) = text {
        // The read text margins (rule B19, #672): HWPX `ShapeGeom.text_margins`, else the HWP5
        // text LIST_HEADER @8/@10/@12/@14 the renderer honors, else the standard 283.
        let margins = s
            .text_margins
            .or_else(|| hwp5_list_text_margins(lists))
            .unwrap_or(DEFAULT_TEXT_MARGINS);
        let align = vert_align_name(s.text_vert_align.unwrap_or(1));
        write_draw_text(out, doc, lists, ids, bins, sz.0, margins, align, report);
    }
    // Geometry points come after drawText (genuine order). Rect/Ellipse use bbox corners pt0~3.
    // Without these points Hangul does not know the shape outline and does not render it (cause of blank pages).
    match s.kind {
        ShapeKind::Line => {
            let (p0, p1) = if s.points.len() >= 2 {
                (s.points[0], s.points[1])
            } else {
                ((0, 0), (s.w, s.h))
            };
            let _ = write!(
                out,
                r##"<hc:startPt x="{}" y="{}"/><hc:endPt x="{}" y="{}"/>"##,
                p0.0, p0.1, p1.0, p1.1,
            );
        }
        // Hangul saves a polygon as repeated `hc:pt` (#879).
        ShapeKind::Polygon => {
            for (px, py) in &s.points {
                let _ = write!(out, r##"<hc:pt x="{px}" y="{py}"/>"##);
            }
        }
        ShapeKind::Curve => {
            for (pi, (px, py)) in s.points.iter().enumerate() {
                let _ = write!(out, r##"<hc:pt{pi} x="{px}" y="{py}"/>"##);
            }
        }
        ShapeKind::Rect => {
            // Rectangles use bbox corners pt0~3 (measured on genuine files).
            let (w, h) = (sz.0, sz.1);
            let _ = write!(
                out,
                r##"<hc:pt0 x="0" y="0"/><hc:pt1 x="{w}" y="0"/><hc:pt2 x="{w}" y="{h}"/><hc:pt3 x="0" y="{h}"/>"##,
            );
        }
        ShapeKind::Ellipse => {
            // Ellipses use center + axis endpoints + arc angles (measured, not pt0~3). Full ellipse, so start/end=0.
            let (w, h) = (sz.0, sz.1);
            let (cx, cy) = (w / 2, h / 2);
            let _ = write!(
                out,
                r##"<hc:center x="{cx}" y="{cy}"/><hc:ax1 x="{w}" y="{cy}"/><hc:ax2 x="{cx}" y="0"/><hc:start1 x="0" y="0"/><hc:end1 x="0" y="0"/><hc:start2 x="0" y="0"/><hc:end2 x="0" y="0"/>"##,
            );
        }
        ShapeKind::Arc => {
            // Arcs use center + two axis endpoints (measured). Use the parsed three points (center, ax1, ax2), else approximate from bbox.
            if s.points.len() >= 3 {
                let (c, a1, a2) = (s.points[0], s.points[1], s.points[2]);
                let _ = write!(
                    out,
                    r##"<hc:center x="{}" y="{}"/><hc:ax1 x="{}" y="{}"/><hc:ax2 x="{}" y="{}"/>"##,
                    c.0, c.1, a1.0, a1.1, a2.0, a2.1,
                );
            } else {
                let (w, h) = (sz.0, sz.1);
                let _ = write!(
                    out,
                    r##"<hc:center x="0" y="0"/><hc:ax1 x="0" y="{h}"/><hc:ax2 x="{w}" y="0"/>"##,
                );
            }
        }
    }
    let Some(pos_xml) = pos_xml else {
        let _ = write!(out, "</hp:{el}>");
        return;
    };
    let _ = write!(
        out,
        r##"<hp:sz width="{}" widthRelTo="ABSOLUTE" height="{}" heightRelTo="ABSOLUTE" protect="0"/>{pos_xml}<hp:outMargin left="0" right="0" top="0" bottom="0"/>"##,
        sz.0, sz.1,
    );
    if let Some(caption) = caption {
        write_caption(out, doc, caption, i64::from(sz.0), ids, bins, report);
    }
    if let Some(description) = s.description.as_deref().filter(|value| !value.is_empty()) {
        let _ = write!(
            out,
            "<hp:shapeComment>{}</hp:shapeComment>",
            esc(description)
        );
    }
    let _ = write!(out, "</hp:{el}>");
}

/// Emit an hwp5-origin gso. With text, a text box (`<hp:rect>`+drawText, border/fill restored from
/// the first SHAPE_COMPONENT shape style), otherwise the decorative shapes as shape elements.
/// Geometry/placement from the gso common header + shapes_from_raw (verified against real pairs). Shape parse failure drops with a warning.
#[allow(clippy::too_many_arguments)]
fn write_gso(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let Some((attr, voff, hoff, w, h, zorder)) = parse_gso_header(&g.data) else {
        report.loss(
            PreservationCode::GsoHeaderUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            1,
        );
        return;
    };
    let shapes = hwp_convert::gso::shapes_from_raw(&g.raw_children);
    let has_text = !g.paragraph_lists.is_empty();
    if has_text {
        // Text box: one rect + the first shape's border/fill style (no border if absent).
        let style = shapes.first();
        let rect = hwp_model::ShapeGeom {
            placement: None,
            kind: ShapeKind::Rect,
            x: 0,
            y: 0,
            w,
            h,
            points: Vec::new(),
            fill: style.map_or(0xFFFF_FFFF, |s| s.fill),
            fill_gradient: style.and_then(|s| s.fill_gradient.clone()),
            border_color: style.map_or(0xFFFF_FFFF, |s| s.border_color),
            border_width: style.map_or(0, |s| s.border_width),
            round_ratio: style.map_or(0, |s| s.round_ratio),
            border_style: style.map_or(0, |s| s.border_style),
            arrow_start: 0,
            arrow_end: 0,
            anchored: attr & 1 != 0,
            description: parse_gso_description(&g.data),
            image_fill_dropped: style.is_some_and(|s| s.image_fill_dropped),
            text_margins: None,
            text_vert_align: None,
        };
        let pos = gso_pos_xml(attr, voff, hoff);
        write_shape_element(
            out,
            doc,
            &rect,
            ids,
            bins,
            (w, h),
            Some(&pos),
            zorder * Z_SCALE,
            Some(&g.paragraph_lists),
            g.caption.as_ref(),
            preserve_linesegs,
            report,
        );
    } else if shapes.is_empty() {
        report.loss(
            PreservationCode::GsoShapeUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            1,
        );
    } else {
        // Decorative shapes: one element per shape. Placement = gso offset + shape offset within the box.
        // ★Group shapes (donut = gray + white hole etc., multiple shapes in one gso) sharing the gso z-order
        // collide in z, so Hangul draws only one and skips the rest (cause of the unrendered donut, hardware-confirmed).
        // Scale the whole z by Z_SCALE and add the shape index to make it unique (relative order preserved).
        let common_description = parse_gso_description(&g.data);
        for (i, s) in shapes.iter().enumerate() {
            let mut described_shape;
            let shape = if i == 0 && s.description.is_none() && common_description.is_some() {
                described_shape = s.clone();
                described_shape.description.clone_from(&common_description);
                &described_shape
            } else {
                s
            };
            let pos = gso_pos_xml(attr, voff.saturating_add(s.y), hoff.saturating_add(s.x));
            write_shape_element(
                out,
                doc,
                shape,
                ids,
                bins,
                (s.w.max(1), s.h.max(1)),
                Some(&pos),
                zorder * Z_SCALE + i as i32,
                None,
                (i == 0).then_some(g.caption.as_ref()).flatten(),
                preserve_linesegs,
                report,
            );
        }
    }
}

/// gso z-order scale factor. Gives shapes within a group unique z (base*Z_SCALE+index) while preserving
/// relative order between gsos. Headroom for shapes per gso (<64) avoids collisions with neighboring gsos.
const Z_SCALE: i32 = 64;

/// hwpx-origin structured shape (ShapeGeom) to OWPML element (inverse of reader `collect_shape`).
/// Text (paragraph_lists) is attached to the first shape as drawText. ShapeGeom does not keep placement
/// (relTo etc.), so approximate with PAPER absolute coordinates (the reader round-trips x/y via pos offsets).
#[allow(clippy::too_many_arguments)]
fn write_ir_shapes(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    for (i, s) in g.gso_shapes.iter().enumerate() {
        // If anchored like a char, use the genuine inline convention (PARA/COLUMN), else PAPER absolute coordinates.
        let (treat, vrel, hrel) = if s.anchored {
            (1, "PARA", "COLUMN")
        } else {
            (0, "PAPER", "PAPER")
        };
        let pos = format!(
            r##"<hp:pos treatAsChar="{treat}" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="{vrel}" horzRelTo="{hrel}" vertAlign="TOP" horzAlign="LEFT" vertOffset="{}" horzOffset="{}"/>"##,
            pos_offset(s.y),
            pos_offset(s.x),
        );
        let text = (i == 0).then_some(g.paragraph_lists.as_slice());
        // hwpx-origin ShapeGeom has no z-order, so assign increasing values in shape order (better than all 0).
        write_shape_element(
            out,
            doc,
            s,
            ids,
            bins,
            (s.w, s.h),
            Some(&pos),
            i as i32,
            text,
            (i == 0).then_some(g.caption.as_ref()).flatten(),
            preserve_linesegs,
            report,
        );
    }
}

/// Writes a group whose children the model describes completely ([`ContainerBox::authored`]) as
/// `hp:container`, in the form Hangul saves (#879).
///
/// [`ContainerBox::authored`]: hwp_model::ContainerBox::authored
#[allow(clippy::too_many_arguments)]
fn write_group(
    out: &mut String,
    doc: &Document,
    g: &GenericControl,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let Some(group) = &g.container_box else {
        return;
    };
    let _ = write!(
        out,
        r##"<hp:container id="{}" zOrder="0" numberingType="PICTURE" textWrap="TOP_AND_BOTTOM" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{}">"##,
        ids.object(None),
        ids.object(None),
    );
    write_obj_scaffold(out, group.w, group.h, 0, 0, None);
    // A child holds one `hp:drawText`, so a list without a child of its own has no place.
    let owners = g.text_owners();
    let mut unplaced = g.paragraph_lists.len();
    for (i, child) in g.gso_shapes.iter().enumerate() {
        let text = owners
            .iter()
            .position(|owner| *owner == Some(i))
            .map(|list| std::slice::from_ref(&g.paragraph_lists[list]));
        unplaced -= usize::from(text.is_some());
        write_shape_element(
            out,
            doc,
            child,
            ids,
            bins,
            (child.w, child.h),
            None,
            0,
            text,
            None,
            preserve_linesegs,
            report,
        );
    }
    if unplaced > 0 {
        report.loss(
            PreservationCode::GsoShapeUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            unplaced,
        );
    }
    let (treat, overlap, vrel, hrel) = if group.anchored {
        (1, 0, "PARA", "COLUMN")
    } else {
        (0, 1, "PAPER", "PAPER")
    };
    let _ = write!(
        out,
        r##"<hp:sz width="{}" widthRelTo="ABSOLUTE" height="{}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="{treat}" affectLSpacing="0" flowWithText="{treat}" allowOverlap="{overlap}" holdAnchorAndSO="0" vertRelTo="{vrel}" horzRelTo="{hrel}" vertAlign="TOP" horzAlign="LEFT" vertOffset="{}" horzOffset="{}"/><hp:outMargin left="0" right="0" top="0" bottom="0"/>"##,
        group.w,
        group.h,
        pos_offset(group.y),
        pos_offset(group.x),
    );
    if let Some(caption) = &g.caption {
        write_caption(out, doc, caption, i64::from(group.w), ids, bins, report);
    }
    if let Some(description) = group.description.as_deref().filter(|d| !d.is_empty()) {
        let _ = write!(
            out,
            "<hp:shapeComment>{}</hp:shapeComment>",
            esc(description)
        );
    }
    out.push_str("</hp:container>");
}

/// The table width `write_table` stores in `hp:sz` (and gives an unknown caption `lastWidth`):
/// a positive placement width, otherwise the grid total, the sum over columns of the widest
/// single-span cell (#836).
pub fn written_table_width(table: &Table) -> i64 {
    if let Some(width) = table.placement.as_ref().map(|p| p.width).filter(|&w| w > 0) {
        return i64::from(width);
    }
    let cols = table.cols.max(1) as usize;
    let mut col_w = vec![0i64; cols];
    for cell in &table.cells {
        let c = cell.col as usize;
        if cell.col_span == 1 && c < cols {
            col_w[c] = col_w[c].max(i64::from(cell.width.0));
        }
    }
    col_w.iter().sum()
}

/// The `hp:sz` height the HWPX writer stores for `table` (#895): a positive placement height, or
/// otherwise (no placement, or a stored height of zero or less) the sum, per row, of the tallest
/// cell that spans only that row. This is the one place the rule lives: `write_table` writes it,
/// the edit read-back comparison projects an expected zero height through it, and the covered-row
/// projection (#877) uses it for a table whose rows it collapses.
pub fn written_table_height(table: &Table) -> i64 {
    if let Some(height) = table
        .placement
        .as_ref()
        .map(|p| p.height)
        .filter(|&h| h > 0)
    {
        return i64::from(height);
    }
    let rows = table.rows.max(1) as usize;
    let mut row_h = vec![0i64; rows];
    for cell in &table.cells {
        let r = cell.row as usize;
        if cell.row_span == 1 && r < rows {
            row_h[r] = row_h[r].max(i64::from(cell.height.0));
        }
    }
    row_h.iter().sum()
}

/// The `lastWidth` the HWPX writer stores for `caption` on an object `object_width` wide: the
/// caption's own value, or the object width when the model leaves it unknown (zero), as
/// generated captions do. Shared with the read-back comparison (#836), which treats a stored
/// value equal to the object width as that generated default.
pub fn written_caption_last_width(caption: &Caption, object_width: i64) -> u32 {
    if caption.last_width > 0 {
        caption.last_width
    } else {
        object_width.clamp(0, i64::from(u32::MAX)) as u32
    }
}

/// Writes `<hp:caption>` after `sz`/`pos`/`outMargin`, matching hwpxlib
/// CaptionWriter/ShapeObjectWriter. Tables place it before `inMargin`/`tr`,
/// while pictures and shapes place it before `shapeComment`.
/// `lastWidth` is the maximum text extent (object width in table 72); when
/// unknown (zero), the object width is used.
#[allow(clippy::too_many_arguments)]
fn write_caption(
    out: &mut String,
    doc: &Document,
    caption: &Caption,
    obj_width: i64,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    report: &mut WriteReport,
) {
    let side = match caption.side {
        CaptionSide::Left => "LEFT",
        CaptionSide::Right => "RIGHT",
        CaptionSide::Top => "TOP",
        CaptionSide::Bottom => "BOTTOM",
    };
    let full = u8::from(caption.width.is_none());
    let width = caption.width.unwrap_or(0);
    let last = written_caption_last_width(caption, obj_width);
    let text_dir = match caption.direction {
        CaptionDirection::Horizontal => "HORIZONTAL",
        CaptionDirection::Vertical => "VERTICAL",
    };
    let _ = write!(
        out,
        r##"<hp:caption side="{side}" fullSz="{full}" width="{width}" gap="{}" lastWidth="{last}"><hp:subList id="" textDirection="{text_dir}" lineWrap="BREAK" vertAlign="TOP" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
        caption.gap,
    );
    for para in &caption.paragraphs {
        write_paragraph(out, doc, para, ids, bins, false, true, report);
    }
    out.push_str("</hp:subList></hp:caption>");
}

#[allow(clippy::too_many_arguments)]
fn write_table(
    out: &mut String,
    doc: &Document,
    table: &Table,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    // Table cell line layout is always emitted regardless of the global option (see below). The
    // parameter stays for signature symmetry with other write_* functions.
    _preserve_linesegs: bool,
    report: &mut WriteReport,
) {
    let m = table.inner_margins;
    // Table object attribute (attr, Table 75): bits0-1=split at page boundary (NONE=0/TABLE=1/CELL=2),
    // bit2=repeat header row, bit3=no auto width adjustment. Emit the source (hwp5/hwpx origin) value
    // as-is. Hardcoding (CELL/1/0) would force even "no split (0)" tables to CELL and break
    // fidelity. Only synthetic tables (md/synth origin, common_data and placement both empty,
    // attr=0) fall back to the genuine default (CELL + header repeat).
    let synthesized = table.common_data.is_empty() && table.placement.is_none();
    let (page_break, repeat_header, no_adjust) = if synthesized {
        ("CELL", 1u32, 0u32)
    } else {
        let pb = match table.attr & 0b11 {
            1 => "TABLE",
            2 => "CELL",
            _ => "NONE",
        };
        (pb, (table.attr >> 2) & 1, (table.attr >> 3) & 1)
    };
    // Placement inheritance (GsoPlacement): hwp5/hwpx origins carry the source object common attributes.
    // Only treatAsChar=0 (floating) tables split across pages. treatAsChar=1 (like a char) is placed
    // as "one char", cannot split, and runs past the bottom (confirmed against ground truth, the real GE-8 cause).
    // sz also keeps the source object width/height (recomputing from row heights overshoots for page-spanning tables).
    // Only synthetic tables (md/synth, placement=None) fall back to inline defaults and recomputation.
    let pl = table.placement.as_ref();
    let sz_w = written_table_width(table);
    let sz_h = written_table_height(table);
    let treat_as_char = pl.map_or(1, |p| u32::from(p.treat_as_char));
    let affect_lspacing = pl.map_or(0, |p| u32::from(p.affect_line_spacing));
    let flow_with_text = pl.map_or(1, |p| u32::from(p.flow_with_text));
    let vert_rel = pl.map_or("PARA", |p| vert_rel_to_name(p.vert_rel_to));
    let horz_rel = pl.map_or("PARA", |p| horz_rel_to_name(p.horz_rel_to));
    let vert_align = pl.map_or("TOP", |p| vert_align_name(p.vert_align));
    let horz_align = pl.map_or("LEFT", |p| horz_align_name(p.horz_align));
    let vert_offset = pos_offset(pl.map_or(0, |p| p.vert_offset));
    let horz_offset = pos_offset(pl.map_or(0, |p| p.horz_offset));
    // zOrder and outMargin also inherit source values (fixtures measured: zOrder 0~10, outMargin 141.
    // Constants would skew stacking order and outer margin from the source). Synthetic tables keep the old defaults.
    let z_order = pl.map_or(0, |p| p.z_order);
    let om = pl.map_or([283u16; 4], |p| p.out_margins);
    // Floating tables (treatAsChar=0) use allowOverlap=1, the same value as gso_pos_xml's genuine measured rule
    // (:1352). Giving 0 to a floating object sometimes makes Hangul fail to place it.
    let allow_overlap = u32::from(treat_as_char == 0);
    // The table's text wrap from its placement; a placement-free table keeps the genuine
    // default the writer previously hardcoded (#802). An HWP5 code with no HWPX name
    // is written as TOP_AND_BOTTOM and reported, like pictures (#802).
    if matches!(
        pl.map(|p| p.text_wrap),
        Some(hwp_model::TextWrap::Hwp5Code(_))
    ) {
        report.loss(
            PreservationCode::TextWrapUnrepresentable,
            PreservationResourceKind::Control,
            PreservationDisposition::Unrepresentable,
            1,
        );
    }
    let text_wrap = pl.map_or("TOP_AND_BOTTOM", |p| wrap_name(p.text_wrap));
    let _ = write!(
        out,
        r##"<hp:tbl id="{}" zOrder="{z_order}" numberingType="TABLE" textWrap="{text_wrap}" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" pageBreak="{page_break}" repeatHeader="{repeat_header}" rowCnt="{}" colCnt="{}" cellSpacing="{}" borderFillIDRef="{}" noAdjust="{no_adjust}"><hp:sz width="{sz_w}" widthRelTo="ABSOLUTE" height="{sz_h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="{treat_as_char}" affectLSpacing="{affect_lspacing}" flowWithText="{flow_with_text}" allowOverlap="{allow_overlap}" holdAnchorAndSO="0" vertRelTo="{vert_rel}" horzRelTo="{horz_rel}" vertAlign="{vert_align}" horzAlign="{horz_align}" vertOffset="{vert_offset}" horzOffset="{horz_offset}"/><hp:outMargin left="{}" right="{}" top="{}" bottom="{}"/>"##,
        ids.object(hwp_model::table_instance_id(table)),
        table.rows,
        table.cols,
        table.cell_spacing,
        table.border_fill.0.max(1),
        om[0],
        om[1],
        om[2],
        om[3],
    );
    // hwpxlib TableWriter orders caption after outMargin and before inMargin.
    if let Some(caption) = &table.caption {
        write_caption(out, doc, caption, sz_w, ids, bins, report);
    }
    let _ = write!(
        out,
        r##"<hp:inMargin left="{}" right="{}" top="{}" bottom="{}"/>"##,
        margin_attr(m[0]),
        margin_attr(m[1]),
        margin_attr(m[2]),
        margin_attr(m[3]),
    );

    // Group by row (cells are kept in row-major order)
    let mut by_row: BTreeMap<u16, Vec<&Cell>> = BTreeMap::new();
    for cell in &table.cells {
        by_row.entry(cell.row).or_default().push(cell);
    }
    for (_, cells) in by_row {
        out.push_str("<hp:tr>");
        for cell in cells {
            let header = u8::from(cell.is_header());
            let has_margin = u8::from(cell.has_own_margin());
            let vert_align = match cell.vert_align() {
                1 => "CENTER",
                2 => "BOTTOM",
                _ => "TOP",
            };
            let _ = write!(
                out,
                r##"<hp:tc name="" header="{header}" hasMargin="{has_margin}" protect="0" editable="0" dirty="0" borderFillIDRef="{}"><hp:subList id="" textDirection="HORIZONTAL" lineWrap="BREAK" vertAlign="{vert_align}" linkListIDRef="0" linkListNextIDRef="0" textWidth="0" textHeight="0" hasTextRef="0" hasNumRef="0">"##,
                cell.border_fill.0.max(1),
            );
            for para in &cell.paragraphs {
                // Table cell paragraphs always emit linesegarray (measured on genuine files: both Hangul's own
                // hwp-to-hwpx conversion and genuine hwpx store line layout for 100% of table cells). For Hangul
                // to split a long page-spanning table inside a cell, it needs each line's vertical position (vertpos).
                // Without it the cell is treated as atomic and overflows the page bottom and gets
                // clipped (GE-8 hardware defect). The guard inside write_paragraph emits only when line_segs
                // exist, so paragraphs whose layout was cleared by edits (edit.rs clears it) or md-origin ones
                // (no layout) are naturally empty, with no risk of a "tampered" warning.
                write_paragraph(out, doc, para, ids, bins, false, true, report);
            }
            let cm = cell.margins;
            let _ = write!(
                out,
                r##"</hp:subList><hp:cellAddr colAddr="{}" rowAddr="{}"/><hp:cellSpan colSpan="{}" rowSpan="{}"/><hp:cellSz width="{}" height="{}"/><hp:cellMargin left="{}" right="{}" top="{}" bottom="{}"/></hp:tc>"##,
                cell.col,
                cell.row,
                cell.col_span,
                cell.row_span,
                cell.width.0,
                cell.height.0,
                margin_attr(cm[0]),
                margin_attr(cm[1]),
                margin_attr(cm[2]),
                margin_attr(cm[3]),
            );
        }
        out.push_str("</hp:tr>");
    }
    out.push_str("</hp:tbl>");
}

fn write_picture(
    out: &mut String,
    doc: &Document,
    pic: &Picture,
    ids: &mut IdSeq,
    bins: &mut BinCollector,
    report: &mut WriteReport,
) {
    let Some(item) = bins.register(doc, &pic.bin_ref) else {
        report.loss(
            PreservationCode::BinaryAssetRemoved,
            PreservationResourceKind::BinaryAsset,
            PreservationDisposition::Removed,
            1,
        );
        return;
    };
    let (w, h) = (pic.width.0.max(1), pic.height.0.max(1));
    let id = ids.object(hwp_model::picture_instance_id(pic));
    // Floating (in front of text) pictures: objects that must overlap the body, e.g. seals (treatAsChar=0).
    // Inline (treatAsChar=1) stays as measured on genuine files (logo hp:pic in A1_work_report).
    // Only floating pictures get overlap attributes: textWrap=IN_FRONT_OF_TEXT +
    // flowWithText=0 + allowOverlap=1 (measured combination on floating shapes in genuine 테스트2 and 도형정답지2).
    // SQUARE+allowOverlap=0 (old behavior) makes Hangul push the body away so nothing overlaps (D1 defect).
    // Position is paragraph-relative (vertRelTo/horzRelTo=PARA) and reflects the pic's vertical/horizontal
    // offsets and z-order (emits the values insert_seal computed above the anchor as-is).
    let description = pic
        .description
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format!("<hp:shapeComment>{}</hp:shapeComment>", esc(value)))
        .unwrap_or_default();
    // hwpxlib ShapeObjectWriter orders caption after outMargin and before shapeComment.
    let caption_xml = pic
        .caption
        .as_ref()
        .map(|c| {
            let mut s = String::new();
            write_caption(&mut s, doc, c, i64::from(w), ids, bins, report);
            s
        })
        .unwrap_or_default();
    // GG-15: preserve parsed transform and adjustment properties instead of
    // replacing them with the old constants.
    let (flip_h, flip_v) = (pic.flip & 1, (pic.flip >> 1) & 1);
    let angle = pic.rotation.unwrap_or(0.0).round() as i32;
    let brightness = pic.brightness.clamp(-100, 100);
    let contrast = pic.contrast.clamp(-100, 100);
    let [cl, ct, cr, cb] = pic
        .crop
        .map(|c| [c[0] as i32, c[1] as i32, c[2] as i32, c[3] as i32])
        .unwrap_or([0, 0, w, h]);
    if let Some(placement) = &pic.placement
        && let Some(expected) = placement.picture_settings
        && (pic.treat_as_char || !placement.supports_picture_settings())
    {
        let mut written = hwp_model::control::PicturePositionSettings::default();
        if pic.treat_as_char {
            written.flow_with_text = true;
            written.allow_overlap = false;
        }
        report.picture_settings_losses(expected, Some(written));
    }
    if pic.treat_as_char {
        // Inline pictures also keep the source z-order (genuine sources carry nonzero zOrder even on
        // inline pictures, and flattening to 0 breaks round-trip semantic verification).
        let zorder = pic.z_order;
        let _ = write!(
            out,
            r##"<hp:pic id="{id}" zOrder="{zorder}" numberingType="PICTURE" textWrap="SQUARE" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="{w}" height="{h}"/><hp:curSz width="{w}" height="{h}"/><hp:flip horizontal="{flip_h}" vertical="{flip_v}"/><hp:rotationInfo angle="{angle}" centerX="{}" centerY="{}" rotateimage="1"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo><hc:img binaryItemIDRef="{item}" bright="{}" contrast="{}" effect="REAL_PIC" alpha="0"/><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="{w}" y="0"/><hc:pt2 x="{w}" y="{h}"/><hc:pt3 x="0" y="{h}"/></hp:imgRect><hp:imgClip left="{cl}" right="{cr}" top="{ct}" bottom="{cb}"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="{w}" dimheight="{h}"/><hp:sz width="{w}" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="1" affectLSpacing="0" flowWithText="1" allowOverlap="0" holdAnchorAndSO="0" vertRelTo="PARA" horzRelTo="PARA" vertAlign="TOP" horzAlign="LEFT" vertOffset="0" horzOffset="0"/><hp:outMargin left="0" right="0" top="0" bottom="0"/>{caption_xml}{description}</hp:pic>"##,
            w / 2,
            h / 2,
            brightness,
            contrast,
        );
    } else {
        let (voff, hoff, zorder) = (
            pos_offset(pic.vert_offset),
            pos_offset(pic.horz_offset),
            pic.z_order,
        );
        // Rule B20 (#633): keep the source relations; PARA/PARA TOP/LEFT when none were read.
        let placement = pic.placement.clone().unwrap_or(hwp_model::GsoPlacement {
            vert_rel_to: 2,
            horz_rel_to: 3,
            ..Default::default()
        });
        // No placement keeps the writer's IN_FRONT_OF_TEXT stamp convention (rule B20, #633).
        // An HWP5 wrap code with no measured meaning gets that stamp too and is reported,
        // except our own placement-less HWP5 default, which main wrote the same way.
        if hwp5_wrap_loss(pic) {
            report.loss(
                PreservationCode::TextWrapUnrepresentable,
                PreservationResourceKind::Control,
                PreservationDisposition::Unrepresentable,
                1,
            );
        }
        let wrap = match pic.placement.as_ref().map(|p| p.text_wrap) {
            Some(hwp_model::TextWrap::Square) => "SQUARE",
            Some(hwp_model::TextWrap::Tight) => "TIGHT",
            Some(hwp_model::TextWrap::Through) => "THROUGH",
            Some(hwp_model::TextWrap::TopAndBottom) => "TOP_AND_BOTTOM",
            Some(hwp_model::TextWrap::BehindText) => "BEHIND_TEXT",
            Some(hwp_model::TextWrap::Hwp5Code(_) | hwp_model::TextWrap::InFrontOfText) | None => {
                "IN_FRONT_OF_TEXT"
            }
        };
        let (vrel, hrel, valign, halign) = (
            vert_rel_to_name(placement.vert_rel_to),
            horz_rel_to_name(placement.horz_rel_to),
            vert_align_name(placement.vert_align),
            horz_align_name(placement.horz_align),
        );
        let settings = placement
            .picture_settings
            .filter(|_| placement.supports_picture_settings())
            .unwrap_or_default();
        let affect = u8::from(settings.affect_line_spacing);
        let flow = u8::from(settings.flow_with_text);
        let overlap = u8::from(settings.allow_overlap);
        let hold = u8::from(settings.hold_anchor);
        let [left, right, top, bottom] = settings.out_margins;
        let _ = write!(
            out,
            r##"<hp:pic id="{id}" zOrder="{zorder}" numberingType="PICTURE" textWrap="{wrap}" textFlow="BOTH_SIDES" lock="0" dropcapstyle="None" href="" groupLevel="0" instid="{id}" reverse="0"><hp:offset x="0" y="0"/><hp:orgSz width="{w}" height="{h}"/><hp:curSz width="{w}" height="{h}"/><hp:flip horizontal="{flip_h}" vertical="{flip_v}"/><hp:rotationInfo angle="{angle}" centerX="{}" centerY="{}" rotateimage="1"/><hp:renderingInfo><hc:transMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:scaMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/><hc:rotMatrix e1="1" e2="0" e3="0" e4="0" e5="1" e6="0"/></hp:renderingInfo><hc:img binaryItemIDRef="{item}" bright="{}" contrast="{}" effect="REAL_PIC" alpha="0"/><hp:imgRect><hc:pt0 x="0" y="0"/><hc:pt1 x="{w}" y="0"/><hc:pt2 x="{w}" y="{h}"/><hc:pt3 x="0" y="{h}"/></hp:imgRect><hp:imgClip left="{cl}" right="{cr}" top="{ct}" bottom="{cb}"/><hp:inMargin left="0" right="0" top="0" bottom="0"/><hp:imgDim dimwidth="{w}" dimheight="{h}"/><hp:sz width="{w}" widthRelTo="ABSOLUTE" height="{h}" heightRelTo="ABSOLUTE" protect="0"/><hp:pos treatAsChar="0" affectLSpacing="{affect}" flowWithText="{flow}" allowOverlap="{overlap}" holdAnchorAndSO="{hold}" vertRelTo="{vrel}" horzRelTo="{hrel}" vertAlign="{valign}" horzAlign="{halign}" vertOffset="{voff}" horzOffset="{hoff}"/><hp:outMargin left="{left}" right="{right}" top="{top}" bottom="{bottom}"/>{caption_xml}{description}</hp:pic>"##,
            w / 2,
            h / 2,
            brightness,
            contrast,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::memo::{LIST_HEADER_TAG, MEMO_LIST_TAG, PARA_HEADER_TAG};
    use hwp_model::opaque::OpaqueRecord;

    fn hwp5_memo_with_hyphen_body() -> Document {
        let mut doc = hwp_convert::from_markdown("Anchor");
        doc.meta.source_format = "hwp5".into();
        hwp_convert::edit::add_memo(
            &mut doc,
            0,
            &hwp_convert::edit::MemoAnchor {
                para: 0,
                start: 16,
                end: 17,
            },
            "Tester",
            Some(1),
            &["-".into()],
        )
        .unwrap();
        let para = doc.sections[0].paragraphs.last_mut().unwrap();
        let memo = para
            .controls
            .iter_mut()
            .find_map(|control| match control {
                Control::Generic(g) if hwp_model::memo::is_memo_anchor(g) => Some(g),
                _ => None,
            })
            .unwrap();
        memo.paragraph_lists.clear();
        let record = |tag, data| OpaqueRecord {
            tag,
            data,
            children: Vec::new(),
        };
        para.extras.extend([
            record(MEMO_LIST_TAG, 1u32.to_le_bytes().to_vec()),
            record(LIST_HEADER_TAG, 1u16.to_le_bytes().to_vec()),
            OpaqueRecord {
                tag: PARA_HEADER_TAG,
                data: vec![0; 24],
                children: vec![record(hwp_model::memo::PARA_TEXT_TAG, vec![24, 0, 13, 0])],
            },
        ]);
        doc
    }

    #[test]
    fn hwpx_writer_keeps_a_control_only_memo_body() {
        let mut doc = hwp5_memo_with_hyphen_body();
        let xml = write_section_with_report(
            &doc,
            &doc.sections[0],
            false,
            &mut BinCollector::default(),
            &mut WriteReport::new(),
        );
        let (section, _) = crate::read::section::parse_section(&xml).unwrap();
        doc.sections = vec![section];
        assert_eq!(hwp_model::memo::memos(&doc)[0].body, ["-"]);
    }

    #[test]
    fn hwpx_projection_refuses_an_hwp5_memo_without_a_local_end() {
        for across_paragraphs in [true, false] {
            let mut doc = hwp5_memo_with_hyphen_body();
            let section = &mut doc.sections[0];
            let para = &mut section.paragraphs[0];
            let end_at = para
                .chars
                .iter()
                .position(|ch| matches!(ch, HwpChar::InlineCtrl { code: 4, .. }))
                .unwrap();
            let end = para.chars.remove(end_at);
            if across_paragraphs {
                let extras = std::mem::take(&mut para.extras);
                section.paragraphs.push(Paragraph {
                    chars: vec![end, HwpChar::Text('B')],
                    extras,
                    ..Paragraph::default()
                });
            }
            let xml = write_section_with_report(
                &doc,
                &doc.sections[0],
                false,
                &mut BinCollector::default(),
                &mut WriteReport::new(),
            );
            assert!(
                !xml.contains("<hp:fieldBegin") && !xml.contains("<hp:fieldEnd"),
                "missing paragraph-local end must drop both markers, across_paragraphs={across_paragraphs}",
            );
            let (section, _) = crate::read::section::parse_section(&xml).unwrap();
            assert_eq!(section.paragraphs[0].own_text(), "Anchor");
            if across_paragraphs {
                assert_eq!(section.paragraphs[1].own_text(), "B");
            }
        }
    }

    #[test]
    fn hwpx_writer_keeps_a_paragraph_with_only_a_nonbreaking_space() {
        let mut doc = hwp_convert::from_markdown("First\n\nSecond");
        doc.sections[0].paragraphs[1].chars = vec![HwpChar::CharCtrl(30)];
        let xml = write_section_with_report(
            &doc,
            &doc.sections[0],
            false,
            &mut BinCollector::default(),
            &mut WriteReport::new(),
        );
        let (section, _) = crate::read::section::parse_section(&xml).unwrap();
        assert_eq!(section.paragraphs[1].own_text(), " ");
    }

    #[test]
    fn hwpx_projection_refuses_a_truncated_native_memo_body() {
        let record = |tag, data| OpaqueRecord {
            tag,
            data,
            children: Vec::new(),
        };
        let section = Section {
            paragraphs: vec![Paragraph {
                extras: vec![
                    record(MEMO_LIST_TAG, 1u32.to_le_bytes().to_vec()),
                    record(LIST_HEADER_TAG, 2u16.to_le_bytes().to_vec()),
                    record(PARA_HEADER_TAG, vec![0; 24]),
                ],
                ..Paragraph::default()
            }],
            ..Section::default()
        };
        assert!(
            project_hwp5_memos(&section).is_none(),
            "the single available paragraph cannot stand for a two-paragraph memo"
        );
    }

    /// #672: a note number is written with its kind, number and format (the shape Hancom saved
    /// for `issue-672/notes-c.hwpx`), so it survives a re-read. A page number keeps the standard
    /// form.
    #[test]
    fn auto_num_xml_writes_note_numbers_with_their_format() {
        let footnote2 = [0x31, 0x10, 0, 0, 2, 0, 0, 0, 0x28, 0, 0x29, 0];
        assert_eq!(
            auto_num_xml(&footnote2),
            r##"<hp:ctrl><hp:autoNum num="2" numType="FOOTNOTE"><hp:autoNumFormat type="ROMAN_SMALL" userChar="" prefixChar="(" suffixChar=")" supscript="1"/></hp:autoNum></hp:ctrl>"##
        );
        let page = [0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0];
        let standard = r##"<hp:ctrl><hp:autoNum numType="PAGE"/></hp:ctrl>"##;
        assert_eq!(auto_num_xml(&page), standard);
        assert_eq!(auto_num_xml(&[]), standard);
        // A kind with no Hancom bytes (6 and above) keeps the old output (#675, #600, #831).
        let unknown = [0x06, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(auto_num_xml(&unknown), standard);
    }

    /// #600 GE-6: figure and table caption numbers write the one shape measured in genuine
    /// Hancom files, from the genuine atno payloads.
    #[test]
    fn auto_num_xml_writes_picture_and_table_numbers() {
        // #831: an equation number (kind 5) in the same shape as figures and tables.
        assert_eq!(
            auto_num_xml(&[0x05, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]),
            r##"<hp:ctrl><hp:autoNum num="1" numType="EQUATION"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar="" supscript="0"/></hp:autoNum></hp:ctrl>"##
        );
        assert_eq!(
            auto_num_xml(&[0x03, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0]),
            r##"<hp:ctrl><hp:autoNum num="7" numType="PICTURE"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar="" supscript="0"/></hp:autoNum></hp:ctrl>"##
        );
        assert_eq!(
            auto_num_xml(&[0x04, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0]),
            r##"<hp:ctrl><hp:autoNum num="4" numType="TABLE"><hp:autoNumFormat type="DIGIT" userChar="" prefixChar="" suffixChar="" supscript="0"/></hp:autoNum></hp:ctrl>"##
        );
    }

    /// #672 N1: an HWP5 text box's LIST_HEADER text margins carry into HWPX `hp:textMargin`, the
    /// same fields the renderer honors; a short header falls back to the standard margins.
    #[test]
    fn hwp5_text_box_margins_are_read_from_the_list_header() {
        let mut header = vec![0u8; 16];
        for (i, v) in [1417u16, 567, 283, 141].into_iter().enumerate() {
            header[8 + 2 * i..10 + 2 * i].copy_from_slice(&v.to_le_bytes());
        }
        let g = GenericControl {
            ctrl_id: *b"gso ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: header,
                paragraphs: Vec::new(),
            }],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        };
        assert_eq!(
            hwp5_list_text_margins(&g.paragraph_lists),
            Some([1417, 567, 283, 141])
        );
        let mut short = g.clone();
        short.paragraph_lists[0].header_data.truncate(12);
        assert_eq!(hwp5_list_text_margins(&short.paragraph_lists), None);
    }

    /// #675: an `hp:autoNum` note number survives HWPX -> HWPX with numType, num and every
    /// mapped `autoNumFormat@type` unchanged: read through the section reader, then written
    /// back by `auto_num_xml`. Covers CIRCLED_DIGIT, HANGUL_SYLLABLE and HANGUL_JAMO, which the
    /// writer used to emit as CIRCLE_DIGIT or DIGIT.
    #[test]
    fn note_auto_num_survives_hwpx_round_trip_in_every_mapped_format() {
        for (_, name) in crate::num_format::NUM_FORMATS {
            for (num_type, num) in [("FOOTNOTE", 3), ("ENDNOTE", 2)] {
                let element = format!(
                    r##"<hp:ctrl><hp:autoNum num="{num}" numType="{num_type}"><hp:autoNumFormat type="{name}" userChar="" prefixChar="(" suffixChar=")" supscript="1"/></hp:autoNum></hp:ctrl>"##
                );
                let xml = format!(
                    r##"<?xml version="1.0"?><hs:sec><hp:p paraPrIDRef="0" styleIDRef="0"><hp:run charPrIDRef="0">{element}<hp:t>a</hp:t></hp:run></hp:p></hs:sec>"##
                );
                let (section, _) = crate::read::section::parse_section(&xml).unwrap();
                let data = section.paragraphs[0]
                    .controls
                    .iter()
                    .find_map(|c| match c {
                        Control::Generic(g) if g.ctrl_id == *b"atno" => Some(g.data.clone()),
                        _ => None,
                    })
                    .expect("atno read");
                assert_eq!(auto_num_xml(&data), element, "{num_type} {name}");
            }
        }
    }
}
