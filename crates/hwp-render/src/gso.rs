//! Render-only parser for the common properties of a gso (drawing object).
//!
//! The byte layout is the one `parse_picture_gso` in `crates/hwp5/src/body_text.rs` reads (single
//! source): attributes(4), vertical offset(4), horizontal offset(4), width(4), height(4). It gives
//! the place and size of text boxes and shapes at render time, without changing the IR.

/// Position and size from the common properties of a gso object (HWPUNIT).
#[derive(Debug, Clone, Copy)]
pub struct GsoBox {
    pub attr: u32,
    pub vert_offset: i32,
    pub horz_offset: i32,
    pub width: i32,
    pub height: i32,
}

impl GsoBox {
    /// Whether the object is treated as a character (inline). If false, it floats.
    pub fn treat_as_char(&self) -> bool {
        self.attr & 1 != 0
    }
    /// Vertical reference: 0=PAPER, 1=PAGE, 2=PARA (attr bits 3-4).
    pub fn vert_rel_to(&self) -> u8 {
        ((self.attr >> 3) & 0x3) as u8
    }
    /// Horizontal reference: 0=PAPER, 1=PAGE, 2=COLUMN, 3=PARA (attr bits 8-9).
    pub fn horz_rel_to(&self) -> u8 {
        ((self.attr >> 8) & 0x3) as u8
    }
}

/// Reads the common properties from a gso CTRL_HEADER payload (after ctrl_id).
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

impl FloatFrames {
    /// The frames as `f32` bits, for the cell measure memo (`fonts::MeasuredCell`).
    pub(crate) fn key(&self) -> [u32; 11] {
        [
            self.paper.0,
            self.paper.1,
            self.body.0,
            self.body.1,
            self.body.2,
            self.body.3,
            self.column.0,
            self.column.1,
            self.para.0,
            self.para.1,
            self.para.2,
        ]
        .map(f32::to_bits)
    }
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
/// `layout_para_objects`. Layout drops it (never re-points it) when the anchor stops being
/// trustworthy: a page or column boundary inside the paragraph, a cacheless paragraph split, or
/// a table split or move before the object (design rows P14-P18).
///
/// Phase B (design-150 B1, row Q7): the cells of a table and the text of a text box laid out
/// for that paragraph receive the same anchor with `nested` set, so their objects resolve PARA
/// against the outer body paragraph and the body column (round 4 G14, S4-S6; round 3 N1, N2;
/// round 1 p12-13). Headers, footers, notes and captions receive `None` (a header's or footer's
/// floating pictures are placed by [`furniture_plan`]). A table that splits
/// or moves passes `None` to its cells (`layout::layout_table`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AnchorCtx {
    pub frames: FloatFrames,
    /// The anchor reached an object through a cell or a text box of the anchor paragraph.
    pub nested: bool,
    /// A left-column paragraph after #713's one-to-two switch (#730): only the relations the
    /// probe measured there (L2, [`left_column_measured`]) take the placement.
    pub column_relations_only: bool,
    /// A paragraph of a measured switched body (#713, #730), where a floating table that fails
    /// the body-bottom fit makes the whole section keep the fallback.
    pub switched_body: bool,
    /// The control index of the paragraph's [`TextFloat`] when the layout keeps the body text
    /// clear of it (#989). `None` leaves a SQUARE or TOP_AND_BOTTOM picture in the text flow.
    pub text_float: Option<usize>,
}

impl AnchorCtx {
    /// The same anchor, handed to a cell or a text box's own paragraphs.
    pub(crate) fn nested(self) -> Self {
        Self {
            nested: true,
            text_float: None,
            ..self
        }
    }

    /// What this anchor admits, for the checks that need no frames.
    pub(crate) fn scope(&self) -> Scope {
        Scope {
            nested: self.nested,
            column_relations_only: self.column_relations_only,
            switched_body: self.switched_body,
        }
    }
}

/// Which objects an anchor admits ([`AnchorCtx::scope`]); also used before layout, where no
/// frames exist yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Scope {
    pub nested: bool,
    pub column_relations_only: bool,
    /// A measured switched body, where B14/B16 do not own a top-level table (ruling
    /// 2026-12-03, second: #730 L1/L2 and round 6 R6-1 measured IN_FRONT/BEHIND tables in that
    /// configuration taking no flow room in two columns).
    pub switched_body: bool,
}

