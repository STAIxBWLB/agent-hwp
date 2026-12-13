//! Object IDs and reference targets a document already holds (rule B20, #633; #831).
//!
//! Shared scans used by the HWP5/HWPX writer allocators, merge and table-clone renumbering, so
//! newly allocated IDs avoid existing object IDs and cross-reference targets.

use std::collections::BTreeSet;

use crate::control::{Control, GenericControl, Picture, Table};
use crate::document::Document;
use crate::opaque::OpaqueRecord;
use crate::paragraph::Paragraph;

/// HWP5 `HWPTAG_SHAPE_COMPONENT_PICTURE` (`HWPTAG_BEGIN + 69`, HWP 5.0 spec section 4.3.9.4).
pub const SHAPE_COMPONENT_PICTURE_TAG: u16 = 0x010 + 69;

/// The ID bit the HWP5 writer sets to derive a synthesized picture's record ID from its
/// instance ID.
pub const PICTURE_RECORD_ID_BIT: u32 = 0x0010_0000;

/// Every ID a fresh object must avoid: the common-header ID of each picture, table, `gso ` and
/// `eqed` control (bytes 32..36), the separate ID inside each preserved raw picture record
/// (bytes 74..78), and every parsed cross-reference target. Captions, cells and paragraph lists,
/// including memo bodies, are walked.
pub fn used_object_ids(doc: &Document) -> BTreeSet<u32> {
    let mut used = BTreeSet::new();
    for section in &doc.sections {
        collect_raw_picture_ids(&section.extras, &mut used);
        for para in &section.paragraphs {
            walk(para, &mut used);
        }
    }
    used.extend(referenced_object_ids(doc));
    used
}

/// Every target ID named by a parsed cross-reference anywhere in the document, including nested
/// table cells, captions, generic paragraph lists and memo bodies. Fresh-ID allocators reserve
/// this set so a newly synthesized object cannot acquire the meaning of a previously unresolved
/// reference.
pub fn referenced_object_ids(doc: &Document) -> BTreeSet<u32> {
    let mut referenced = BTreeSet::new();
    for section in &doc.sections {
        for paragraph in &section.paragraphs {
            collect_referenced_ids(paragraph, &mut referenced);
        }
    }
    referenced
}

/// The instance id of a table, picture or equation, the id a cross-reference names (#831). One
/// source per object: a nonzero id in the object common data (bytes 32..36; the generic `data`
/// of an equation) wins, otherwise the separate `instance_id` field (the HWPX object `id`).
/// 0 counts as missing. Every other control has none.
pub fn object_instance_id(control: &Control) -> Option<u32> {
    match control {
        Control::Table(t) => table_instance_id(t),
        Control::Picture(p) => picture_instance_id(p),
        Control::Generic(g) => equation_instance_id(g),
        _ => None,
    }
}

/// [`object_instance_id`] of a table.
pub fn table_instance_id(table: &Table) -> Option<u32> {
    nonzero(common_id(&table.common_data)).or(nonzero(table.instance_id))
}

/// [`object_instance_id`] of a picture.
pub fn picture_instance_id(picture: &Picture) -> Option<u32> {
    nonzero(common_id(&picture.common_data)).or(nonzero(picture.instance_id))
}

/// [`object_instance_id`] of an equation (`eqed`); `None` for any other generic control.
pub fn equation_instance_id(g: &GenericControl) -> Option<u32> {
    if g.ctrl_id != *b"eqed" {
        return None;
    }
    nonzero(common_id(&g.data)).or_else(|| nonzero(g.equation.as_ref()?.instance_id))
}

/// Gives a table, picture or equation the instance id `id` in the same place
/// [`object_instance_id`] reads it: the common data when it holds an id field, otherwise the
/// `instance_id` field. Returns `false` when the control has no writable id location.
pub fn set_object_instance_id(control: &mut Control, id: u32) -> bool {
    fn put(common: &mut [u8], field: &mut Option<u32>, id: u32) {
        // The common data holds the id when it is long enough; the field is then cleared,
        // so the object keeps one source (#831).
        match common.get_mut(32..36) {
            Some(bytes) => {
                bytes.copy_from_slice(&id.to_le_bytes());
                *field = None;
            }
            None => *field = Some(id),
        }
    }
    match control {
        Control::Table(t) => put(&mut t.common_data, &mut t.instance_id, id),
        Control::Picture(p) => put(&mut p.common_data, &mut p.instance_id, id),
        Control::Generic(g) => return set_equation_instance_id(g, id),
        _ => return false,
    }
    true
}

