//! Parses a BodyText section stream into a [`Section`].
//!
//! Structure established by measurement (on the fixtures):
//! - The section root is a sequence of PARA_HEADER trees.
//! - A CTRL_HEADER's ctrl_id is **stored reversed** (b"dces" = secd).
//! - Table: under CTRL_HEADER(tbl) come a TABLE record and, per cell,
//!   [LIST_HEADER, PARA_HEADER...] as **siblings**. A LIST_HEADER
//!   opens a new cell, and the paragraphs up to the next LIST_HEADER belong to it.
//! - TABLE's "row size" array is the cell count of each row.

use hwp_model::{
    Caption, CaptionDirection, CaptionSide, Cell, CharKind, CharShapeId, ColumnDef, Control,
    Equation, GenericControl, Hwp5ParagraphChild, HwpChar, HwpUnit, LineSeg, PageDef,
    ParaHeaderInfo, ParaShapeId, Paragraph, ParagraphList, Section, SectionDef, StyleId, Table,
    char_kind,
};

use crate::codec::ByteReader;
use crate::doc_info::to_opaque;
use crate::error::Result;
use crate::record::{RecordNode, tag};

/// Converts a section record tree into a Section.
pub fn parse_section(roots: &[RecordNode]) -> (Section, Vec<String>) {
    let mut section = Section::default();
    let mut warnings = Vec::new();
    for node in roots {
        if node.tag == tag::PARA_HEADER {
            section
                .paragraphs
                .push(parse_paragraph(node, &mut warnings));
        } else {
            warnings.push(format!(
                "섹션 루트에 문단이 아닌 레코드 0x{:03X} — 보존",
                node.tag
            ));
            section.extras.push(to_opaque(node));
        }
    }
    (section, warnings)
}

pub(crate) fn parse_paragraph(node: &RecordNode, warnings: &mut Vec<String>) -> Paragraph {
    let mut para = Paragraph::default();

    // PARA_HEADER payload (22-byte prefix plus a version-dependent tail)
    let mut nchars = None;
    match parse_para_header(&node.data) {
        Ok((shape, style, info, n)) => {
            para.para_shape = shape;
            para.style = style;
            para.header = info;
            nchars = Some(n);
        }
        Err(e) => warnings.push(format!("PARA_HEADER 파싱 실패: {e}")),
    }

    for child in &node.children {
        match child.tag {
            tag::PARA_TEXT => para.chars = decode_para_text(&child.data, warnings),
            tag::PARA_CHAR_SHAPE => {
                let mut r = ByteReader::new(&child.data);
                while r.remaining() >= 8 {
                    let pos = r.read_u32().expect("크기 확인됨");
                    let id = r.read_u32().expect("크기 확인됨");
                    para.char_shape_runs.push((pos, CharShapeId(id as u16)));
                }
            }
            tag::PARA_LINE_SEG => match parse_line_segs(&child.data) {
                Ok(segs) => para.line_segs = segs,
                Err(e) => warnings.push(format!("PARA_LINE_SEG 파싱 실패: {e}")),
            },
            tag::CTRL_HEADER => {
                para.header
                    .hwp5_child_order
                    .push(Hwp5ParagraphChild::Control);
                para.controls.push(parse_control(child, warnings));
            }
            _ => {
                para.header.hwp5_child_order.push(Hwp5ParagraphChild::Extra);
                para.extras.push(to_opaque(child));
            }
        }
    }

    // Position arithmetic check: a strong invariant that exposes a wrong classification table at
    // once
    if let Some(n) = nchars
        && !para.chars.is_empty()
        && para.wchar_len() != n
    {
        warnings.push(format!(
            "문단 WCHAR 수 불일치: PARA_HEADER {n} vs PARA_TEXT 계산 {} — 컨트롤 분류 오류 가능성",
            para.wchar_len()
        ));
    }

    link_controls(&mut para, warnings);
    para
}

fn parse_para_header(data: &[u8]) -> Result<(ParaShapeId, StyleId, ParaHeaderInfo, u32)> {
    let mut r = ByteReader::new(data);
    let nchars_raw = r.read_u32()?;
    let ctrl_mask = r.read_u32()?;
    let para_shape = ParaShapeId(r.read_u16()?);
    let style = StyleId(u16::from(r.read_u8()?));
    let break_type = r.read_u8()?;
    let _char_shape_count = r.read_u16()?;
    let _range_tag_count = r.read_u16()?;
    let _line_seg_count = r.read_u16()?;
    let instance_id = r.read_u32()?;
    let info = ParaHeaderInfo {
        chars_flags: (nchars_raw >> 24 & 0x80) as u8,
        ctrl_mask,
        break_type,
        instance_id,
        tail: r.take_rest().to_vec(),
        hwp5_child_order: Vec::new(),
    };
    Ok((para_shape, style, info, nchars_raw & 0x7FFF_FFFF))
}

/// Decodes PARA_TEXT. The control-character classification table drives the position arithmetic.
fn decode_para_text(data: &[u8], warnings: &mut Vec<String>) -> Vec<HwpChar> {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    if !data.len().is_multiple_of(2) {
        warnings.push("PARA_TEXT 길이가 홀수 — 마지막 바이트 무시".to_string());
    }

    let mut chars = Vec::new();
    let mut i = 0usize;
    while i < units.len() {
        let u = units[i];
        if u < 32 {
            match char_kind(u) {
                CharKind::Char => {
                    chars.push(HwpChar::CharCtrl(u));
                    i += 1;
                }
                CharKind::Inline | CharKind::Extended => {
                    if i + 8 > units.len() {
                        warnings.push(format!(
                            "컨트롤 문자 {u}의 8 WCHAR가 잘림 (남은 {}개) — 중단",
                            units.len() - i
                        ));
                        break;
                    }
                    // [code, 6 WCHARs of info, code]: the info part is kept as bytes
                    let payload: Vec<u8> = units[i + 1..i + 7]
                        .iter()
                        .flat_map(|w| w.to_le_bytes())
                        .collect();
                    if units[i + 7] != u {
                        warnings.push(format!(
                            "컨트롤 문자 {u}의 닫는 코드 불일치 ({})",
                            units[i + 7]
                        ));
                    }
                    if char_kind(u) == CharKind::Inline {
                        chars.push(HwpChar::InlineCtrl { code: u, payload });
                    } else {
                        // The first 4 bytes are the reversed ctrl_id
                        let mut ctrl_id = [payload[0], payload[1], payload[2], payload[3]];
                        ctrl_id.reverse();
                        chars.push(HwpChar::ExtCtrl {
                            code: u,
                            ctrl_id,
                            payload,
                            ctrl_index: None,
                        });
                    }
                    i += 8;
                }
            }
        } else if (0xD800..0xDC00).contains(&u) {
            // Surrogate pair
            if i + 1 < units.len() && (0xDC00..0xE000).contains(&units[i + 1]) {
                let c = char::decode_utf16([u, units[i + 1]])
                    .next()
                    .and_then(|r| r.ok())
                    .unwrap_or(char::REPLACEMENT_CHARACTER);
                chars.push(HwpChar::Text(c));
                i += 2;
            } else {
                warnings.push(format!("짝 없는 서로게이트 0x{u:04X}"));
                chars.push(HwpChar::Text(char::REPLACEMENT_CHARACTER));
                i += 1;
            }
        } else if (0xDC00..0xE000).contains(&u) {
            warnings.push(format!("짝 없는 서로게이트 0x{u:04X}"));
            chars.push(HwpChar::Text(char::REPLACEMENT_CHARACTER));
            i += 1;
        } else {
            chars.push(HwpChar::Text(
                char::from_u32(u32::from(u)).unwrap_or(char::REPLACEMENT_CHARACTER),
            ));
            i += 1;
        }
    }
    chars
}