/// The relations the #730 probe measured for an object anchored in a left-column paragraph after
/// the one-to-two switch (L2): horizontal COLUMN or PARA, vertical PARA. PAPER and PAGE there
/// are not measured, so such objects keep main.
fn left_column_measured(pos: &FloatPos) -> bool {
    matches!(pos.horz_rel_to, 2 | 3) && pos.vert_rel_to == 2
}

/// [`object_candidate`] under an anchor's scope.
fn scoped_candidate(control: &hwp_model::Control, scope: Scope) -> Option<Candidate> {
    object_candidate(control, scope.nested, scope.switched_body)
        .filter(|c| !scope.column_relations_only || left_column_measured(&c.pos))
}

/// Where a B20 object paints relative to the body text (design rows Z1-Z3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    /// IN_FRONT_OF_TEXT: after every body item of its page, before notes and furniture.
    Front,
    /// BEHIND_TEXT: before every paragraph background fill on the page (#992). On a page
    /// where a continued BEHIND_TEXT table or the caption of a behind picture draws, after those
    /// fills and before the first body item.
    Behind,
    /// SQUARE or TOP_AND_BOTTOM with the text laid clear of the picture ([`text_float`]): after
    /// every body item, so that the shading of a later paragraph does not cover the picture, and
    /// before every `Front` object of the page.
    Flow,
}

/// A floating object that takes the B20 placement: where it resolves from and where it paints.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct B20Plan {
    pub pos: FloatPos,
    /// The stored width and height, in HWPUNIT.
    size: (i32, i32),
    pub frames: FloatFrames,
    pub layer: Layer,
}

/// A floating object that could take the B20 placement on its own merits, before the paragraph
/// and the anchor are considered (rules B20 and B23, #633).
struct Candidate {
    pos: FloatPos,
    size: (i32, i32),
    layer: Layer,
}

/// The wrap's paint layer: only IN_FRONT_OF_TEXT and BEHIND_TEXT are placed (design rows P10,
/// P12; Q3 for the other kinds). SQUARE and TOP_AND_BOTTOM have no layer: [`text_float`] tells
/// which of them the text flows around.
fn wrap_layer(wrap: hwp_model::TextWrap) -> Option<Layer> {
    match wrap {
        hwp_model::TextWrap::InFrontOfText => Some(Layer::Front),
        hwp_model::TextWrap::BehindText => Some(Layer::Behind),
        _ => None,
    }
}

/// Builds the candidate from a placement whose codes are all named, the object's own offsets
/// and its caption. A caption other than BOTTOM keeps main (P13). A bottom caption with a
/// CENTER or BOTTOM alignment against PAPER or PAGE needs the caption in the extent, measured
/// for pictures (P7) and text boxes (round 5 R5-2) only, so `caption_extent` is false for
/// every other kind (design-150 section 6).
fn candidate(
    placement: &hwp_model::GsoPlacement,
    offsets: (i32, i32),
    size: (i32, i32),
    caption: Option<&hwp_model::Caption>,
    caption_extent: bool,
) -> Option<Candidate> {
    if placement.treat_as_char
        || !hwp_model::control::picture_relations_named(placement)
        || size.0 <= 0
        || size.1 <= 0
    {
        return None;
    }
    let pos = FloatPos {
        vert_rel_to: placement.vert_rel_to,
        horz_rel_to: placement.horz_rel_to,
        vert_align: placement.vert_align,
        horz_align: placement.horz_align,
        vert_offset: offsets.0,
        horz_offset: offsets.1,
    };
    if let Some(cap) = caption
        && (cap.side != hwp_model::CaptionSide::Bottom
            || (!caption_extent && uses_vertical_extent(&pos)))
    {
        return None;
    }
    Some(Candidate {
        pos,
        size,
        layer: wrap_layer(placement.text_wrap)?,
    })
}

/// The one paragraph-anchored SQUARE or TOP_AND_BOTTOM picture of a paragraph, whose room the
/// body text keeps clear (#989).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextFloat {
    pub control_index: usize,
    pub pos: FloatPos,
    /// Width and height in pt.
    pub size: (f32, f32),
    /// Outer margins (left, right, top, bottom) in pt.
    pub margins: [f32; 4],
    /// TOP_AND_BOTTOM: no text beside the picture.
    pub pushes: bool,
}