/// [`set_object_instance_id`] for an equation (`eqed`). Writes common-header bytes 32..36 when
/// present, even if no parsed [`Equation`] is attached; otherwise writes the typed equation field.
/// Returns `false` for a non-equation control or an equation with no writable ID location.
pub fn set_equation_instance_id(g: &mut GenericControl, id: u32) -> bool {
    if g.ctrl_id != *b"eqed" {
        return false;
    }
    match g.data.get_mut(32..36) {
        Some(bytes) => {
            bytes.copy_from_slice(&id.to_le_bytes());
            if let Some(equation) = g.equation.as_mut() {
                equation.instance_id = None;
            }
            true
        }
        None => {
            let Some(equation) = g.equation.as_mut() else {
                return false;
            };
            equation.instance_id = Some(id);
            true
        }
    }
}

fn nonzero(id: Option<u32>) -> Option<u32> {
    id.filter(|&id| id != 0)
}

fn common_id(common: &[u8]) -> Option<u32> {
    common
        .get(32..36)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn collect_referenced_ids(para: &Paragraph, referenced: &mut BTreeSet<u32>) {
    for control in &para.controls {
        match control {
            Control::Table(table) => {
                if let Some(caption) = &table.caption {
                    caption
                        .paragraphs
                        .iter()
                        .for_each(|paragraph| collect_referenced_ids(paragraph, referenced));
                }
                for cell in &table.cells {
                    cell.paragraphs
                        .iter()
                        .for_each(|paragraph| collect_referenced_ids(paragraph, referenced));
                }
            }
            Control::Picture(picture) => {
                if let Some(caption) = &picture.caption {
                    caption
                        .paragraphs
                        .iter()
                        .for_each(|paragraph| collect_referenced_ids(paragraph, referenced));
                }
            }
            Control::Generic(generic) => {
                if let Some(reference) = crate::cross_ref::cross_reference(generic) {
                    referenced.insert(reference.object_id);
                }
                for list in &generic.paragraph_lists {
                    list.paragraphs
                        .iter()
                        .for_each(|paragraph| collect_referenced_ids(paragraph, referenced));
                }
                if let Some(caption) = &generic.caption {
                    caption
                        .paragraphs
                        .iter()
                        .for_each(|paragraph| collect_referenced_ids(paragraph, referenced));
                }
            }
            Control::SectionDef(_) => {}
        }
    }
}

fn walk(para: &Paragraph, used: &mut BTreeSet<u32>) {
    collect_raw_picture_ids(&para.extras, used);
    for control in &para.controls {
        match control {
            Control::Picture(p) => {
                used.extend(common_id(&p.common_data));
                used.extend(p.instance_id);
                collect_raw_picture_ids(&p.extras, used);
                if let Some(caption) = &p.caption {
                    caption.paragraphs.iter().for_each(|q| walk(q, used));
                }
            }
            Control::Table(t) => {
                used.extend(common_id(&t.common_data));
                used.extend(t.instance_id);
                collect_raw_picture_ids(&t.extras, used);
                if let Some(caption) = &t.caption {
                    caption.paragraphs.iter().for_each(|q| walk(q, used));
                }
                for cell in &t.cells {
                    cell.paragraphs.iter().for_each(|q| walk(q, used));
                }
            }
            Control::Generic(g) => {
                collect_raw_picture_ids(&g.extras, used);
                collect_raw_picture_ids(&g.raw_children, used);
                if matches!(&g.ctrl_id, b"gso " | b"eqed") {
                    used.extend(common_id(&g.data));
                }
                used.extend(g.equation.as_ref().and_then(|e| e.instance_id));
                for list in &g.paragraph_lists {
                    list.paragraphs.iter().for_each(|q| walk(q, used));
                }
                // The reader keeps a shape's caption apart from its paragraph lists.
                if let Some(caption) = &g.caption {
                    caption.paragraphs.iter().for_each(|q| walk(q, used));
                }
            }
            Control::SectionDef(definition) => collect_raw_picture_ids(&definition.extras, used),
        }
    }
}

/// The writer-authored ID field of each raw picture record, at 74..78: 12 border bytes,
/// 32 corners, 16 clip, 8 margins, 3 adjustments, a 2-byte BinItem ID and 1 transparency byte
/// come first (docs/design/03-hwp5-write.md §7). Short records have no complete ID.
fn collect_raw_picture_ids(records: &[OpaqueRecord], used: &mut BTreeSet<u32>) {
    for record in records {
        if record.tag == SHAPE_COMPONENT_PICTURE_TAG
            && let Some(b) = record.data.get(74..78)
        {
            used.insert(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        }
        collect_raw_picture_ids(&record.children, used);
    }
}