fn parse_line_segs(data: &[u8]) -> Result<Vec<LineSeg>> {
    let mut r = ByteReader::new(data);
    let mut segs = Vec::with_capacity(data.len() / 36);
    while r.remaining() >= 36 {
        segs.push(LineSeg {
            text_start: r.read_u32()?,
            v_pos: r.read_i32()?,
            line_height: r.read_i32()?,
            text_height: r.read_i32()?,
            baseline_gap: r.read_i32()?,
            line_spacing: r.read_i32()?,
            col_start: r.read_i32()?,
            seg_width: r.read_i32()?,
            flags: r.read_u32()?,
        });
    }
    Ok(segs)
}

/// Links ExtCtrl chars to CTRL_HEADER records in order of appearance and cross-checks ctrl_id.
/// Hangul writes a memo field's inline char as `%%me` but its CTRL_HEADER as `%unk`, measured
/// on every memo file saved by Hangul (07-hangul-compat-rules), so that pair is not a mismatch.
fn link_controls(para: &mut Paragraph, warnings: &mut Vec<String>) {
    let mut next = 0u32;
    let control_ids: Vec<[u8; 4]> = para.controls.iter().map(Control::ctrl_id).collect();
    for ch in &mut para.chars {
        if let HwpChar::ExtCtrl {
            ctrl_id,
            ctrl_index,
            ..
        } = ch
        {
            if (next as usize) < control_ids.len() {
                let expected = control_ids[next as usize];
                if *ctrl_id != expected && !(ctrl_id == b"%%me" && &expected == b"%unk") {
                    warnings.push(format!(
                        "ExtCtrl ctrl_id 불일치: 텍스트 {:?} vs CTRL_HEADER {:?}",
                        String::from_utf8_lossy(ctrl_id),
                        String::from_utf8_lossy(&expected),
                    ));
                }
                *ctrl_index = Some(next);
                next += 1;
            } else {
                warnings.push(format!(
                    "ExtCtrl {:?}에 대응하는 CTRL_HEADER 없음",
                    String::from_utf8_lossy(ctrl_id)
                ));
            }
        }
    }
    if (next as usize) < para.controls.len() {
        warnings.push(format!(
            "CTRL_HEADER {}개가 텍스트의 ExtCtrl과 연결되지 않음",
            para.controls.len() - next as usize
        ));
    }
}

fn parse_control(node: &RecordNode, warnings: &mut Vec<String>) -> Control {
    if node.data.len() < 4 {
        warnings.push("CTRL_HEADER 페이로드가 4바이트 미만".to_string());
        return Control::Generic(GenericControl {
            ctrl_id: *b"????",
            data: node.data.clone(),
            paragraph_lists: Vec::new(),
            extras: node.children.iter().map(to_opaque).collect(),
            raw_children: node.children.iter().map(to_opaque).collect(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        });
    }
    let mut ctrl_id = [node.data[0], node.data[1], node.data[2], node.data[3]];
    ctrl_id.reverse(); // stored reversed, so flip to forward order
    let rest = node.data[4..].to_vec();

    match &ctrl_id {
        b"secd" => Control::SectionDef(parse_section_def(rest, &node.children, warnings)),
        b"tbl " => Control::Table(parse_table(rest, &node.children, warnings)),
        // Interpret a drawing object as an image when it has a picture record
        // and no text-box paragraphs. Direct caption records do not count as
        // text-box content (table 71).
        b"gso "
            if !node.children.iter().any(|c| match c.tag {
                tag::LIST_HEADER | tag::PARA_HEADER => false,
                _ => subtree_has_paragraphs(c),
            }) && find_picture_record(&node.children).is_some() =>
        {
            match parse_picture_gso(&rest, &node.children, warnings) {
                Ok(p) => Control::Picture(p),
                Err(e) => {
                    warnings.push(format!("그림 개체 파싱 실패: {e}"));
                    Control::Generic(parse_generic(ctrl_id, rest, &node.children, warnings))
                }
            }
        }
        _ => Control::Generic(parse_generic(ctrl_id, rest, &node.children, warnings)),
    }
}

/// Finds the SHAPE_COMPONENT_PICTURE record in a subtree.
fn find_picture_record(children: &[RecordNode]) -> Option<&RecordNode> {
    for child in children {
        if child.tag == tag::SHAPE_COMPONENT_PICTURE {
            return Some(child);
        }
        if let Some(found) = find_picture_record(&child.children) {
            return Some(found);
        }
    }
    None
}

/// Parses the 22-byte caption LIST_HEADER payload (tables 71-73), matching
/// pyhwp `tagid56_list_header.TableCaption`:
/// paragraph count i32 + listflags u32 (table 65 direction bits 0-2) +
/// caption flags u32 (table 73 side bits 0-1 and full-width bit 2) + caption
/// width HWPUNIT + gap HWPUNIT16 + maximum text extent HWPUNIT.
fn parse_caption_header(data: &[u8]) -> Result<Caption> {
    let mut r = ByteReader::new(data);
    let _para_count = r.read_i32()?;
    let list_attr = r.read_u32()?;
    let flags = r.read_u32()?;
    let width = r.read_i32()?;
    let gap = r.read_u16()?;
    let max_width = r.read_i32()?;
    Ok(Caption {
        side: match flags & 0x3 {
            0 => CaptionSide::Left,
            1 => CaptionSide::Right,
            2 => CaptionSide::Top,
            _ => CaptionSide::Bottom,
        },
        direction: if list_attr & 0x7 == 1 {
            CaptionDirection::Vertical
        } else {
            CaptionDirection::Horizontal
        },
        gap: i32::from(gap),
        // Bit 2 means full-size through margins, so explicit width is unused.
        width: if flags & 0x4 != 0 {
            None
        } else {
            Some(width.max(0) as u32)
        },
        last_width: max_width.max(0) as u32,
        paragraphs: Vec::new(),
    })
}

/// Separates a caption LIST_HEADER and following paragraphs from direct GSO
/// children. Direct GSO LIST_HEADER records are captions; text-box lists are
/// nested under SHAPE_COMPONENT (pyhwp `GShapeObjectCaption`). Consumed nodes
/// are omitted from extras.
fn take_gso_caption(
    children: &[RecordNode],
    warnings: &mut Vec<String>,
) -> (Option<Caption>, Vec<hwp_model::OpaqueRecord>) {
    let mut caption: Option<Caption> = None;
    // Only consecutive direct paragraphs after LIST_HEADER belong to the caption.
    let mut caption_open = false;
    let mut extras = Vec::new();
    for child in children {
        match child.tag {
            tag::LIST_HEADER if caption.is_none() => match parse_caption_header(&child.data) {
                Ok(c) => {
                    caption = Some(c);
                    caption_open = true;
                }
                Err(e) => {
                    warnings.push(format!("캡션 LIST_HEADER 파싱 실패: {e}"));
                    extras.push(to_opaque(child));
                }
            },
            tag::PARA_HEADER if caption_open => {
                let para = parse_paragraph(child, warnings);
                caption
                    .as_mut()
                    .expect("caption_open이면 Some")
                    .paragraphs
                    .push(para);
            }
            _ => {
                caption_open = false;
                extras.push(to_opaque(child));
            }
        }
    }
    (caption, extras)
}

/// gso picture object: extracts the object common attributes (size) and the picture record's
/// BinItem ID.
///
/// Picture object attribute layout (spec table 91): border color(4) + width(4) + attribute(4)
/// + 4 corner points(32) + crop(16) + inner margin(8) + brightness(1) + contrast(1) + effect(1)
/// + **BinItem ID (2 bytes)** at offset 71, followed by border alpha (1 byte)
///   and instance ID (4 bytes)
/// + variable picture-effect data from tables 107-108, with flags at byte 78.
fn parse_picture_gso(
    common: &[u8],
    children: &[RecordNode],
    warnings: &mut Vec<String>,
) -> Result<hwp_model::Picture> {
    // Object common attributes (table 69): attribute(4) vert offset(4) horz offset(4) width(4)
    // height(4) z-order(4)
    let mut r = ByteReader::new(common);
    let attr = r.read_u32()?;
    let vert_offset = r.read_i32()?;
    let horz_offset = r.read_i32()?;
    let width = HwpUnit(r.read_i32()?);
    let height = HwpUnit(r.read_i32()?);
    // z-order follows width/height (@20), the same layout as GsoPlacement (table 69). Damaged or
    // short data falls back to 0.
    let z_order = r.read_i32().unwrap_or(0).max(0) as u32;

    let pic_node = find_picture_record(children)
        .ok_or_else(|| crate::error::Hwp5Error::MalformedRecord("그림 레코드 없음".into()))?;
    let pd = &pic_node.data;
    let mut pr = ByteReader::new(pd);
    pr.read_bytes(71)?;
    let bin_id = pr.read_u16()?;

    // The crop rectangle at byte 44 uses source-image HWPUNIT coordinates.
    // Normalize a full natural-size crop to None so synthesized records and
    // the semantic no-crop representation compare equally.
    let rd_i32 = |o: usize| -> Option<i32> {
        pd.get(o..o + 4)
            .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let crop = match (rd_i32(44), rd_i32(48), rd_i32(52), rd_i32(56)) {
        (Some(l), Some(t), Some(r_), Some(b)) => {
            let natural = (rd_i32(82), rd_i32(86));
            let full =
                matches!(natural, (Some(nw), Some(nh)) if l == 0 && t == 0 && r_ == nw && b == nh);
            if full {
                None
            } else {
                Some([l as f32, t as f32, r_ as f32, b as f32])
            }
        }
        _ => None,
    };
    let brightness = pd.get(68).map(|&v| (v as i8).clamp(-100, 100)).unwrap_or(0);
    let contrast = pd.get(69).map(|&v| (v as i8).clamp(-100, 100)).unwrap_or(0);
    let effect_flags = rd_i32(78).map(|v| v as u32).unwrap_or(0);
    // Discard the stream when flags are zero, including the writer's 13-byte constant block.
    let effects_raw = if effect_flags != 0 {
        pd.get(78..).unwrap_or(&[]).to_vec()
    } else {
        Vec::new()
    };
    // Rotation lives in the parent SHAPE_COMPONENT matrix, not the picture record.
    let rotation = children
        .iter()
        .find(|c| c.tag == tag::SHAPE_COMPONENT)
        .and_then(|sc| gso_rotation_deg(&sc.data));
    // Table 71 caption: direct GSO LIST_HEADER plus following paragraphs.
    let (caption, extras) = take_gso_caption(children, warnings);

    Ok(hwp_model::Picture {
        instance_id: None,
        common_data: common.to_vec(),
        width,
        height,
        treat_as_char: attr & 1 != 0,
        // Floating (in front of text) picture placement carried over (GE-9): the vertical and
        // horizontal offsets and z-order become real values. Same table 69 layout as the
        // GsoPlacement GE-8 wrote for TABLE. The hwpx writer emits them as the floating
        // `<hp:pos>`/zOrder. The raw common_data is left untouched, so hwp5 to hwp5 identity
        // re-serialization stays lossless.
        z_order,
        vert_offset,
        horz_offset,
        description: parse_gso_description(common),
        crop,
        flip: 0, // The HWP5 flip bit is unverified; only HWPX populates it for now.
        rotation,
        brightness,
        contrast,
        effect_flags,
        effects_raw,
        // Rule B20 (#633): a floating picture keeps its relations, alignment and wrap across
        // formats. Offsets, size and z-order stay on the Picture.
        placement: hwp_model::control::picture_placement_from_common_data(common),
        caption,
        bin_ref: hwp_model::BinRef::Id(hwp_model::BinDataId(bin_id)),
        extras,
    })
}

/// Extracts rotation in degrees from a SHAPE_COMPONENT transform matrix.
/// The measured layout is `[CHID x2 or x1] + object properties + translation
/// (48 bytes) + (scale 48 + rotation 48) x count`, matching
/// `shape_draw::parse_style`. The result is clockwise-positive in y-down
/// coordinates; magnitudes below 0.01 degrees return `None`.
fn gso_rotation_deg(d: &[u8]) -> Option<f32> {
    let rd_u16 =
        |o: usize| -> Option<u16> { d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])) };
    let rd_f64 = |o: usize| -> Option<f64> {
        d.get(o..o + 8)
            .and_then(|b| b.try_into().ok())
            .map(f64::from_le_bytes)
    };
    if d.len() < 8 {
        return None;
    }
    // Top-level records repeat CHID twice; grouped members contain it once.
    let base = if d[0..4] == d[4..8] { 8 } else { 4 };
    let cnt = rd_u16(base + 42)? as usize;
    // Linear part [a b; d e]: x'=a*x+b*y+c, y'=d*x+e*y+f.
    let mat = |o: usize| -> Option<(f64, f64, f64, f64)> {
        Some((rd_f64(o)?, rd_f64(o + 8)?, rd_f64(o + 24)?, rd_f64(o + 32)?))
    };
    let (ta, tb, td, te) = mat(base + 44)?;
    let pair = base + 44 + 48 + cnt.saturating_sub(1) * 96;
    let (a, dd) = if d.len() >= pair + 96 {
        // Compose only the linear part of m = translation * (scale * rotation).
        let (sa, sb, sd, se) = mat(pair)?;
        let (ra, rb, rd, re) = mat(pair + 48)?;
        let (ma, _mb, md, _me) = (
            sa * ra + sb * rd,
            sa * rb + sb * re,
            sd * ra + se * rd,
            sd * rb + se * re,
        );
        (ta * ma + tb * md, td * ma + te * md)
    } else {
        (ta, td)
    };
    let deg = dd.atan2(a).to_degrees();
    (deg.abs() >= 0.01).then_some(deg as f32)
}

