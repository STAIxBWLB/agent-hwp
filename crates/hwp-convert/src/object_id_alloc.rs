//! The running gso object-ID counter shared by merge renumbering and table cloning (rule B20,
//! #633).
//!
//! IDs come from a counter that starts above the document's highest object ID and only moves
//! forward, as before. A new ID must never turn a picture whose header failed
//! [`hwp_model::is_hwp5_generated_floating_picture_header`] into one that passes it: the HWPX
//! writer would then treat a foreign wrap code as the HWP5 writer's own default and stop
//! reporting its loss. When the next ID would do that, the counter jumps to
//! [`JUMP_TARGET`], past both the generated instance IDs and the picture record IDs derived
//! from them, and from then on skips every ID the source documents already hold. Source
//! cross-reference targets are reserved at construction, even before such a jump. Without a
//! reference collision or range jump every ID is exactly the one the plain counter gives.

use std::collections::BTreeSet;

use hwp_model::{Document, Picture};

/// Where the counter jumps: the end of the generated instance IDs (`0x3000_0000..0x3010_0000`)
/// and of the record IDs derived from them (`0x3010_0000..0x3020_0000`).
pub(crate) const JUMP_TARGET: u32 = hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.end
    + (hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.end
        - hwp_model::HWP5_GENERATED_PICTURE_INSTANCE_IDS.start);

const OVERFLOW: &str = "개체 id 오버플로";

pub(crate) struct ObjectIdAllocator<'a> {
    next: u32,
    /// The documents whose IDs a jumped counter avoids: merge's original inputs (also the ones
    /// not renumbered yet), or the document a clone goes into, as it was before the insert.
    sources: &'a [Document],
    /// Source reference targets are reserved immediately; all source object IDs are added only
    /// when the counter jumps into the generated range.
    used: BTreeSet<u32>,
    source_ids_loaded: bool,
}

impl<'a> ObjectIdAllocator<'a> {
    pub(crate) fn new(next: u32, sources: &'a [Document]) -> Self {
        let mut used = BTreeSet::new();
        for doc in sources {
            used.extend(hwp_model::referenced_object_ids(doc));
        }
        Self {
            next,
            sources,
            used,
            source_ids_loaded: false,
        }
    }

    /// The next ID for any object: one counter that only moves forward. It always skips IDs named
    /// by source references; after a jump it also skips IDs the source objects hold. Running past
    /// `u32::MAX` is the existing overflow error.
    pub(crate) fn take(&mut self) -> Result<u32, String> {
        loop {
            let id = self.next;
            self.next = self
                .next
                .checked_add(1)
                .ok_or_else(|| OVERFLOW.to_string())?;
            if !self.used.contains(&id) {
                return Ok(id);
            }
        }
    }

    fn load_source_ids(&mut self) {
        if self.source_ids_loaded {
            return;
        }
        for doc in self.sources {
            self.used.extend(hwp_model::used_object_ids(doc));
            self.used.extend(crate::edit::doc_object_ids(doc));
        }
        self.source_ids_loaded = true;
    }