/// The paragraph's [`TextFloat`], for the configurations Hangul's saved lines were read for:
/// - the picture is the paragraph's only laid object, comes before its text, and has no caption
///   (Hangul puts a picture that follows text beside the line it follows);
/// - its vertical relation is PARA and its horizontal one COLUMN or PARA;
/// - it is not rotated: its corners would leave the box the lines keep clear of;
/// - its vertical offset is not negative (the seal files push no line for a negative one).
pub(crate) fn text_float(para: &hwp_model::Paragraph) -> Option<TextFloat> {
    let mut laid = para
        .controls
        .iter()
        .enumerate()
        .filter(|(_, c)| is_laid_object(c));
    let (control_index, hwp_model::Control::Picture(pic)) = laid.next()? else {
        return None;
    };
    let placement = pic.placement.as_ref()?;
    let pushes = match placement.text_wrap {
        hwp_model::TextWrap::Square => false,
        hwp_model::TextWrap::TopAndBottom => true,
        _ => return None,
    };
    let before_text = para
        .chars
        .iter()
        .map_while(|c| match c {
            hwp_model::HwpChar::ExtCtrl { ctrl_index, .. } => Some(*ctrl_index),
            _ => None,
        })
        .any(|index| index == Some(control_index as u32));
    if laid.next().is_some()
        || !before_text
        || pic.treat_as_char
        || placement.treat_as_char
        || !hwp_model::control::picture_relations_named(placement)
        || placement.vert_rel_to != 2
        || !matches!(placement.horz_rel_to, 2 | 3)
        || pic.vert_offset < 0
        || pic.caption.is_some()
        || pic.rotation.is_some_and(|angle| angle != 0.0)
        || pic.width.0 <= 0
        || pic.height.0 <= 0
    {
        return None;
    }
    let margins = placement
        .picture_settings
        .as_ref()
        .map_or(placement.out_margins, |s| s.out_margins);
    Some(TextFloat {
        control_index,
        pos: FloatPos {
            vert_rel_to: placement.vert_rel_to,
            horz_rel_to: placement.horz_rel_to,
            vert_align: placement.vert_align,
            horz_align: placement.horz_align,
            vert_offset: pic.vert_offset,
            horz_offset: pic.horz_offset,
        },
        size: (pic.width.to_pt() as f32, pic.height.to_pt() as f32),
        margins: margins.map(|m| f32::from(m) / 100.0),
        pushes,
    })
}

/// Whether a table is treat-as-char (inline), read from the same source as
/// [`table_float`]: the HWP5 object-common attr bit 0, else the HWPX placement.
pub(crate) fn table_treat_as_char(table: &hwp_model::Table) -> bool {
    let d = &table.common_data;
    if d.len() < 32 {
        return table.placement.as_ref().is_some_and(|p| p.treat_as_char);
    }
    d[0] & 1 != 0
}

/// The placement, offsets (vertical, horizontal) and outer margins of a floating table: the
/// HWPX placement, or the HWP5 object-common payload (HWP 5.0 §4.3.9 table 69: attr @0, vertical
/// offset @4, horizontal offset @8, outer margins @24).
fn table_float(
    table: &hwp_model::Table,
) -> Option<(hwp_model::GsoPlacement, (i32, i32), [u16; 4])> {
    let d = &table.common_data;
    // An HWP5 table keeps its object-common header, so the header decides whenever it is
    // present. Only a table without one (HWPX) uses `placement`.
    if d.len() < 32 {
        let p = table.placement.as_ref()?;
        return Some((p.clone(), (p.vert_offset, p.horz_offset), p.out_margins));
    }
    let placement = hwp_model::control::picture_placement_from_common_data(d)?;
    let i32_at = |o: usize| i32::from_le_bytes(d[o..o + 4].try_into().expect("24-byte header"));
    let margins = std::array::from_fn(|i| u16::from_le_bytes([d[24 + 2 * i], d[25 + 2 * i]]));
    Some((placement, (i32_at(4), i32_at(8)), margins))
}

