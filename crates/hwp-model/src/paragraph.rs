//! Paragraph and character model.
//!
//! HWP text consists of UTF-16 code units (WCHARs). Codes 0 to 31 denote controls.
//! Readers, writers and text extraction share [`char_kind`]. An inline or extended
//! control consumes eight WCHARs, so a wrong classification shifts every later offset.

use serde::{Deserialize, Serialize};

use crate::control::Control;
use crate::ids::{CharShapeId, ParaShapeId, StyleId};
use crate::opaque::{OpaqueRecord, hex_bytes};

/// Control classes (HWP 5.0 §3.2.3, table 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharKind {
    /// Single WCHAR (0, 10, 13, 24 through 31).
    Char,
    /// Eight WCHARs with a code at either end of six data words (4 through 9, 19, 20).
    Inline,
    /// Eight WCHARs referencing a separate CTRL_HEADER.
    /// (1~3, 11, 12, 14~18, 21~23)
    Extended,
}

/// Shared classification for control character codes.
pub fn char_kind(code: u16) -> CharKind {
    match code {
        0 | 10 | 13 | 24..=31 => CharKind::Char,
        4..=9 | 19 | 20 => CharKind::Inline,
        1..=3 | 11 | 12 | 14..=18 | 21..=23 => CharKind::Extended,
        _ => CharKind::Char, // Ordinary characters from code 32.
    }
}

/// Named control character codes (HWP 5.0 §3.2.3, table 6).
///
/// Reserved codes, code 0 (unusable) and code 8 (title mark) have no constants.
/// The full classification is in [`char_kind`](super::char_kind).
pub mod ctrl_char {
    /// Line break.
    pub const LINE_BREAK: u16 = 10;
    /// Paragraph break.
    pub const PARA_BREAK: u16 = 13;
    /// Hyphen.
    pub const HYPHEN: u16 = 24;
    /// Nonbreaking space.
    pub const NB_SPACE: u16 = 30;
    /// Fixed-width space.
    pub const FW_SPACE: u16 = 31;
    /// Field end.
    pub const FIELD_END: u16 = 4;
    /// Tab.
    pub const TAB: u16 = 9;
    /// Section or column definition.
    pub const SECTION_COLUMN_DEF: u16 = 2;
    /// Field start (including placeholders, hyperlinks, bookmarks, formulas and comments).
    pub const FIELD_START: u16 = 3;
    /// Drawing object or table.
    pub const OBJECT: u16 = 11;
    /// Hidden comment.
    pub const HIDDEN_COMMENT: u16 = 15;
    /// Header or footer.
    pub const HEADER_FOOTER: u16 = 16;
    /// Footnote or endnote.
    pub const FOOTNOTE_ENDNOTE: u16 = 17;
    /// Automatic number.
    pub const AUTO_NUMBER: u16 = 18;
    /// Page control.
    pub const PAGE_CONTROL: u16 = 21;
    /// Bookmark or index mark.
    pub const BOOKMARK: u16 = 22;
    /// Overlapping characters.
    pub const OVERLAP: u16 = 23;
}

/// One element of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HwpChar {
    /// Unicode scalar, including a decoded surrogate pair.
    Text(char),
    /// One-WCHAR character control.
    CharCtrl(u16),
    /// Eight-WCHAR inline control with a twelve-byte payload.
    ///
    /// A tab is always an InlineCtrl with code 9 (HWP 5.0 §3.2.3, table 6).
    /// A one-WCHAR text tab would consume the next seven words in PARA_TEXT
    /// and produce a raw control in HWPX text. Importers normalize tabs and
    /// both writers also defend against malformed text tabs.
    InlineCtrl {
        code: u16,
        #[serde(with = "hex_bytes")]
        payload: Vec<u8>,
    },
    /// Eight-WCHAR extended control referring to [`Paragraph::controls`].
    ExtCtrl {
        code: u16,
        /// Control id in reading order. The record stores it in reverse order.
        ctrl_id: [u8; 4],
        /// Original twelve bytes, including the reversed id, for round trips.
        #[serde(with = "hex_bytes")]
        payload: Vec<u8>,
        /// Matching control index, if the reader found its CTRL_HEADER.
        ctrl_index: Option<u32>,
    },
}

impl HwpChar {
    /// An eight-WCHAR tab with its measured advance in HWPUNIT. The wire kind is
    /// one-based. Both HWPX import and HWP5 line synthesis use this layout (#902).
    pub fn tab(width: u32, leader: u8, kind: u8) -> Self {
        let mut payload = Vec::with_capacity(12);
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&[leader, kind, 32, 0, 32, 0, 32, 0]);
        Self::InlineCtrl {
            code: ctrl_char::TAB,
            payload,
        }
    }

    /// Length in WCHARs, used for paragraph offsets.
    pub fn wchar_width(&self) -> u32 {
        match self {
            HwpChar::Text(c) => c.len_utf16() as u32,
            HwpChar::CharCtrl(_) => 1,
            HwpChar::InlineCtrl { .. } | HwpChar::ExtCtrl { .. } => 8,
        }
    }
}

/// One 36-byte PARA_LINE_SEG entry.
/// The renderer uses saved line layout when available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineSeg {
    /// WCHAR offset of the line in the paragraph.
    pub text_start: u32,
    /// Vertical position.
    pub v_pos: i32,
    /// Line height.
    pub line_height: i32,
    /// Text height.
    pub text_height: i32,
    /// Distance from the top to the baseline.
    pub baseline_gap: i32,
    /// Line spacing.
    pub line_spacing: i32,
    /// Offset within the column.
    pub col_start: i32,
    /// Segment width.
    pub seg_width: i32,
    /// Flags indicating page and column starts, empty segments and other line properties.
    pub flags: u32,
}

