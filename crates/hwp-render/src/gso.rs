//! 렌더 전용 gso(그리기 개체) 공통 속성 파서.
//!
//! `crates/hwp5/src/body_text.rs`의 `parse_picture_gso`와 **동일 바이트 레이아웃**
//! (단일 출처): 속성(4) 세로offset(4) 가로offset(4) 폭(4) 높이(4). 글상자·도형의
//! 위치/크기를 렌더 시 읽어 배치한다(IR을 바꾸지 않는 소비단 전용).

/// gso 개체 공통 속성에서 읽은 위치/크기 (HWPUNIT).
#[derive(Debug, Clone, Copy)]
pub struct GsoBox {
    pub attr: u32,
    pub vert_offset: i32,
    pub horz_offset: i32,
    pub width: i32,
    pub height: i32,
}

impl GsoBox {
    /// 글자처럼 취급(인라인) 여부. false면 떠 있는(floating) 개체.
    pub fn treat_as_char(&self) -> bool {
        self.attr & 1 != 0
    }
    /// 세로 위치 기준: 0=PAPER, 1=PAGE, 2=PARA (attr bits3-4).
    pub fn vert_rel_to(&self) -> u8 {
        ((self.attr >> 3) & 0x3) as u8
    }
    /// 가로 위치 기준: 0=PAPER, 1=PAGE, 2=COLUMN, 3=PARA (attr bits8-9).
    pub fn horz_rel_to(&self) -> u8 {
        ((self.attr >> 8) & 0x3) as u8
    }
}

/// gso CTRL_HEADER 페이로드(ctrl_id 이후)에서 공통 속성을 읽는다.
pub fn parse_gso_box(data: &[u8]) -> Option<GsoBox> {
    if data.len() < 20 {
        return None;
    }
    let rd = |o: usize| i32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
    Some(GsoBox {
        attr: u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
        vert_offset: rd(4),
        horz_offset: rd(8),
        width: rd(12),
        height: rd(16),
    })
}

/// The frames a floating object's position resolves against, in page pt (rule B20, #633).
///
/// Hancom PDF of `corpus/hancom-repro/issue-633/floats.hwpx` (A4, body 85.04 + 425.20 wide,
/// 99.20 .. 756.82 tall, header and footer included as in [`crate::lineseg::body_box`]):
/// PAPER is the sheet, PAGE the body box, COLUMN the current column, PARA the anchor
/// paragraph: its left edge is the column left plus the paragraph's left margin, its top the
/// paragraph top before its spacing-above (229.2 for a line cached at 232.2 with 3 pt above).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatFrames {
    pub paper: (f32, f32),
    /// (left, top, width, height)
    pub body: (f32, f32, f32, f32),
    /// (left, width)
    pub column: (f32, f32),
    /// (left, top, width)
    pub para: (f32, f32, f32),
}

/// The relation, alignment and offset fields of a floating object (HWP 5.0 §4.3.9.1 object
/// common attributes; OWPML `hp:pos`). Codes as the HWP5 attribute bits: vertical relation
/// 0 PAPER, 1 PAGE, 2 PARA; horizontal relation 0 PAPER, 1 PAGE, 2 COLUMN, 3 PARA; alignment
/// 0 TOP/LEFT, 1 CENTER, 2 BOTTOM/RIGHT. Offsets and sizes in HWPUNIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloatPos {
    pub vert_rel_to: u8,
    pub horz_rel_to: u8,
    pub vert_align: u8,
    pub horz_align: u8,
    pub vert_offset: i32,
    pub horz_offset: i32,
}

impl FloatPos {
    /// From an HWP5 object-common attribute word and its offsets.
    pub fn from_attr(attr: u32, vert_offset: i32, horz_offset: i32) -> Self {
        FloatPos {
            vert_rel_to: ((attr >> 3) & 0x3) as u8,
            horz_rel_to: ((attr >> 8) & 0x3) as u8,
            vert_align: ((attr >> 5) & 0x7) as u8,
            horz_align: ((attr >> 10) & 0x7) as u8,
            vert_offset,
            horz_offset,
        }
    }

    pub fn from_placement(p: &hwp_model::GsoPlacement) -> Self {
        FloatPos {
            vert_rel_to: p.vert_rel_to,
            horz_rel_to: p.horz_rel_to,
            vert_align: p.vert_align,
            horz_align: p.horz_align,
            vert_offset: p.vert_offset,
            horz_offset: p.horz_offset,
        }
    }
}

/// One axis: the frame `start`/`len`, the object size, the alignment code and the offset (pt).
/// LEFT/TOP adds the offset from the start, RIGHT/BOTTOM measures it in from the far edge, and
/// CENTER centres the object and adds it. Hancom probe (pictures 56.70 pt): PAGE RIGHT 10 pt at
/// 443.5 = 510.24 - 10 - 56.70, PAGE BOTTOM 10 pt at 690.0 = 756.82 - 10 - 56.70, PAGE CENTER at
/// 269.5/399.5, PAPER RIGHT/BOTTOM at 528.5/775.0.
fn axis(start: f32, len: f32, size: f32, align: u8, offset: f32) -> f32 {
    match align {
        1 => start + (len - size) / 2.0 + offset,
        2 => start + len - size - offset,
        _ => start + offset,
    }
}