/// HWP5 common object property (table 69) description BSTR.
///
/// `common` excludes the four-byte reversed control id, so the UTF-16 length
/// is at byte 40 and the payload starts at byte 42. Older/short or malformed
/// records remain losslessly available in `common_data`; they simply do not
/// expose a semantic description.
fn parse_gso_description(common: &[u8]) -> Option<String> {
    let len = usize::from(u16::from_le_bytes([*common.get(40)?, *common.get(41)?]));
    if len == 0 {
        return None;
    }
    let bytes = common.get(42..42usize.checked_add(len.checked_mul(2)?)?)?;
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

fn parse_section_def(
    data: Vec<u8>,
    children: &[RecordNode],
    warnings: &mut Vec<String>,
) -> SectionDef {
    let mut def = SectionDef {
        data,
        page: None,
        extras: Vec::new(),
        // A section from hwp5 has no raw hwpx children (the writer emits its constant template).
        secpr_raw_children: Vec::new(),
        secpr_xmlns: Vec::new(),
        footnote_shape_raw: None,
        endnote_shape_raw: None,
        page_border_fills_raw: Vec::new(),
    };
    for child in children {
        if child.tag == tag::PAGE_DEF {
            match parse_page_def(&child.data) {
                Ok(p) => def.page = Some(p),
                Err(e) => {
                    warnings.push(format!("PAGE_DEF 파싱 실패: {e}"));
                    def.extras.push(to_opaque(child));
                }
            }
        } else {
            // FOOTNOTE_SHAPE and PAGE_BORDER_FILL stay in extras as they are (the identity source
            // of truth), with a **parallel** copy in the raw fields for cross-format conversion. In
            // measured genuine order the first FOOTNOTE_SHAPE is the footnote's and the second the
            // endnote's.
            if child.tag == tag::FOOTNOTE_SHAPE {
                if def.footnote_shape_raw.is_none() {
                    def.footnote_shape_raw = Some(child.data.clone());
                } else if def.endnote_shape_raw.is_none() {
                    def.endnote_shape_raw = Some(child.data.clone());
                }
            } else if child.tag == tag::PAGE_BORDER_FILL {
                def.page_border_fills_raw.push(child.data.clone());
            }
            def.extras.push(to_opaque(child));
        }
    }
    def
}

fn parse_page_def(data: &[u8]) -> Result<PageDef> {
    let mut r = ByteReader::new(data);
    Ok(PageDef {
        width: HwpUnit(r.read_i32()?),
        height: HwpUnit(r.read_i32()?),
        margin_left: HwpUnit(r.read_i32()?),
        margin_right: HwpUnit(r.read_i32()?),
        margin_top: HwpUnit(r.read_i32()?),
        margin_bottom: HwpUnit(r.read_i32()?),
        margin_header: HwpUnit(r.read_i32()?),
        margin_footer: HwpUnit(r.read_i32()?),
        gutter: HwpUnit(r.read_i32()?),
        attr: r.read_u32()?,
    })
}

fn parse_table(common_data: Vec<u8>, children: &[RecordNode], warnings: &mut Vec<String>) -> Table {
    let mut table = Table {
        instance_id: None,
        common_data,
        placement: None,
        attr: 0,
        rows: 0,
        cols: 0,
        cell_spacing: 0,
        // The TABLE record overwrites these. If it cannot be parsed the table keeps Hangul's
        // default margins, not a zero, so a zero the model reports is a stated zero (#893).
        inner_margins: hwp_model::control::DEFAULT_CELL_MARGINS,
        row_cell_counts: Vec::new(),
        border_fill: hwp_model::BorderFillId(0),
        table_tail: Vec::new(),
        cells: Vec::new(),
        caption: None,
        extras: Vec::new(),
    };
    let mut current_cell: Option<Cell> = None;
    let mut current_caption: Option<Caption> = None;
    // Distinguish caption and cell LIST_HEADER records using pyhwp's measured
    // ordering: a header before TABLE is a caption; later headers are cells.
    // A header after the declared cell count is also treated as a caption, unless it has the size
    // of a cell header: then it is a cell the row counts leave out, such as one that starts past
    // the last row (#913).
    let mut seen_table_record = false;
    let mut declared_cells: Option<usize> = None;

    for child in children {
        match child.tag {
            tag::TABLE => {
                if let Some(cap) = current_caption.take() {
                    table.caption = Some(cap);
                }
                seen_table_record = true;
                match parse_table_record(&child.data, &mut table) {
                    Ok(()) => {
                        declared_cells =
                            Some(table.row_cell_counts.iter().map(|&c| c as usize).sum());
                    }
                    Err(e) => {
                        warnings.push(format!("TABLE 레코드 파싱 실패: {e}"));
                        table.extras.push(to_opaque(child));
                    }
                }
            }
            tag::LIST_HEADER => {
                let filled = declared_cells.is_some_and(|d| {
                    !is_cell_list_header(&child.data)
                        && d > 0
                        && table.cells.len() + usize::from(current_cell.is_some()) >= d
                });
                let is_caption = (!seen_table_record || filled)
                    && table.caption.is_none()
                    && current_caption.is_none();
                if is_caption {
                    if let Some(done) = current_cell.take() {
                        table.cells.push(done);
                    }
                    match parse_caption_header(&child.data) {
                        Ok(cap) => current_caption = Some(cap),
                        Err(e) => {
                            warnings.push(format!("캡션 LIST_HEADER 파싱 실패: {e}"));
                            table.extras.push(to_opaque(child));
                        }
                    }
                    continue;
                }
                if let Some(cap) = current_caption.take() {
                    table.caption = Some(cap);
                }
                if let Some(done) = current_cell.take() {
                    table.cells.push(done);
                }
                match parse_cell_header(&child.data) {
                    Ok(cell) => current_cell = Some(cell),
                    Err(e) => {
                        warnings.push(format!("셀 LIST_HEADER 파싱 실패: {e}"));
                        table.extras.push(to_opaque(child));
                    }
                }
            }
            tag::PARA_HEADER => {
                let para = parse_paragraph(child, warnings);
                if let Some(cap) = &mut current_caption {
                    cap.paragraphs.push(para);
                    continue;
                }
                match &mut current_cell {
                    Some(cell) => cell.paragraphs.push(para),
                    None => {
                        warnings.push("셀 밖의 문단 — LIST_HEADER 누락".to_string());
                        table.extras.push(to_opaque(child));
                    }
                }
            }
            _ => table.extras.push(to_opaque(child)),
        }
    }
    if let Some(cap) = current_caption.take() {
        table.caption = Some(cap);
    }
    if let Some(done) = current_cell.take() {
        table.cells.push(done);
    }
    // Carry the object common attributes (table 69) over as the placement (GsoPlacement), so the
    // hwpx writer emits treatAsChar, sz and pos from them. A hard-coded treatAsChar=1 (like a
    // character) placed even a long table whose original is floating (0) as "one character", which
    // blocks page splitting and runs past the bottom (established by direct comparison with the
    // ground truth, GE-8). hwp5 to hwp5 re-serialization writes the raw common_data as is, so the
    // lossless round trip (identity) is unaffected.
    table.placement = parse_gso_common_placement(&table.common_data);
    table
}

/// The text wrap in object-common attribute bits 21-23, as Hancom writes it (rule B20,
/// #633): 0 SQUARE, 1 TOP_AND_BOTTOM, 2 BEHIND_TEXT, 3 IN_FRONT_OF_TEXT. Each code pairs a
/// Hancom-saved `.hwp` with the `textWrap` of the same object in its `.hwpx` save (for
/// example 0x040a4108, 0x042a4108, 0x044a4108, 0x046a4000). Codes 4-7 have no measured
/// meaning and are kept as read.
pub fn text_wrap_from_attr(attr: u32) -> hwp_model::TextWrap {
    hwp_model::control::hwp5_wrap_from_attr(attr)
}

/// The HWP5 code for a text wrap (the inverse of [`text_wrap_from_attr`]), or None for a
/// mode with no measured HWP5 code (TIGHT, THROUGH).
pub fn text_wrap_code(wrap: hwp_model::TextWrap) -> Option<u32> {
    hwp_model::control::hwp5_wrap_code(wrap)
}

/// Parses the object-common attributes (§4.3.9.1 table 69, payload without ctrl_id) into a
/// placement. Layout: attribute u32 (table 70), vertical/horizontal offset i32, width/height
/// i32, z-order i32, outer margins u16 x 4. Under 24 bytes it returns None (synthesized or
/// damaged, and the writer falls back to defaults).
pub fn parse_gso_common_placement(common: &[u8]) -> Option<hwp_model::GsoPlacement> {
    if common.len() < 24 {
        return None;
    }
    let mut r = ByteReader::new(common);
    let attr = r.read_u32().ok()?;
    let vert_offset = r.read_i32().ok()?;
    let horz_offset = r.read_i32().ok()?;
    let width = r.read_i32().ok()?;
    let height = r.read_i32().ok()?;
    let z_order = r.read_i32().ok()?;
    let out_margins = r.read_u16_array::<4>().unwrap_or([0; 4]);
    Some(hwp_model::GsoPlacement {
        treat_as_char: attr & 1 != 0,
        affect_line_spacing: (attr >> 2) & 1 != 0,
        flow_with_text: (attr >> 13) & 1 != 0,
        hold_anchor: false,
        vert_rel_to: ((attr >> 3) & 0x3) as u8,
        horz_rel_to: ((attr >> 8) & 0x3) as u8,
        vert_align: ((attr >> 5) & 0x7) as u8,
        horz_align: ((attr >> 10) & 0x7) as u8,
        // The table's text wrap, bits 21-23 (#802): the placement is derived only for
        // tables, and the HWPX writer emits the wrap from it.
        text_wrap: hwp_model::control::hwp5_wrap_from_attr(attr),
        vert_offset,
        horz_offset,
        z_order,
        width,
        height,
        out_margins,
        picture_settings: None,
    })
}

fn parse_table_record(data: &[u8], table: &mut Table) -> Result<()> {
    let mut r = ByteReader::new(data);
    table.attr = r.read_u32()?;
    table.rows = r.read_u16()?;
    table.cols = r.read_u16()?;
    table.cell_spacing = r.read_u16()?;
    table.inner_margins = r.read_u16_array::<4>()?;
    table.row_cell_counts = (0..table.rows)
        .map(|_| r.read_u16())
        .collect::<Result<_>>()?;
    table.border_fill = hwp_model::BorderFillId(r.read_u16()?);
    table.table_tail = r.take_rest().to_vec();
    Ok(())
}

/// Whether a table's LIST_HEADER payload is long enough for the fixed cell fields that
/// [`parse_cell_header`] reads (34 bytes). Caption headers are shorter: over 1,424 tables in 298
/// local files, captions have 22 or 30 bytes and cells at least 46 (#913).
pub(crate) fn is_cell_list_header(data: &[u8]) -> bool {
    data.len() >= 34
}

/// Cell LIST_HEADER: paragraph count i32 + attribute u32 + cell attributes (measured 46-byte
/// layout).
fn parse_cell_header(data: &[u8]) -> Result<Cell> {
    let mut r = ByteReader::new(data);
    let _para_count = r.read_i32()?;
    let list_attr = r.read_u32()?;
    let col = r.read_u16()?;
    let row = r.read_u16()?;
    let col_span = r.read_u16()?;
    let row_span = r.read_u16()?;
    let width = HwpUnit(r.read_i32()?);
    let height = HwpUnit(r.read_i32()?);
    let margins = r.read_u16_array::<4>()?;
    let border_fill = hwp_model::BorderFillId(r.read_u16()?);
    Ok(Cell {
        origin: Default::default(),
        list_attr,
        col,
        row,
        col_span,
        row_span,
        width,
        height,
        margins,
        border_fill,
        header_tail: r.take_rest().to_vec(),
        paragraphs: Vec::new(),
    })
}

/// Reads a control kept as raw records (`GenericControl::raw_children`) back the way a `.hwp`
/// output gives it (rule B20, #633): the HWP5 writer emits a CTRL_HEADER of the reversed
/// control ID and `data`, with those records as children, unchanged; this builds that node and
/// runs the normal `parse_control` on it, so the result may be a Picture, Table or Generic as
/// on any read.
pub fn read_raw_control(ctrl_id: [u8; 4], data: &[u8], raw: &[hwp_model::OpaqueRecord]) -> Control {
    let mut header = ctrl_id;
    header.reverse();
    let mut payload = header.to_vec();
    payload.extend_from_slice(data);
    let node = RecordNode {
        tag: tag::CTRL_HEADER,
        data: payload,
        children: raw.iter().map(opaque_to_record_node).collect(),
    };
    parse_control(&node, &mut Vec::new())
}

fn opaque_to_record_node(o: &hwp_model::OpaqueRecord) -> RecordNode {
    RecordNode {
        tag: o.tag,
        data: o.data.clone(),
        children: o.children.iter().map(opaque_to_record_node).collect(),
    }
}

pub(crate) fn parse_generic(
    ctrl_id: [u8; 4],
    data: Vec<u8>,
    children: &[RecordNode],
    warnings: &mut Vec<String>,
) -> GenericControl {
    // Column definition (cold): parse ColumnDef from the CTRL_HEADER payload (for renderer column
    // layout).
    let column_def = if &ctrl_id == b"cold" {
        parse_coldef(&data)
    } else {
        None
    };
    // Equation (eqed): the child EQEDIT record's script plus the common attributes (size) give an
    // Equation (for render typesetting).
    let equation = if &ctrl_id == b"eqed" {
        parse_eqed(&data, children).map(Box::new)
    } else {
        None
    };
    // A direct GSO LIST_HEADER is a caption (table 71, pyhwp
    // GShapeObjectCaption). Keep its range out of ordinary text-box lists.
    // An equation's direct LIST_HEADER is its caption the same way (genuine eqed, #831).
    let (caption, caption_range) = if &ctrl_id == b"gso " || &ctrl_id == b"eqed" {
        parse_direct_gso_caption(children, warnings)
    } else {
        (None, None)
    };
    let mut g = GenericControl {
        ctrl_id,
        data,
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        // Keep the original child subtree nested as is, for lossless re-serialization.
        raw_children: children.iter().map(to_opaque).collect(),
        gso_shapes: Vec::new(),
        equation,
        column_def,
        caption,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    };
    if let Some((start, end)) = caption_range {
        collect_paragraph_lists(&children[..start], &mut g, warnings);
        collect_paragraph_lists(&children[end..], &mut g, warnings);
    } else {
        collect_paragraph_lists(children, &mut g, warnings);
    }
    g
}

fn parse_direct_gso_caption(
    children: &[RecordNode],
    warnings: &mut Vec<String>,
) -> (Option<Caption>, Option<(usize, usize)>) {
    let Some(start) = children
        .iter()
        .position(|child| child.tag == tag::LIST_HEADER)
    else {
        return (None, None);
    };
    let mut caption = match parse_caption_header(&children[start].data) {
        Ok(caption) => caption,
        Err(error) => {
            warnings.push(format!("Failed to parse caption LIST_HEADER: {error}"));
            return (None, None);
        }
    };
    let mut end = start + 1;
    while let Some(child) = children
        .get(end)
        .filter(|child| child.tag == tag::PARA_HEADER)
    {
        caption.paragraphs.push(parse_paragraph(child, warnings));
        end += 1;
    }
    (Some(caption), Some((start, end)))
}

/// Lift the common object geometry and EQEDIT properties while retaining the raw subtree.
fn parse_eqed(data: &[u8], children: &[RecordNode]) -> Option<Equation> {
    let mut equation = find_eqedit(children)?;
    let mut common = ByteReader::new(data);
    let attr = common.read_u32().unwrap_or(0);
    equation.inline = attr & 1 != 0;
    equation.y = common.read_i32().unwrap_or(0);
    equation.x = common.read_i32().unwrap_or(0);
    equation.width = common.read_i32().unwrap_or(0).max(0);
    equation.height = common.read_i32().unwrap_or(0).max(0);
    if data.len() >= 32 {
        equation.placement = Some(hwp_model::GsoPlacement {
            treat_as_char: equation.inline,
            affect_line_spacing: attr & 4 != 0,
            flow_with_text: attr & (1 << 13) != 0,
            vert_rel_to: ((attr >> 3) & 3) as u8,
            vert_align: ((attr >> 5) & 7) as u8,
            horz_rel_to: ((attr >> 8) & 3) as u8,
            horz_align: ((attr >> 10) & 7) as u8,
            vert_offset: equation.y,
            horz_offset: equation.x,
            z_order: common.read_i32().unwrap_or(0),
            width: equation.width,
            height: equation.height,
            out_margins: common.read_u16_array().unwrap_or_default(),
            ..Default::default()
        });
        if data.len() >= 42 {
            let mut description = ByteReader::new(&data[40..]);
            equation.description = description
                .read_hwp_string()
                .ok()
                .filter(|value| !value.is_empty());
        }
    }
    Some(equation)
}

fn find_eqedit(children: &[RecordNode]) -> Option<Equation> {
    for child in children {
        if child.tag == tag::EQEDIT {
            let mut data = ByteReader::new(&child.data);
            if let (Ok(props), Ok(script_len)) = (data.read_u32(), data.read_u16()) {
                let script_units = usize::from(script_len).min(data.remaining() / 2);
                let script =
                    String::from_utf16_lossy(&data.read_wchars(script_units).unwrap_or_default());
                // HWP 5.0 §4.3.9.3, table 105. Saved equation-ampersand-groundtruth.hwp
                // has a zero WORD after baseline, followed by two length-prefixed strings.
                let base_unit = data.read_u32().unwrap_or(0);
                let text_color = data.read_u32().unwrap_or(0);
                let baseline = data.read_u16().unwrap_or(0) as i16;
                let (version, font_name) = if data.read_u16().is_ok() {
                    (
                        data.read_hwp_string()
                            .ok()
                            .filter(|value| !value.is_empty()),
                        data.read_hwp_string()
                            .ok()
                            .filter(|value| !value.is_empty()),
                    )
                } else {
                    (None, None)
                };
                return Some(Equation {
                    props,
                    script,
                    base_unit,
                    text_color,
                    baseline,
                    version,
                    font_name,
                    ..Default::default()
                });
            }
        }
        if let Some(equation) = find_eqedit(&child.children) {
            return Some(equation);
        }
    }
    None
}

/// Reads a COLDEF payload (한글문서파일형식 5.0 §4.3.10.2).
///
/// A same-width definition carries its gap and divider at fixed offsets
/// ([`parse_coldef_divider`]). With the same-width bit off, the gap field is followed by one
/// width u16 and one gap-after u16 per column, then the six divider bytes: the layout of the
/// Hangul saves measured in #935, `4 + 4 x count + 6` bytes long. A shorter payload leaves the
/// widths, the gaps and the divider unset.
fn parse_coldef(data: &[u8]) -> Option<ColumnDef> {
    if data.len() < 4 {
        return None;
    }
    let attr = u16::from_le_bytes([data[0], data[1]]);
    let gap = i16::from_le_bytes([data[2], data[3]]) as i32;
    let same_width = (attr >> 12) & 1 != 0;
    let count = ((attr >> 2) & 0xFF).max(1);
    let (widths, gaps, divider) = if same_width {
        (Vec::new(), Vec::new(), parse_coldef_divider(data))
    } else {
        parse_unequal_coldef(data, usize::from(count)).unwrap_or_default()
    };
    Some(ColumnDef {
        count,
        kind: (attr & 0x3) as u8,
        direction: ((attr >> 10) & 0x3) as u8,
        same_width,
        gap,
        widths,
        gaps,
        divider,
    })
}

/// The widths, the gaps and the divider of a COLDEF payload whose columns state their own widths.
/// Hangul keeps the width and colour of a divider whose type is 0 (none) here, so such a divider
/// is returned as stored instead of `None` (#935).
fn parse_unequal_coldef(
    data: &[u8],
    count: usize,
) -> Option<(Vec<i32>, Vec<i32>, Option<hwp_model::BorderLine>)> {
    let columns = data.get(4..4 + 4 * count)?;
    let divider: [u8; 6] = data.get(4 + 4 * count..10 + 4 * count)?.try_into().ok()?;
    let (widths, gaps) = columns
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pair| {
            (
                i32::from(u16::from_le_bytes([pair[0], pair[1]])),
                i32::from(u16::from_le_bytes([pair[2], pair[3]])),
            )
        })
        .unzip();
    let divider = (divider != [0; 6] && divider[1] <= 15).then(|| coldef_line(divider));
    Some((widths, gaps, divider))
}