/// Extra information retained from PARA_HEADER.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParaHeaderInfo {
    /// Flags including the high bit of nchars.
    pub chars_flags: u8,
    pub ctrl_mask: u32,
    /// Break type bits.
    pub break_type: u8,
    pub instance_id: u32,
    /// Version-specific trailing bytes, including change-tracking information.
    #[serde(with = "hex_bytes")]
    pub tail: Vec<u8>,
    /// Relative order of opaque records and CTRL_HEADER children of PARA_HEADER.
    ///
    /// Hangul can reject a document if peers such as CTRL_DATA move. This HWP5
    /// round-trip information is empty for synthesized documents.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hwp5_child_order: Vec<Hwp5ParagraphChild>,
}

/// HWP5 paragraph child order outside the standard records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hwp5ParagraphChild {
    /// Next record from [`Paragraph::extras`].
    Extra,
    /// Next control from [`Paragraph::controls`].
    Control,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    pub para_shape: ParaShapeId,
    pub style: StyleId,
    pub chars: Vec<HwpChar>,
    /// PARA_CHAR_SHAPE entries (starting WCHAR offset, character shape id).
    pub char_shape_runs: Vec<(u32, CharShapeId)>,
    /// PARA_LINE_SEG entries. An empty list selects the layout fallback.
    pub line_segs: Vec<LineSeg>,
    /// Extended controls in encounter order.
    pub controls: Vec<Control>,
    pub header: ParaHeaderInfo,
    /// Unparsed child records.
    pub extras: Vec<OpaqueRecord>,
}

impl Paragraph {
    /// WCHAR count for comparison with PARA_HEADER nchars.
    pub fn wchar_len(&self) -> u32 {
        self.chars.iter().map(HwpChar::wchar_width).sum()
    }

    /// Whether the paragraph carries a column definition. Hangul sets bit `0x02` of the HWP
    /// `break_type` on such a body paragraph.
    pub fn defines_columns(&self) -> bool {
        self.controls
            .iter()
            .any(|control| matches!(control, Control::Generic(g) if g.column_def.is_some()))
    }

    /// Whether `edited` is this paragraph with at most its lines laid out again. The saved lines and
    /// the widths of the tabs, also those of nested paragraphs, follow from the content, and the
    /// "last paragraph in the list" flag follows from the list. The bit for a column definition
    /// (`0x02` of the break type) is left out too. The `.hwp` writer and its check both use this to
    /// tell whether an edit changed a paragraph (#1037).
    pub fn same_but_for_layout(&self, edited: &Self) -> bool {
        fn strip(paragraph: &mut Paragraph) {
            paragraph.line_segs.clear();
            paragraph.header.chars_flags &= !0x80;
            for ch in &mut paragraph.chars {
                if let HwpChar::InlineCtrl { code, payload } = ch
                    && *code == crate::ctrl_char::TAB
                {
                    payload.fill(0);
                }
            }
            for control in &mut paragraph.controls {
                let caption = match control {
                    Control::Table(table) => {
                        let cells = table.cells.iter_mut();
                        cells.flat_map(|cell| &mut cell.paragraphs).for_each(strip);
                        &mut table.caption
                    }
                    Control::Picture(picture) => &mut picture.caption,
                    Control::Generic(generic) => {
                        let lists = generic.paragraph_lists.iter_mut();
                        lists.flat_map(|list| &mut list.paragraphs).for_each(strip);
                        &mut generic.caption
                    }
                    Control::SectionDef(_) => continue,
                };
                let caption = caption.iter_mut();
                caption
                    .flat_map(|caption| &mut caption.paragraphs)
                    .for_each(strip);
            }
        }
        if self.header.instance_id != edited.header.instance_id {
            return false;
        }
        let [mut original, mut edited] = [self.clone(), edited.clone()];
        for paragraph in [&mut original, &mut edited] {
            strip(paragraph);
            if paragraph.defines_columns() {
                paragraph.header.break_type &= !0x02;
            }
        }
        original == edited
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check codes 0 through 31 against the classification in table 6.
    #[test]
    fn 컨트롤_문자_분류표() {
        let char_codes = [0u16, 10, 13, 24, 25, 26, 27, 28, 29, 30, 31];
        let inline_codes = [4u16, 5, 6, 7, 8, 9, 19, 20];
        let ext_codes = [1u16, 2, 3, 11, 12, 14, 15, 16, 17, 18, 21, 22, 23];

        assert_eq!(char_codes.len() + inline_codes.len() + ext_codes.len(), 32);
        for c in char_codes {
            assert_eq!(char_kind(c), CharKind::Char, "code {c}");
        }
        for c in inline_codes {
            assert_eq!(char_kind(c), CharKind::Inline, "code {c}");
        }
        for c in ext_codes {
            assert_eq!(char_kind(c), CharKind::Extended, "code {c}");
        }
        // Ordinary characters.
        assert_eq!(char_kind(32), CharKind::Char);
        assert_eq!(char_kind(0xAC00), CharKind::Char);
    }

    #[test]
    fn wchar_너비() {
        assert_eq!(HwpChar::Text('가').wchar_width(), 1);
        assert_eq!(HwpChar::Text('𝕏').wchar_width(), 2); // Surrogate pair.
        assert_eq!(HwpChar::CharCtrl(13).wchar_width(), 1);
        let ext = HwpChar::ExtCtrl {
            code: 2,
            ctrl_id: *b"secd",
            payload: vec![0; 12],
            ctrl_index: None,
        };
        assert_eq!(ext.wchar_width(), 8);
    }
}
