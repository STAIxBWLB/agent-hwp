//! The gso instance IDs a document already holds (rule B20, #633).
//!
//! One scan shared by the HWP5 writer's picture-ID allocator and by the merge and table-clone
//! renumbering, so all of them avoid the same set of IDs.

use std::collections::BTreeSet;

use crate::control::Control;
use crate::document::Document;
use crate::opaque::OpaqueRecord;
use crate::paragraph::Paragraph;

/// HWP5 `HWPTAG_SHAPE_COMPONENT_PICTURE` (`HWPTAG_BEGIN + 69`, 한글문서파일형식 5.0 §4.3.9.4).
pub const SHAPE_COMPONENT_PICTURE_TAG: u16 = 0x010 + 69;

/// The ID bit the HWP5 writer sets to derive a synthesized picture's record ID from its
/// instance ID.
pub const PICTURE_RECORD_ID_BIT: u32 = 0x0010_0000;

/// Every gso instance ID the document holds: the common-header ID of each picture, table,
/// `gso ` and `eqed` control (bytes 32..36), and the separate ID inside each preserved raw
/// picture record (bytes 74..78). Captions, cells and paragraph lists are walked.
pub fn used_object_ids(doc: &Document) -> BTreeSet<u32> {
    let mut used = BTreeSet::new();
    for section in &doc.sections {
        collect_raw_picture_ids(&section.extras, &mut used);
        for para in &section.paragraphs {
            walk(para, &mut used);
        }
    }
    used
}

fn common_id(common: &[u8]) -> Option<u32> {
    common
        .get(32..36)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn walk(para: &Paragraph, used: &mut BTreeSet<u32>) {
    collect_raw_picture_ids(&para.extras, used);
    for control in &para.controls {
        match control {
            Control::Picture(p) => {
                used.extend(common_id(&p.common_data));
                collect_raw_picture_ids(&p.extras, used);
                if let Some(caption) = &p.caption {
                    caption.paragraphs.iter().for_each(|q| walk(q, used));
                }
            }
            Control::Table(t) => {
                used.extend(common_id(&t.common_data));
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