/// Reads the column divider of a same-width COLDEF payload (GG-17).
///
/// Layout confirmed on Hancom-saved bytes (`fixtures/samples/journal-template.hwp` against the
/// same document saved without 구분선 넣기): attr u16, gap i16, attr2 u16, divider type u8 at 6,
/// divider width index u8 at 7, divider COLORREF u32 at 8..12. The two saves differ only in bytes
/// 6 and 7 (`01 01` against `00 00`). A payload shorter than 12 bytes leaves the divider unset.
fn parse_coldef_divider(data: &[u8]) -> Option<hwp_model::BorderLine> {
    let bytes: [u8; 6] = data.get(6..12)?.try_into().ok()?;
    // The type is a border-line type (한글문서파일형식 5.0 §4.2.5, which also defines wave and 3D
    // styles), kept whatever renderer support it has; only 0 means no divider. The width index
    // must fall in the fixed 16-step width table (0-15), else the divider stays unset (#777).
    if bytes[0] == 0 || bytes[1] > 15 {
        return None;
    }
    Some(coldef_line(bytes))
}

/// The divider type, width index and COLORREF as stored in a COLDEF payload.
fn coldef_line([line_type, width, color @ ..]: [u8; 6]) -> hwp_model::BorderLine {
    hwp_model::BorderLine {
        line_type,
        width,
        color: u32::from_le_bytes(color),
    }
}