/// The page position (left, top) in pt of a floating object of `size` (pt) (rule B20, #633).
///
/// Measured on the Hancom probe for pictures (and, for PAGE/PARA LEFT/TOP, charts): every
/// horizontal relation with LEFT, PAGE/PARA RIGHT, PAGE/COLUMN CENTER, PAPER RIGHT; every
/// vertical relation with TOP, PAGE CENTER/BOTTOM, PAPER BOTTOM, all IN_FRONT_OF_TEXT. A PARA
/// vertical alignment other than TOP is not measured yet (tracked in #633) and resolves as TOP.
pub fn resolve_float_origin(pos: &FloatPos, size: (f32, f32), frames: &FloatFrames) -> (f32, f32) {
    let (ho, vo) = (
        pos.horz_offset as f32 / 100.0,
        pos.vert_offset as f32 / 100.0,
    );
    let (hs, hl) = match pos.horz_rel_to {
        0 => (0.0, frames.paper.0),
        1 => (frames.body.0, frames.body.2),
        2 => frames.column,
        _ => (frames.para.0, frames.para.2),
    };
    let (vs, vl, va) = match pos.vert_rel_to {
        0 => (0.0, frames.paper.1, pos.vert_align),
        1 => (frames.body.1, frames.body.3, pos.vert_align),
        _ => (frames.para.1, 0.0, 0),
    };
    (
        axis(hs, hl, size.0, pos.horz_align, ho),
        axis(vs, vl, size.1, va, vo),
    )
}

thread_local! {
    /// The frames of the top-level anchor paragraph whose objects are being laid out. A
    /// floating picture inside a table cell or a text box resolves against these, not against
    /// its own cell or box (probe pages 12-13: PARA LEFT/TOP 10 pt lands at 95.0/239.0, the
    /// body anchor paragraph's origin plus 10 pt, inside a cell and a text box alike).
    static ANCHOR_FRAMES: std::cell::Cell<Option<FloatFrames>> =
        const { std::cell::Cell::new(None) };
}

/// Sets the top-level anchor frames for the duration of the returned guard. Only the two
/// top-level body `layout_para_objects` calls do this; header and footer furniture, notes and
/// caption content reached from inside them clear the frames again
/// ([`clear_anchor_frames`]).
pub(crate) fn enter_anchor_frames(frames: FloatFrames) -> AnchorFramesGuard {
    let previous = ANCHOR_FRAMES.with(|c| c.replace(Some(frames)));
    AnchorFramesGuard { previous }
}

/// Clears the anchor frames for the duration of the returned guard and restores the previous
/// value on drop. Header and footer furniture, notes (drawn, measured and reserved) and caption
/// content are laid out under this guard, so a floating object there keeps main's placement
/// even when it is reached from inside a body paragraph's object layout (a table split draws
/// the page's notes, header and footer; a caption is laid out at the origin and moved after).
/// Placement in those contexts is not measured (rule B20, #633).
pub(crate) fn clear_anchor_frames() -> AnchorFramesGuard {
    let previous = ANCHOR_FRAMES.with(|c| c.replace(None));
    AnchorFramesGuard { previous }
}

/// The top-level anchor frames, when objects of a body paragraph are being laid out.
pub(crate) fn anchor_frames() -> Option<FloatFrames> {
    ANCHOR_FRAMES.with(std::cell::Cell::get)
}

pub(crate) struct AnchorFramesGuard {
    previous: Option<FloatFrames>,
}

impl Drop for AnchorFramesGuard {
    fn drop(&mut self) {
        ANCHOR_FRAMES.with(|c| c.set(self.previous));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annual_report_표본_디코드() {
        // 실측: 00406a04 d4120000 c1260000 b4b60000 9d1e0000
        let data = [
            0x00, 0x40, 0x6a, 0x04, 0xd4, 0x12, 0x00, 0x00, 0xc1, 0x26, 0x00, 0x00, 0xb4, 0xb6,
            0x00, 0x00, 0x9d, 0x1e, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00,
        ];
        let b = parse_gso_box(&data).unwrap();
        assert_eq!(b.attr, 0x046a_4000);
        assert_eq!(b.vert_offset, 0x12d4);
        assert_eq!(b.horz_offset, 0x26c1);
        assert_eq!(b.width, 0xb6b4);
        assert_eq!(b.height, 0x1e9d);
        assert!(!b.treat_as_char(), "floating");
        assert_eq!(b.vert_rel_to(), 0, "PAPER");
        assert_eq!(b.horz_rel_to(), 0, "PAPER");
    }

    #[test]
    fn 너무_짧으면_none() {
        assert!(parse_gso_box(&[0u8; 10]).is_none());
    }
}