/// Whether rule B14/B16 owns the table's position: a PARA TOP vertical relation, a COLUMN or
/// PARA LEFT horizontal relation, and non-negative offsets (`layout::floating_table_margin_shift`).
fn b14_owns(p: &hwp_model::GsoPlacement, offsets: (i32, i32)) -> bool {
    p.vert_rel_to == 2
        && p.vert_align == 0
        && p.horz_align == 0
        && (p.horz_rel_to == 2 || p.horz_rel_to == 3)
        && offsets.0 >= 0
        && offsets.1 >= 0
}

/// The candidate for one control, of any kind (design-150 section 3, A1):
/// - a picture (rows P1-P13, P25);
/// - an HWP5 drawing object (`gso `) laid out as a text box or a text-free shape, from its
///   object-common attribute word (§4.3.9.1 table 70);
/// - an HWPX shape or text box with one shape and its own `hp:pos` (`ShapeGeom::placement`);
/// - a floating equation;
/// - a floating table outside B14/B16 with zero outer margins and no caption (round 4 Q4,
///   round 5 R5-1); nested (`nested`, phase B), B14/B16 do not apply, so a PARA L/T table is a
///   candidate too (round 4 S5/S6). In a measured switched body (`switched_body`, #730)
///   B14/B16 do not apply either: L1/L2 and round 6 R6-1 measured an IN_FRONT/BEHIND table at
///   PARA/COLUMN L/T 10,10 taking no flow room in both columns, at the column edge plus its
///   offsets. One-column B14/B16 are unchanged.
///
/// Native HWPX charts take the placement only for the top-level PARA or PAGE left/top cases
/// recorded in floats pages 10-11. Nested equations, containers and OLE objects keep main.
fn object_candidate(
    control: &hwp_model::Control,
    nested: bool,
    switched_body: bool,
) -> Option<Candidate> {
    match control {
        hwp_model::Control::Picture(pic) => candidate(
            pic.placement.as_ref()?,
            // The offsets live on the picture itself (an edited offset is saved from there).
            (pic.vert_offset, pic.horz_offset),
            (pic.width.0, pic.height.0),
            pic.caption.as_ref(),
            true,
        )
        .filter(|_| !pic.treat_as_char),
        hwp_model::Control::Table(table) => {
            let (placement, offsets, margins) = table_float(table)?;
            // B14/B16 own a top-level table only; nested they keep (0, 0), and round 4 S5/S6
            // measured a nested PARA L/T table at the outer anchor plus its offsets (Q7).
            if table.caption.is_some()
                || margins != [0; 4]
                || (!nested && !switched_body && b14_owns(&placement, offsets))
            {
                return None;
            }
            // A table's height is its laid-out grid; only its width must be positive here.
            candidate(&placement, offsets, (1, 1), None, false)
        }
        hwp_model::Control::Generic(g) if g.chart.is_some() => {
            let chart = g.chart.as_deref()?;
            let pos = &chart.placement;
            // P23: the native HWPX probes used non-flowing IN_FRONT charts with no caption.
            // Hangul's HWP resave represents these as OLE, so it does not establish an HWP
            // chart placement rule.
            if nested
                || switched_body
                || g.caption.is_some()
                || pos.flow_with_text
                || pos.text_wrap != hwp_model::TextWrap::InFrontOfText
                || (pos.vert_align, pos.horz_align) != (0, 0)
                || !matches!((pos.vert_rel_to, pos.horz_rel_to), (1, 1) | (2, 3))
                || chart.data.as_ref()?.validate().is_err()
            {
                return None;
            }
            candidate(
                pos,
                (pos.vert_offset, pos.horz_offset),
                (pos.width, pos.height),
                None,
                false,
            )
        }
        hwp_model::Control::Generic(g) if g.ctrl_id == *b"gso " => {
            let text_box = !g.paragraph_lists.is_empty();
            // A native group (SC_CONTAINER anywhere in the component tree) keeps main, as
            // containers do (design-150 section 6).
            if (!text_box && !crate::shape_draw::has_shape(&g.raw_children))
                || has_container(&g.raw_children)
            {
                return None;
            }
            // Linked text boxes keep main (no Hancom-authored link was measured). Deciding it
            // here keeps F2 and the text-box arm in agreement.
            if text_box {
                let flat: Vec<&hwp_model::Paragraph> = g
                    .paragraph_lists
                    .iter()
                    .flat_map(|l| l.paragraphs.iter())
                    .collect();
                if crate::layout::split_columns(&flat).len() > 1 {
                    return None;
                }
            }
            let b = parse_gso_box(&g.data)?;
            let placement = hwp_model::control::picture_placement_from_attr(b.attr)?;
            let placement = hwp_model::GsoPlacement {
                treat_as_char: b.treat_as_char(),
                ..placement
            };
            candidate(
                &placement,
                (b.vert_offset, b.horz_offset),
                (b.width, b.height),
                g.caption.as_ref(),
                text_box,
            )
        }
        hwp_model::Control::Generic(g)
            if g.container_box.is_none() && g.chart.is_none() && g.gso_shapes.len() == 1 =>
        {
            let s = &g.gso_shapes[0];
            if s.anchored {
                return None;
            }
            candidate(
                s.placement.as_ref()?,
                // The shape's stored box origin is its `hp:pos` offset pair.
                (s.y, s.x),
                (s.w, s.h),
                g.caption.as_ref(),
                !g.paragraph_lists.is_empty(),
            )
        }
        hwp_model::Control::Generic(g)
            if g.container_box.is_none() && g.chart.is_none() && g.gso_shapes.is_empty() =>
        {
            let eq = g.equation.as_ref()?;
            // A nested equation keeps main: round 4 G13 did not isolate its ink (design-150 B1).
            if eq.inline || nested {
                return None;
            }
            let placement = hwp_model::GsoPlacement {
                text_wrap: equation_wrap(g, eq)?,
                ..eq.placement.clone()?
            };
            candidate(
                &placement,
                (eq.y, eq.x),
                (eq.width, eq.height),
                g.caption.as_ref(),
                false,
            )
        }
        _ => None,
    }
}