/// Collects paragraph lists recursively.
///
/// Text boxes and shapes put paragraphs one container record down, as in
/// CTRL_HEADER(gso) -> SHAPE_COMPONENT -> LIST_HEADER (measured), so subtrees holding
/// paragraphs are descended into. The GenericControl IR flattens the original nesting.
/// Exact re-serialization is the job of the L0 bypass path.
fn collect_paragraph_lists(
    children: &[RecordNode],
    g: &mut GenericControl,
    warnings: &mut Vec<String>,
) {
    for child in children {
        match child.tag {
            tag::LIST_HEADER => {
                g.paragraph_lists.push(ParagraphList {
                    header_data: child.data.clone(),
                    paragraphs: Vec::new(),
                });
                // Also guard the variant where LIST_HEADER has paragraphs as children
                collect_paragraph_lists(&child.children, g, warnings);
            }
            tag::PARA_HEADER => {
                let para = parse_paragraph(child, warnings);
                if g.paragraph_lists.is_empty() {
                    // Guard the variant where paragraphs come without a LIST_HEADER
                    g.paragraph_lists.push(ParagraphList {
                        header_data: Vec::new(),
                        paragraphs: Vec::new(),
                    });
                }
                g.paragraph_lists
                    .last_mut()
                    .expect("위에서 보장")
                    .paragraphs
                    .push(para);
            }
            _ if subtree_has_paragraphs(child) => {
                // Container (SHAPE_COMPONENT and the like): keep the payload and recurse into the
                // children
                g.extras.push(hwp_model::OpaqueRecord {
                    tag: child.tag,
                    data: child.data.clone(),
                    children: Vec::new(),
                });
                collect_paragraph_lists(&child.children, g, warnings);
            }
            _ => g.extras.push(to_opaque(child)),
        }
    }
}