    /// Writes the next ID into a picture's header (`common_data` 32..36, which the caller has
    /// checked holds one), jumping first when that ID would make a failing header pass.
    pub(crate) fn assign_picture(&mut self, picture: &mut Picture) -> Result<(), String> {
        let passed = hwp_model::is_hwp5_generated_floating_picture_header(picture);
        let id = self.take()?;
        picture.common_data[32..36].copy_from_slice(&id.to_le_bytes());
        if !passed && hwp_model::is_hwp5_generated_floating_picture_header(picture) {
            // A pass needs an ID in the generated range, so the jump always moves forward.
            self.next = self.next.max(JUMP_TARGET);
            self.load_source_ids();
            let id = self.take()?;
            picture.common_data[32..36].copy_from_slice(&id.to_le_bytes());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hwp_model::{BinRef, Control, HwpUnit, OpaqueRecord, Paragraph};

    /// A floating picture whose header is the HWP5 writer's generated one, with this ID. With
    /// an ID outside the generated range it is a foreign header that fails the check only
    /// because of the ID.
    pub(crate) fn header_picture(id: u32) -> Picture {
        let mut picture = Picture {
            instance_id: None,
            common_data: Vec::new(),
            width: HwpUnit(100),
            height: HwpUnit(200),
            treat_as_char: false,
            z_order: 3,
            vert_offset: 10,
            horz_offset: 20,
            description: None,
            crop: None,
            flip: 0,
            rotation: None,
            brightness: 0,
            contrast: 0,
            effect_flags: 0,
            effects_raw: Vec::new(),
            placement: None,
            caption: None,
            bin_ref: BinRef::Id(hwp_model::BinDataId(1)),
            extras: Vec::new(),
        };
        let c = &mut picture.common_data;
        c.extend_from_slice(&hwp_model::HWP5_LEGACY_GENERATED_FLOATING_PICTURE_ATTR.to_le_bytes());
        c.extend_from_slice(&10i32.to_le_bytes());
        c.extend_from_slice(&20i32.to_le_bytes());
        c.extend_from_slice(&100i32.to_le_bytes());
        c.extend_from_slice(&200i32.to_le_bytes());
        c.extend_from_slice(&3u32.to_le_bytes());
        c.extend_from_slice(&[0u8; 8]);
        c.extend_from_slice(&id.to_le_bytes());
        c.extend_from_slice(&0u32.to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes());
        picture
    }

    pub(crate) fn id_of(picture: &Picture) -> u32 {
        u32::from_le_bytes(picture.common_data[32..36].try_into().unwrap())
    }

    /// A raw picture record holding `id` at 74..78.
    pub(crate) fn raw_picture_record(id: u32) -> OpaqueRecord {
        let mut data = vec![0u8; 78];
        data[74..78].copy_from_slice(&id.to_le_bytes());
        OpaqueRecord {
            tag: hwp_model::object_ids::SHAPE_COMPONENT_PICTURE_TAG,
            data,
            children: Vec::new(),
        }
    }

    pub(crate) fn generic(
        ctrl_id: [u8; 4],
        data: Vec<u8>,
        paragraphs: Vec<Paragraph>,
    ) -> hwp_model::GenericControl {
        hwp_model::GenericControl {
            ctrl_id,
            data,
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs,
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
        }
    }

    pub(crate) fn doc_with(controls: Vec<Control>) -> Document {
        let mut doc = crate::from_markdown::from_markdown("x\n");
        doc.sections[0].paragraphs.insert(
            0,
            Paragraph {
                controls,
                ..Default::default()
            },
        );
        doc
    }

    fn doc_with_memo_reference(target: u32) -> Document {
        let reference = Control::Generic(generic(
            *b"%xrf",
            crate::field::make_field_command_data(b"%xrf", &format!("?#{target};0;1;0;0;")),
            Vec::new(),
        ));
        let memo = Control::Generic(generic(
            *b"memo",
            Vec::new(),
            vec![Paragraph {
                controls: vec![reference],
                ..Default::default()
            }],
        ));
        doc_with(vec![memo])
    }

    #[test]
    fn the_test_header_passes_only_inside_the_range() {
        assert!(hwp_model::is_hwp5_generated_floating_picture_header(
            &header_picture(0x3000_0001)
        ));
        assert!(!hwp_model::is_hwp5_generated_floating_picture_header(
            &header_picture(0x10)
        ));
    }

    #[test]
    fn without_a_flip_every_id_is_the_plain_counter() {
        let sources = [doc_with(Vec::new())];
        let mut a = ObjectIdAllocator::new(0x3000_0005, &sources);
        // Our stamp staying in range, a foreign header far from it, and a plain take.
        let mut stamp = header_picture(0x3000_0001);
        a.assign_picture(&mut stamp).unwrap();
        let mut foreign = header_picture(0x10);
        foreign.z_order = 4; // differs from its header: fails before and after
        a.assign_picture(&mut foreign).unwrap();
        assert_eq!(
            (id_of(&stamp), id_of(&foreign), a.take().unwrap()),
            (0x3000_0005, 0x3000_0006, 0x3000_0007)
        );
        assert!(!a.source_ids_loaded, "no jump, no full object scan");
    }

    #[test]
    fn source_reference_targets_in_memo_bodies_are_reserved_before_the_jump() {
        let target = 10;
        let source = doc_with_memo_reference(target);
        assert!(
            hwp_model::used_object_ids(&source).contains(&target),
            "the used-ID set includes memo-body cross-reference targets"
        );
        let sources = [source];
        let mut a = ObjectIdAllocator::new(target, &sources);
        assert_eq!(a.take().unwrap(), target + 1);
    }

    #[test]
    fn a_u32_max_reference_does_not_advance_or_overflow_the_counter() {
        let source = doc_with_memo_reference(u32::MAX);
        assert!(hwp_model::used_object_ids(&source).contains(&u32::MAX));
        let sources = [source];
        let mut a = ObjectIdAllocator::new(10, &sources);
        assert_eq!(a.take().unwrap(), 10);
    }

    #[test]
    fn a_flip_jumps_past_both_ranges_and_later_ids_follow() {
        let sources = [doc_with(Vec::new())];
        let mut a = ObjectIdAllocator::new(0x3000_0005, &sources);
        let mut foreign = header_picture(0x10);
        a.assign_picture(&mut foreign).unwrap();
        assert_eq!(id_of(&foreign), JUMP_TARGET);
        assert!(!hwp_model::is_hwp5_generated_floating_picture_header(
            &foreign
        ));
        assert_eq!(a.take().unwrap(), JUMP_TARGET + 1, "later ids follow");
    }

    #[test]
    fn a_jumped_counter_skips_ids_the_sources_hold() {
        let mut data = vec![0u8; 44];
        data[32..36].copy_from_slice(&(JUMP_TARGET + 1).to_le_bytes());
        let eqed = generic(*b"eqed", data, Vec::new());
        let mut holder = header_picture(0x20);
        holder.z_order = 9;
        holder.extras.push(raw_picture_record(JUMP_TARGET));
        let sources = [doc_with(vec![
            Control::Picture(holder),
            Control::Generic(eqed),
        ])];
        let mut a = ObjectIdAllocator::new(0x3000_0005, &sources);
        let mut foreign = header_picture(0x10);
        a.assign_picture(&mut foreign).unwrap();
        assert_eq!(
            id_of(&foreign),
            JUMP_TARGET + 2,
            "the raw record's and the eqed's ids are skipped"
        );
    }

    #[test]
    fn a_held_u32_max_does_not_overflow_a_jumped_counter() {
        let mut holder = header_picture(u32::MAX);
        holder.z_order = 9;
        let sources = [doc_with(vec![Control::Picture(holder)])];
        let mut a = ObjectIdAllocator::new(0x3000_0005, &sources);
        let mut foreign = header_picture(0x10);
        a.assign_picture(&mut foreign).unwrap();
        assert_eq!(id_of(&foreign), JUMP_TARGET);
        assert_eq!(a.take().unwrap(), JUMP_TARGET + 1);
    }
}