/// The wrap a floating equation was read with. The equation placement does not carry it (its
/// writers emit a fixed value), so it comes from the source: the HWPX start tag kept in
/// `raw_attrs`, or the HWP5 object-common attribute word in the control payload (§4.3.9.1
/// table 70, bits 21-23). None (main) when neither is present.
fn equation_wrap(
    g: &hwp_model::GenericControl,
    eq: &hwp_model::Equation,
) -> Option<hwp_model::TextWrap> {
    if let Some(raw) = &eq.raw_attrs {
        // The HWPX reader maps a missing or unknown `hp:pos` name to a code, so B23 places an
        // HWPX equation only when all four names are present and named for their axis.
        let pos = eq.raw_props.iter().find(|prop| {
            prop.trim_start()
                .trim_start_matches('<')
                .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .next()
                .is_some_and(|name| name == "pos" || name.ends_with(":pos"))
        })?;
        let named =
            |key: &str, values: &[&str]| xml_attr(pos, key).is_some_and(|v| values.contains(&v));
        if !(named("vertRelTo", &["PAPER", "PAGE", "PARA"])
            && named("horzRelTo", &["PAPER", "PAGE", "COLUMN", "PARA"])
            && named("vertAlign", &["TOP", "CENTER", "BOTTOM"])
            && named("horzAlign", &["LEFT", "CENTER", "RIGHT"]))
        {
            return None;
        }
        let value = raw
            .split(' ')
            .find_map(|pair| pair.strip_prefix("textWrap=\""))?
            .trim_end_matches('"');
        return match value {
            "IN_FRONT_OF_TEXT" => Some(hwp_model::TextWrap::InFrontOfText),
            "BEHIND_TEXT" => Some(hwp_model::TextWrap::BehindText),
            _ => None,
        };
    }
    let b = parse_gso_box(&g.data)?;
    Some(hwp_model::control::hwp5_wrap_from_attr(b.attr))
}

/// The value of attribute `key` in one captured start tag, as XML writes it: any whitespace
/// (line breaks included) around names and `=`, and single or double quotes.
fn xml_attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let body = tag.trim_start().strip_prefix('<')?;
    // Skip the element name.
    let mut rest = body.trim_start_matches(|c: char| !c.is_whitespace() && c != '/' && c != '>');
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') || rest.starts_with('>') {
            return None;
        }
        let name_len = rest.find(|c: char| c == '=' || c.is_whitespace())?;
        let name = &rest[..name_len];
        rest = rest[name_len..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = rest.chars().next().filter(|q| *q == '"' || *q == '\'')?;
        rest = &rest[1..];
        let value_len = rest.find(quote)?;
        let value = &rest[..value_len];
        rest = &rest[value_len + 1..];
        if name == key {
            return Some(value);
        }
    }
}