fn subtree_has_paragraphs(node: &RecordNode) -> bool {
    node.children.iter().any(|c| {
        c.tag == tag::PARA_HEADER || c.tag == tag::LIST_HEADER || subtree_has_paragraphs(c)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GG-17 (#777): the two-column COLDEF payloads of the committed Hancom save
    /// `fixtures/samples/journal-template.hwp` (구분선 넣기 on) and of the same document saved
    /// with the divider off. They differ only in the divider type and width bytes.
    #[test]
    fn coldef_divider_follows_hancom_saved_bytes() {
        let with = [0x08, 0x10, 0xdc, 0x08, 0, 0, 0x01, 0x01, 0, 0, 0, 0];
        let def = parse_coldef(&with).unwrap();
        assert_eq!((def.count, def.same_width, def.gap), (2, true, 2268));
        assert!(def.widths.is_empty());
        assert_eq!(
            def.divider,
            Some(hwp_model::BorderLine {
                line_type: 1,
                width: 1,
                color: 0,
            })
        );

        let without = [0x08, 0x10, 0xdc, 0x08, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_coldef(&without).unwrap().divider, None);
        // A truncated payload leaves the divider unset.
        assert_eq!(parse_coldef(&with[..10]).unwrap().divider, None);
    }

    /// #935: the payloads of two-column definitions saved by Hangul with their own widths. The
    /// divider follows the width and gap pairs and keeps its width and colour with type 0.
    #[test]
    fn unequal_coldef_follows_hancom_saved_bytes() {
        let line = |line_type, width, color| {
            Some(hwp_model::BorderLine {
                line_type,
                width,
                color,
            })
        };
        let solid = [
            0x08, 0, 0, 0, 0xb0, 0x36, 0xdc, 0x08, 0x8c, 0x66, 0, 0, 0x01, 0x06, 0x11, 0x22, 0x33,
            0,
        ];
        let def = parse_coldef(&solid).unwrap();
        assert_eq!((def.count, def.same_width, def.gap), (2, false, 0));
        assert_eq!(def.widths, [14000, 26252]);
        assert_eq!(def.gaps, [2268, 0]);
        assert_eq!(def.divider, line(1, 6, 0x0033_2211));

        let mut none = solid;
        none[12] = 0;
        assert_eq!(
            parse_coldef(&none).unwrap().divider,
            line(0, 6, 0x0033_2211)
        );

        let preset = [
            0x08, 0, 0, 0, 0x63, 0x28, 0xd3, 0x06, 0xca, 0x50, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let def = parse_coldef(&preset).unwrap();
        assert_eq!(def.widths, [10339, 20682]);
        assert_eq!(def.gaps, [1747, 0]);
        assert_eq!(def.divider, None);

        // One byte short of the layout: nothing is guessed from the partial list.
        let def = parse_coldef(&solid[..17]).unwrap();
        assert_eq!((def.count, def.same_width), (2, false));
        assert!(def.widths.is_empty() && def.gaps.is_empty() && def.divider.is_none());
    }

    /// #777 follow-up: every border-line type but 0 (none) is kept, including styles above the
    /// renderer's named set; a width index outside the 16-step table (0-15) leaves it unset.
    #[test]
    fn coldef_divider_rejects_unsupported_codes() {
        let coldef = |line_type: u8, width: u8| {
            parse_coldef(&[0x08, 0x10, 0xdc, 0x08, 0, 0, line_type, width, 0, 0, 0, 0])
                .unwrap()
                .divider
        };
        assert_eq!(coldef(0, 1), None, "line type 0 is no divider");
        assert_eq!(
            coldef(12, 1).map(|d| d.line_type),
            Some(12),
            "type 12 is kept"
        );
        assert_eq!(coldef(1, 16), None, "out-of-range width index");
        assert_eq!(coldef(1, 0xff), None, "out-of-range width index");
        assert!(coldef(11, 15).is_some());
        assert!(coldef(1, 0).is_some());
    }

    /// Rule B20 (#633): object-common attribute words Hancom saved, each paired one to one
    /// with the `textWrap` of the same object in the matching HWPX save.
    /// 0x0c2a2311: genuine pair `equation-ampersand-groundtruth` (equations, TOP_AND_BOTTOM).
    /// 0x040a4108, 0x042a4108, 0x044a4108: Hancom resave of probe `wrap.hwpx` (pictures,
    /// SQUARE, TOP_AND_BOTTOM, BEHIND_TEXT). 0x046a4000, 0x046a4310: Hancom resave of probe
    /// `floats2.hwpx` (drawing rects, IN_FRONT_OF_TEXT); 0x246a4000: the same resave's pictures.
    #[test]
    fn text_wrap_codes_follow_hancom_saved_attributes() {
        use hwp_model::TextWrap;
        for (attr, wrap) in [
            (0x0c2a_2311, TextWrap::TopAndBottom),
            (0x040a_4108, TextWrap::Square),
            (0x042a_4108, TextWrap::TopAndBottom),
            (0x044a_4108, TextWrap::BehindText),
            (0x046a_4000, TextWrap::InFrontOfText),
            (0x046a_4310, TextWrap::InFrontOfText),
            (0x246a_4000, TextWrap::InFrontOfText),
        ] {
            assert_eq!(text_wrap_from_attr(attr), wrap, "{attr:#010x}");
            assert_eq!(text_wrap_code(wrap), Some((attr >> 21) & 0x7), "{wrap:?}");
        }
        // The pre-#696 default (0x04aa4310) and codes 6-7 have no measured meaning.
        assert_eq!(text_wrap_from_attr(0x04aa_4310), TextWrap::Hwp5Code(5));
        assert_eq!(text_wrap_from_attr(7 << 21), TextWrap::Hwp5Code(7));
        assert_eq!(text_wrap_code(TextWrap::Tight), None);
        assert_eq!(text_wrap_code(TextWrap::Through), None);
    }

    /// GE-9: a floating picture's vertical and horizontal offsets and z-order are carried over as
    /// real values from the object common attributes (table 69). Before, all were hard-coded 0,
    /// piling up at the top left.
    #[test]
    fn 부유_그림_배치_승계() {
        let mut common = Vec::new();
        common.extend_from_slice(&0u32.to_le_bytes()); // attr: like a character = 0 (floating)
        common.extend_from_slice(&5000i32.to_le_bytes()); // vertical offset
        common.extend_from_slice(&3000i32.to_le_bytes()); // horizontal offset
        common.extend_from_slice(&10000i32.to_le_bytes()); // width
        common.extend_from_slice(&8000i32.to_le_bytes()); // height
        common.extend_from_slice(&7i32.to_le_bytes()); // z-order
        common.extend_from_slice(&[0u8; 8]); // outer margin 4 x u16

        // Picture record: skip 71 bytes, then bin_id(u16).
        let mut pic_data = vec![0u8; 71];
        pic_data.extend_from_slice(&3u16.to_le_bytes());
        let pic_node = RecordNode {
            tag: tag::SHAPE_COMPONENT_PICTURE,
            data: pic_data,
            children: Vec::new(),
        };

        let p = parse_picture_gso(&common, &[pic_node], &mut Vec::new()).unwrap();
        assert!(!p.treat_as_char, "부유(글자처럼=false)");
        assert_eq!(p.vert_offset, 5000, "세로 offset 승계");
        assert_eq!(p.horz_offset, 3000, "가로 offset 승계");
        assert_eq!(p.z_order, 7, "z-order 승계");
        assert_eq!(p.width.0, 10000);
        assert_eq!(p.height.0, 8000);
        assert_eq!(p.bin_ref, hwp_model::BinRef::Id(hwp_model::BinDataId(3)));
    }

    #[test]
    fn gso_설명_utf16_코드유닛_파싱() {
        let expected = "제목😀\n\n설명";
        let encoded = expected.encode_utf16().collect::<Vec<_>>();
        let mut common = vec![0u8; 40];
        common.extend_from_slice(&(encoded.len() as u16).to_le_bytes());
        for unit in encoded {
            common.extend_from_slice(&unit.to_le_bytes());
        }

        assert_eq!(parse_gso_description(&common).as_deref(), Some(expected));
        assert_eq!(
            u16::from_le_bytes(common[40..42].try_into().unwrap()),
            8,
            "astral 문자는 UTF-16 코드 유닛 2개로 계산"
        );
        assert_eq!(parse_gso_description(&common[..common.len() - 1]), None);
        assert_eq!(parse_gso_description(&common[..40]), None);
    }

    /// GG-15: promotes crop, brightness, contrast, effect flags, and the
    /// SHAPE_COMPONENT rotation matrix into the IR.
    #[test]
    fn 그림_변환_보정_속성_파싱() {
        let mut common = Vec::new();
        common.extend_from_slice(&1u32.to_le_bytes()); // attr: like a character
        common.extend_from_slice(&[0u8; 20]); // offsets/width/height/z-order

        // A 91-byte picture record containing crop, adjustments, bin ID, and effect flags.
        let mut pic_data = vec![0u8; 91];
        for (o, v) in [(44, 100i32), (48, 200), (52, 4100), (56, 3200)] {
            pic_data[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        pic_data[68] = 30u8; // brightness +30
        pic_data[69] = (-20i8) as u8; // contrast -20
        pic_data[71..73].copy_from_slice(&3u16.to_le_bytes());
        pic_data[78..82].copy_from_slice(&0x3u32.to_le_bytes()); // effect flags
        let pic_node = RecordNode {
            tag: tag::SHAPE_COMPONENT_PICTURE,
            data: pic_data,
            children: Vec::new(),
        };
        // A 196-byte SHAPE_COMPONENT with repeated CHID, properties, and a 30-degree rotation.
        let mut sc_data = vec![0u8; 196];
        sc_data[0..4].copy_from_slice(b"cip$");
        sc_data[4..8].copy_from_slice(b"cip$");
        sc_data[50..52].copy_from_slice(&1u16.to_le_bytes()); // cnt=1
        // Translation and scale are identity matrices.
        for base in [52usize, 100] {
            sc_data[base..base + 8].copy_from_slice(&1.0f64.to_le_bytes());
            sc_data[base + 32..base + 40].copy_from_slice(&1.0f64.to_le_bytes());
        }
        let t = 30.0f64.to_radians();
        for (o, v) in [
            (148, t.cos()),
            (156, -t.sin()),
            (172, t.sin()),
            (180, t.cos()),
        ] {
            sc_data[o..o + 8].copy_from_slice(&v.to_le_bytes());
        }
        let sc_node = RecordNode {
            tag: tag::SHAPE_COMPONENT,
            data: sc_data,
            children: Vec::new(),
        };

        let p = parse_picture_gso(&common, &[sc_node, pic_node], &mut Vec::new()).unwrap();
        assert_eq!(p.crop, Some([100.0, 200.0, 4100.0, 3200.0]));
        assert_eq!(p.brightness, 30);
        assert_eq!(p.contrast, -20);
        assert_eq!(p.effect_flags, 0x3);
        assert_eq!(p.effects_raw.len(), 91 - 78, "효과 스트림 @78~끝 보존");
        let rot = p.rotation.expect("회전 각도 승계");
        assert!((rot - 30.0).abs() < 0.01, "30° 분해, 실제 {rot}");
    }

    /// An identity rotation matrix produces `None`.
    #[test]
    fn 회전없음이면_none() {
        let mut sc_data = vec![0u8; 196];
        sc_data[0..4].copy_from_slice(b"cip$");
        sc_data[4..8].copy_from_slice(b"cip$");
        sc_data[50..52].copy_from_slice(&1u16.to_le_bytes());
        for base in [52usize, 100, 148] {
            sc_data[base..base + 8].copy_from_slice(&1.0f64.to_le_bytes());
            sc_data[base + 32..base + 40].copy_from_slice(&1.0f64.to_le_bytes());
        }
        assert_eq!(gso_rotation_deg(&sc_data), None);
        assert_eq!(gso_rotation_deg(&[]), None);
    }

    /// Synthesizes a 22-byte caption LIST_HEADER (tables 71-73).
    fn caption_header_bytes(side: u32, full_size: bool, gap: u16, max_width: i32) -> Vec<u8> {
        let flags = side | u32::from(full_size) << 2;
        let mut d = Vec::new();
        d.extend_from_slice(&1i32.to_le_bytes()); // paragraph count
        d.extend_from_slice(&0u32.to_le_bytes()); // listflags: horizontal
        d.extend_from_slice(&flags.to_le_bytes()); // caption attributes (table 73)
        d.extend_from_slice(&0i32.to_le_bytes()); // caption width (unused when horizontal)
        d.extend_from_slice(&gap.to_le_bytes()); // gap between caption and frame
        d.extend_from_slice(&max_width.to_le_bytes()); // maximum text length (= object width)
        d
    }

    fn para_header_node() -> RecordNode {
        RecordNode {
            tag: tag::PARA_HEADER,
            data: vec![0u8; 22],
            children: Vec::new(),
        }
    }

    /// GB-13: LIST_HEADER before TABLE is a caption; one after TABLE is a cell.
    #[test]
    fn 표_캡션_리스트헤더_판별() {
        // 1x1 TABLE: attr, rows, cols, spacing, margins, row cell count, border fill.
        let mut tbl = Vec::new();
        tbl.extend_from_slice(&0u32.to_le_bytes());
        tbl.extend_from_slice(&1u16.to_le_bytes()); // rows
        tbl.extend_from_slice(&1u16.to_le_bytes()); // cols
        tbl.extend_from_slice(&0u16.to_le_bytes()); // cellspacing
        tbl.extend_from_slice(&[0u8; 8]); // inner margin
        tbl.extend_from_slice(&1u16.to_le_bytes()); // cells per row
        tbl.extend_from_slice(&1u16.to_le_bytes()); // border fill id

        // 34-byte cell LIST_HEADER with position, spans, dimensions, and margins.
        let mut cell = Vec::new();
        cell.extend_from_slice(&1i32.to_le_bytes());
        cell.extend_from_slice(&0u32.to_le_bytes());
        cell.extend_from_slice(&[0u8; 8]); // col/row/colspan/rowspan
        cell.extend_from_slice(&1000i32.to_le_bytes());
        cell.extend_from_slice(&500i32.to_le_bytes());
        cell.extend_from_slice(&[0u8; 8]); // margin
        cell.extend_from_slice(&1u16.to_le_bytes()); // border fill

        let children = vec![
            RecordNode {
                tag: tag::LIST_HEADER,
                data: caption_header_bytes(3, false, 850, 42520), // bottom
                children: Vec::new(),
            },
            para_header_node(), // caption paragraph
            RecordNode {
                tag: tag::TABLE,
                data: tbl,
                children: Vec::new(),
            },
            RecordNode {
                tag: tag::LIST_HEADER,
                data: cell,
                children: Vec::new(),
            },
            para_header_node(), // cell paragraph
        ];

        let mut warnings = Vec::new();
        let table = parse_table(Vec::new(), &children, &mut warnings);
        let caption = table.caption.expect("캡션 파싱");
        assert_eq!(caption.side, CaptionSide::Bottom);
        assert_eq!(caption.direction, CaptionDirection::Horizontal);
        assert_eq!(caption.gap, 850);
        assert_eq!(caption.width, Some(0));
        assert_eq!(caption.last_width, 42520);
        assert_eq!(caption.paragraphs.len(), 1, "캡션 문단 수");
        assert_eq!(table.cells.len(), 1, "셀은 1개만");
        assert_eq!(table.cells[0].paragraphs.len(), 1, "셀 문단 수");
    }

    /// A full-size caption (bit 2) maps to width=None.
    #[test]
    fn 캡션_fullsize_폭_매핑() {
        let cap = parse_caption_header(&caption_header_bytes(0, true, 100, 0)).unwrap();
        assert_eq!(cap.side, CaptionSide::Left);
        assert_eq!(cap.width, None);
        let cap = parse_caption_header(&caption_header_bytes(2, false, 100, 0)).unwrap();
        assert_eq!(cap.side, CaptionSide::Top);
        assert_eq!(cap.width, Some(0));
    }

    /// GB-13: direct picture-GSO caption records are separated from extras.
    #[test]
    fn 그림_캡션_분리() {
        let mut common = Vec::new();
        common.extend_from_slice(&1u32.to_le_bytes()); // attr: like a character
        common.extend_from_slice(&[0u8; 16]); // offsets/width/height
        common.extend_from_slice(&[0u8; 4]); // z-order
        common.extend_from_slice(&[0u8; 8]); // outer margin

        let mut pic_data = vec![0u8; 71];
        pic_data.extend_from_slice(&2u16.to_le_bytes()); // bin id
        let pic_node = RecordNode {
            tag: tag::SHAPE_COMPONENT_PICTURE,
            data: pic_data,
            children: Vec::new(),
        };
        let children = vec![
            RecordNode {
                tag: tag::LIST_HEADER,
                data: caption_header_bytes(3, false, 600, 9000),
                children: Vec::new(),
            },
            para_header_node(),
            pic_node,
        ];

        let p = parse_picture_gso(&common, &children, &mut Vec::new()).unwrap();
        let caption = p.caption.expect("그림 캡션");
        assert_eq!(caption.side, CaptionSide::Bottom);
        assert_eq!(caption.gap, 600);
        assert_eq!(caption.paragraphs.len(), 1);
        assert_eq!(
            p.extras.len(),
            1,
            "캡션 레코드는 extras에서 빠지고 그림 레코드만 남는다"
        );
        assert_eq!(p.extras[0].tag, tag::SHAPE_COMPONENT_PICTURE);
    }

    #[test]
    fn direct_gso_caption_is_not_collected_as_text_box_content() {
        let nested_text_box = RecordNode {
            tag: tag::SHAPE_COMPONENT,
            data: Vec::new(),
            children: vec![
                RecordNode {
                    tag: tag::LIST_HEADER,
                    data: Vec::new(),
                    children: Vec::new(),
                },
                para_header_node(),
            ],
        };
        let children = vec![
            RecordNode {
                tag: tag::LIST_HEADER,
                data: caption_header_bytes(3, false, 600, 9000),
                children: Vec::new(),
            },
            para_header_node(),
            nested_text_box,
        ];

        let generic = parse_generic(*b"gso ", Vec::new(), &children, &mut Vec::new());
        assert_eq!(generic.caption.as_ref().unwrap().paragraphs.len(), 1);
        assert_eq!(generic.paragraph_lists.len(), 1);
        assert_eq!(generic.paragraph_lists[0].paragraphs.len(), 1);
    }
}
