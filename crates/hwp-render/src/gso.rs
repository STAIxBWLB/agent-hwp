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
/// 99.20 .. 756.82 tall, below the header band and above the footer band): PAPER is the sheet,
/// PAGE the body box, COLUMN the anchor's column,
/// PARA the anchor paragraph: its left edge is the column left plus the paragraph's left
/// margin, its top the paragraph top before its spacing-above (229.2 for a line cached at
/// 232.2 with 3 pt above).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FloatFrames {
    /// (width, height)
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
/// 0 TOP/LEFT, 1 CENTER, 2 BOTTOM/RIGHT. Offsets in HWPUNIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FloatPos {
    pub vert_rel_to: u8,
    pub horz_rel_to: u8,
    pub vert_align: u8,
    pub horz_align: u8,
    pub vert_offset: i32,
    pub horz_offset: i32,
}

/// One axis: the frame `start`/`len`, the object size, the alignment code and the offset (pt).
/// LEFT/TOP adds the offset from the start, RIGHT/BOTTOM measures it in from the far edge, and
/// CENTER centres the object and adds it. Hancom probe (pictures 56.70 pt): PAGE RIGHT 10 pt at
/// 443.5 = 510.24 - 10 - 56.70, PAGE BOTTOM 10 pt at 690.0 = 756.82 - 10 - 56.70, PAGE CENTER at
/// 269.5/399.5, PAPER RIGHT/BOTTOM at 528.5/775.0. Nothing is clamped: a negative offset or
/// an object larger than its frame uses the same sum (design row P24, derived).
fn axis(start: f32, len: f32, size: f32, align: u8, offset: f32) -> f32 {
    match align {
        1 => start + (len - size) / 2.0 + offset,
        2 => start + len - size - offset,
        _ => start + offset,
    }
}

/// Whether the vertical position depends on the object's height: CENTER or BOTTOM against
/// PAPER or PAGE. A PARA relation resolves as TOP (see [`resolve_float_origin`]).
pub(crate) fn uses_vertical_extent(pos: &FloatPos) -> bool {
    pos.vert_rel_to <= 1 && pos.vert_align != 0
}

/// The page position (left, top) in pt of a floating object of `size` (pt) (rule B20, #633).
///
/// A PARA vertical relation always resolves as TOP: Hancom places a PARA CENTER or BOTTOM
/// picture exactly where TOP puts it (round-2 probe `floats2.hwpx` pages 17-18).
pub(crate) fn resolve_float_origin(
    pos: &FloatPos,
    size: (f32, f32),
    frames: &FloatFrames,
) -> (f32, f32) {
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

/// The resolved anchor of a top-level body paragraph whose floating objects may take the B20
/// placement. Built once per paragraph from its first placed line and passed explicitly to
/// `layout_para_objects`; every nested call (cells, text boxes, captions, header and footer,
/// notes) receives `None`, so nothing reached from there can resolve against it. Layout drops
/// it (never re-points it) when the anchor stops being trustworthy: a page or column boundary
/// inside the paragraph, a cacheless paragraph split, or a table split or move before the
/// object (design rows P14-P18).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AnchorCtx {
    pub frames: FloatFrames,
}

/// Where a B20 object paints relative to the body text (design rows Z1-Z3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    /// IN_FRONT_OF_TEXT: after every body item of its page, before notes and furniture.
    Front,
    /// BEHIND_TEXT: after every paragraph background fill on the page, before its first body
    /// item.
    Behind,
}

/// A floating object that takes the B20 placement: where it resolves from and where it paints.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct B20Plan {
    pub pos: FloatPos,
    pub frames: FloatFrames,
    pub layer: Layer,
}

/// A picture that could take the B20 placement on its own merits, before the paragraph and the
/// anchor are considered: floating, a placement with every code named, IN_FRONT_OF_TEXT or
/// BEHIND_TEXT, a positive size, and no caption other than BOTTOM (design rows P1-P13, P25).
fn picture_layer(pic: &hwp_model::Picture) -> Option<Layer> {
    let placement = pic.placement.as_ref()?;
    if pic.treat_as_char
        || !hwp_model::control::picture_relations_named(placement)
        || pic.width.0 <= 0
        || pic.height.0 <= 0
        || pic
            .caption
            .as_ref()
            .is_some_and(|cap| cap.side != hwp_model::CaptionSide::Bottom)
    {
        return None;
    }
    match placement.text_wrap {
        hwp_model::TextWrap::InFrontOfText => Some(Layer::Front),
        hwp_model::TextWrap::BehindText => Some(Layer::Behind),
        _ => None,
    }
}

/// A control `layout_para_objects` lays out as an object of its own (for design row F2).
fn is_laid_object(control: &hwp_model::Control) -> bool {
    match control {
        hwp_model::Control::Table(_) | hwp_model::Control::Picture(_) => true,
        hwp_model::Control::Generic(g) => {
            g.ctrl_id == *b"gso "
                || g.ctrl_id == *b"eqed"
                || g.chart.is_some()
                || g.equation.is_some()
                || g.container_box.is_some()
                || !g.gso_shapes.is_empty()
        }
        hwp_model::Control::SectionDef(_) => false,
    }
}

/// The one B20 eligibility decision (rule B20, #633; design `design-152.md` section 1). The
/// picture arm of `layout_para_objects` asks it for every picture; no other arm places an
/// object by B20, so every other kind keeps main. `None` keeps main's placement, flow and paint
/// order.
///
/// Takes the B20 placement only:
/// - a picture ([`picture_layer`]); every other kind keeps main (charts until their alignment
///   is read, P23; text boxes, shapes, equations and tables are other rules or #633 part 2);
/// - with a valid top-level body anchor (`anchor` is `None` in every nested context and after
///   the anchor was dropped, P16-P18, P21-P22);
/// - when no other object follows a B20-capable picture in the same paragraph (F2: the flow of
///   an object after a B20 picture is not measured, so the whole paragraph keeps main). The
///   layout checks [`mixed_after_b20`] once per paragraph and passes no anchor for such a
///   paragraph, so this function never rescans the controls.
pub(crate) fn b20_plan(
    para: &hwp_model::Paragraph,
    control_index: usize,
    anchor: Option<&AnchorCtx>,
) -> Option<B20Plan> {
    let anchor = anchor?;
    let hwp_model::Control::Picture(pic) = para.controls.get(control_index)? else {
        return None;
    };
    let layer = picture_layer(pic)?;
    let placement = pic.placement.as_ref()?;
    Some(B20Plan {
        pos: FloatPos {
            vert_rel_to: placement.vert_rel_to,
            horz_rel_to: placement.horz_rel_to,
            vert_align: placement.vert_align,
            horz_align: placement.horz_align,
            // The offsets live on the picture itself (an edited offset is saved from there).
            vert_offset: pic.vert_offset,
            horz_offset: pic.horz_offset,
        },
        frames: anchor.frames,
        layer,
    })
}

/// Design row F2: an object that is not a B20-capable picture follows a B20-capable one.
pub(crate) fn mixed_after_b20(para: &hwp_model::Paragraph) -> bool {
    let mut seen_b20 = false;
    for control in &para.controls {
        let capable =
            matches!(control, hwp_model::Control::Picture(p) if picture_layer(p).is_some());
        if capable {
            seen_b20 = true;
        } else if seen_b20 && is_laid_object(control) {
            return true;
        }
    }
    false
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