/// Whether control `index` of `para` is a floating table [`object_candidate`] admits (rule B23),
/// the kind whose body-bottom fit the layout checks before the paragraph's objects are placed.
pub(crate) fn b23_table_candidate(para: &hwp_model::Paragraph, index: usize, scope: Scope) -> bool {
    matches!(para.controls.get(index), Some(c @ hwp_model::Control::Table(_)) if scoped_candidate(c, scope).is_some())
}

/// Whether `control` in a top-level body paragraph is a text box, shape, equation or floating
/// table that takes the B20/B23 placement whenever it gets an anchor ([`object_candidate`]).
/// #713's measured one-to-two column switch admits such a control in its switched body when
/// design row F2 ([`mixed_after_b20`], decided once per paragraph by the caller) does not drop
/// its paragraph. Round 6 (#726, right column) and the #730 probe (left column) measured that
/// none of them takes flow room in either column. A text box, shape or equation that keeps main
/// in a left-column paragraph (a relation L2 did not measure) takes no flow room there either,
/// but a floating table that keeps main flows, so a table is admitted only with the relations
/// that take the placement in both columns ([`left_column_measured`]); the layout also checks
/// that every such table fits the body (Q9). Pictures are checked by the caller.
pub(crate) fn b20_switch_object(control: &hwp_model::Control) -> bool {
    match control {
        hwp_model::Control::Generic(_) => object_candidate(control, false, true).is_some(),
        hwp_model::Control::Table(_) => {
            object_candidate(control, false, true).is_some_and(|c| left_column_measured(&c.pos))
        }
        _ => false,
    }
}

/// Whether a floating picture takes the B20/B23 placement in a switched body: in front of or
/// behind the text, placed from its paragraph (#789 probe P3: no flow room, as #730 L1).
pub(crate) fn b20_switch_picture(control: &hwp_model::Control) -> bool {
    matches!(control, hwp_model::Control::Picture(_))
        && object_candidate(control, false, true).is_some_and(|c| left_column_measured(&c.pos))
}

/// Whether `para` holds nothing but pictures that float in front of or behind the text and that
/// an anchor of this `scope` places. One it does not place is drawn in the flow, from the line.
///
/// Such a paragraph is as tall as an empty one: rule B20 gives its pictures no flow room.
pub(crate) fn only_floating_pictures(para: &hwp_model::Paragraph, scope: Scope) -> bool {
    only_pictures(para, |control| {
        matches!(control, hwp_model::Control::Picture(_))
            && scoped_candidate(control, scope).is_some()
    })
}

/// Whether the paragraph holds pictures that `placed` accepts and nothing else.
pub(crate) fn only_pictures(
    para: &hwp_model::Paragraph,
    placed: impl Fn(&hwp_model::Control) -> bool,
) -> bool {
    // A paragraph read from HWP5 ends with its break; one read from HWPX has none.
    let chars = match para.chars.as_slice() {
        [
            chars @ ..,
            hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::PARA_BREAK),
        ] => chars,
        chars => chars,
    };
    !chars.is_empty()
        && chars.iter().all(|char| {
            matches!(
                char,
                hwp_model::HwpChar::ExtCtrl {
                    code: hwp_model::ctrl_char::OBJECT,
                    ..
                }
            )
        })
        && para.controls.iter().all(placed)
}

/// Whether a native component tree holds a group (SC_CONTAINER, tag 0x56) at any depth.
fn has_container(records: &[hwp_model::OpaqueRecord]) -> bool {
    records
        .iter()
        .any(|r| r.tag == 0x56 || has_container(&r.children))
}

/// A control `layout_para_objects` lays out as an object of its own (for design row F2).
pub(crate) fn is_laid_object(control: &hwp_model::Control) -> bool {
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

/// A laid object that leaves the lines of its paragraph where they are: a picture or a drawn object
/// in front of or behind the text (#989). That holds for a picture whose data is missing too:
/// nothing is drawn for it.
pub(crate) fn beside_flow(control: &hwp_model::Control) -> bool {
    matches!(
        control,
        hwp_model::Control::Picture(_) | hwp_model::Control::Generic(_)
    ) && object_candidate(control, false, false).is_some()
}

/// The one B20 eligibility decision for every kind (rules B20 and B23, #633; design
/// `design-152.md` section 1 and `design-150.md` section 3). Each object arm of
/// `layout_para_objects` asks it for its control; `None` keeps main's placement, flow and paint
/// order.
///
/// Takes the B20 placement only:
/// - an object [`object_candidate`] admits;
/// - with a valid body anchor: a top-level body paragraph's, or that paragraph's anchor handed to
///   its cells and text boxes (`AnchorCtx::nested`, row Q7). `anchor` is `None` in headers,
///   footers, notes and captions and after the anchor was dropped (P16-P18, P22);
/// - when no other object follows a B20-capable one in the same paragraph (F2: the flow of an
///   object after a B20 object is not measured, so the whole paragraph keeps main). The layout
///   checks [`mixed_after_b20`] once per paragraph and passes no anchor for such a paragraph, so
///   this function never rescans the controls.
///
/// Only pictures paint by `layer`; the other kinds keep main's paint order (design-150 A3).
pub(crate) fn b20_plan(
    para: &hwp_model::Paragraph,
    control_index: usize,
    anchor: Option<&AnchorCtx>,
) -> Option<B20Plan> {
    let anchor = anchor?;
    if anchor.text_float == Some(control_index) {
        let float = text_float(para)?;
        return Some(B20Plan {
            pos: float.pos,
            size: (
                (float.size.0 * 100.0).round() as i32,
                (float.size.1 * 100.0).round() as i32,
            ),
            frames: anchor.frames,
            layer: Layer::Flow,
        });
    }
    let c = scoped_candidate(para.controls.get(control_index)?, anchor.scope())?;
    Some(B20Plan {
        pos: c.pos,
        size: c.size,
        frames: anchor.frames,
        layer: c.layer,
    })
}

/// The plan of a floating picture in a header or footer, whose box is `area` (left, top, width,
/// height).
///
/// Hangul 12.30.0 measures both PAPER and PAGE from that box there, not from the paper or the
/// body (gt880-header, gt880-footer, #880). The other relations are not measured in a header or
/// footer, nor is any other kind of object, so those keep the text flow.
pub(crate) fn furniture_plan(
    control: &hwp_model::Control,
    paper: (f32, f32),
    area: (f32, f32, f32, f32),
) -> Option<B20Plan> {
    if !matches!(control, hwp_model::Control::Picture(_)) {
        return None;
    }
    let Candidate {
        mut pos,
        size,
        layer,
    } = object_candidate(control, false, false)?;
    if pos.vert_rel_to > 1 || pos.horz_rel_to > 1 {
        return None;
    }
    (pos.vert_rel_to, pos.horz_rel_to) = (1, 1);
    let (left, top, width, _) = area;
    Some(B20Plan {
        pos,
        frames: FloatFrames {
            paper,
            body: area,
            column: (left, width),
            para: (left, top, width),
        },
        size,
        layer,
    })
}

impl B20Plan {
    /// The left edge of the object on the page, in points.
    pub(crate) fn left(&self) -> f32 {
        let size = (self.size.0 as f32 / 100.0, self.size.1 as f32 / 100.0);
        resolve_float_origin(&self.pos, size, &self.frames).0
    }
}

/// Design row F2: a laid object that is not B20-capable follows a B20-capable one. A
/// candidate the layout will refuse anyway (`refused(control_index)`, a B23 table that fails the
/// body-bottom fit, Q9) counts as not capable, so the gate and the arm agree.
pub(crate) fn mixed_after_b20(
    para: &hwp_model::Paragraph,
    scope: Scope,
    refused: impl Fn(usize) -> bool,
) -> bool {
    let mut seen_b20 = false;
    for (index, control) in para.controls.iter().enumerate() {
        if scoped_candidate(control, scope).is_some() && !refused(index) {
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
    fn decodes_a_box_from_an_annual_report() {
        // Measured: 00406a04 d4120000 c1260000 b4b60000 9d1e0000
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
    fn a_short_payload_gives_no_box() {
        assert!(parse_gso_box(&[0u8; 10]).is_none());
    }
}
