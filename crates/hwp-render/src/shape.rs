//! Text shaping.
//!
//! Pipeline: character shape boundaries → split again by HWP language slot → resolve the font →
//! rustybuzz shaping → apply letter spacing and width ratio.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use hwp_model::{CharShape, Document, HwpChar, LANG_COUNT, Paragraph, ctrl_char};

use crate::fonts::{FontSelection, FontStore, LoadedFont};
use crate::issues::{RenderIssueAccumulator, RenderIssueCode};

/// One shaped glyph (unit: pt).
#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    pub id: u16,
    pub x_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
}

/// A run of glyphs shaped with the same font, size and style.
pub struct ShapedRun {
    pub font: Arc<LoadedFont>,
    pub size_pt: f32,
    /// Width ratio (1.0 = 100%)
    pub x_scale: f32,
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    /// Underline kind from `CharShape::underline_kind`: 0 none, 1 below, 3 above.
    pub underline_kind: u8,
    /// Zero-based `BorderType2` underline shape.
    pub underline_shape: u8,
    /// Strikethrough
    pub strike: bool,
    /// Zero-based strike shape from `CharShape::strike_shape_code`.
    pub strike_shape: u8,
    /// Emphasis kind from `CharShape::emphasis_kind` (0 none, 1..=12).
    pub emphasis: u8,
    /// Underline color (COLORREF, 0xFFFFFFFF = follows the text color)
    pub underline_color: u32,
    /// Text shading (background highlight) color (COLORREF, 0xFFFFFFFF = none)
    pub shade_color: u32,
    /// Shadow color (a shadow is drawn when Some)
    pub shadow: Option<u32>,
    /// Shadow gap percentages. `(0, 0)` selects the backend-compatible fallback.
    pub shadow_gap: (i8, i8),
    /// Outline (hollow letters: contour only, no fill)
    pub outline: bool,
    /// Emboss (raised)
    pub emboss: bool,
    /// Engrave (sunken)
    pub engrave: bool,
    /// One-based character border/background reference; 0 means unspecified.
    pub border_fill_id: u16,
    pub glyphs: Vec<Glyph>,
    pub width_pt: f32,
    pub text: String,
    /// WCHAR position of the first character of this run (maps glyphs to WCHARs at line breaks, for lineseg synthesis).
    pub start_wchar: u32,
    /// True for the run that carries a FW_SPACE (31) control. It is shaped from a literal space,
    /// so its source text alone cannot tell it from an ordinary space (rule B12 covers only the
    /// latter).
    pub(crate) fw_space: bool,
}

impl ShapedRun {
    /// Returns the shadow offset in points.
    ///
    /// Nonzero `shadow_gap` values are percentages of the font size following
    /// OWPML offsetX/offsetY conventions. `(0, 0)` retains the legacy 0.06em
    /// fallback pending Hancom verification.
    pub fn shadow_offset(&self) -> (f32, f32) {
        if self.shadow_gap == (0, 0) {
            let d = self.size_pt * 0.06;
            (d, d)
        } else {
            (
                self.size_pt * f32::from(self.shadow_gap.0) / 100.0,
                self.size_pt * f32::from(self.shadow_gap.1) / 100.0,
            )
        }
    }

    /// Build a partial run for the glyph range `[start, end)` (line wrapping).
    ///
    /// Source text is reconstructed from shaping clusters so wrapped runs keep
    /// a complete PDF ToUnicode trace, including ligatures and combining text.
    pub fn slice(&self, start: usize, end: usize) -> ShapedRun {
        let sources = glyph_source_sequences(self);
        self.slice_with_sources(start, end, &sources)
    }

    pub(crate) fn slice_with_sources(
        &self,
        start: usize,
        end: usize,
        sources: &[String],
    ) -> ShapedRun {
        let glyphs: Vec<Glyph> = self.glyphs[start..end].to_vec();
        let width_pt = glyphs.iter().map(|g| g.x_advance).sum();
        let text = sources[start..end].concat();
        let wchar_offset = sources[..start]
            .iter()
            .flat_map(|source| source.chars())
            .map(|ch| ch.len_utf16() as u32)
            .sum::<u32>();
        ShapedRun {
            font: self.font.clone(),
            size_pt: self.size_pt,
            x_scale: self.x_scale,
            color: self.color,
            bold: self.bold,
            italic: self.italic,
            underline_kind: self.underline_kind,
            underline_shape: self.underline_shape,
            strike: self.strike,
            strike_shape: self.strike_shape,
            emphasis: self.emphasis,
            underline_color: self.underline_color,
            shade_color: self.shade_color,
            shadow: self.shadow,
            shadow_gap: self.shadow_gap,
            outline: self.outline,
            emboss: self.emboss,
            engrave: self.engrave,
            border_fill_id: self.border_fill_id,
            glyphs,
            width_pt,
            text,
            start_wchar: self.start_wchar + wchar_offset,
            fw_space: self.fw_space,
        }
    }
}

/// Return the source Unicode sequence represented by each emitted glyph.
///
/// Rustybuzz clusters are byte offsets into the input string. A ligature gets
/// the complete multi-scalar cluster, while a cluster expanded to multiple
/// glyphs distributes its source scalars once, in glyph order. This is also
/// used by PDF ToUnicode generation and line justification.
pub(crate) fn glyph_source_sequences(run: &ShapedRun) -> Vec<String> {
    let Some(face) = rustybuzz::Face::from_slice(&run.font.data, run.font.index) else {
        return distribute_source(&run.text, run.glyphs.len());
    };
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(&run.text);
    let shaped = rustybuzz::shape(&face, &[], buffer);
    if shaped.len() != run.glyphs.len() {
        return distribute_source(&run.text, run.glyphs.len());
    }
    sources_from_clusters(&run.text, shaped.glyph_infos())
}

/// Returns true when a shaped source cluster contains HWP's grouped space.
///
/// Grouped spaces are represented as U+00A0 in `ShapedRun::text` so the layout
/// and synthesized-line-segment paths can suppress both adjacent wrap points.
pub(crate) fn source_has_no_break_space(source: &str) -> bool {
    source.contains('\u{00a0}')
}

/// Returns true when a shaped source cluster of `run` is an ordinary space (U+0020 text, not a
/// FW_SPACE control, which is shaped from a literal space too). Hancom-authored caches almost never
/// start a line with one (0 of 100 genuine HWPX line starts, 14 of 504 HWP5, #643), and
/// Hancom's PDF of the T4 HWPX keeps the overflowing space at the line end, so a space never
/// opens a new line here.
pub(crate) fn source_is_space(run: &ShapedRun, source: &str) -> bool {
    !run.fw_space && !source.is_empty() && source.chars().all(|c| c == ' ')
}

fn sources_from_clusters(text: &str, infos: &[rustybuzz::GlyphInfo]) -> Vec<String> {
    if infos.is_empty() {
        return Vec::new();
    }
    let mut starts: Vec<usize> = infos.iter().map(|info| info.cluster as usize).collect();
    starts.sort_unstable();
    starts.dedup();

    let mut out = vec![String::new(); infos.len()];
    let mut group_start = 0usize;
    while group_start < infos.len() {
        let cluster = infos[group_start].cluster;
        let mut group_end = group_start + 1;
        while group_end < infos.len() && infos[group_end].cluster == cluster {
            group_end += 1;
        }
        let start = cluster as usize;
        let next = starts.partition_point(|candidate| *candidate <= start);
        let end = starts.get(next).copied().unwrap_or(text.len());
        let source = text.get(start..end).unwrap_or("");
        let distributed = distribute_source(source, group_end - group_start);
        out[group_start..group_end].clone_from_slice(&distributed);
        group_start = group_end;
    }
    out
}

fn distribute_source(source: &str, glyph_count: usize) -> Vec<String> {
    if glyph_count == 0 {
        return Vec::new();
    }
    let chars: Vec<char> = source.chars().collect();
    if chars.is_empty() {
        return vec!["\u{fffd}".to_string(); glyph_count];
    }
    if chars.len() >= glyph_count {
        let first_len = chars.len() - glyph_count + 1;
        let mut out = Vec::with_capacity(glyph_count);
        out.push(chars[..first_len].iter().collect());
        out.extend(chars[first_len..].iter().map(char::to_string));
        return out;
    }
    let mut out: Vec<String> = chars.into_iter().map(|ch| ch.to_string()).collect();
    out.resize(glyph_count, "\u{fffd}".to_string());
    out
}

/// Inline item: a glyph run or a fixed-width advance (tab).
pub enum InlineItem {
    Run(ShapedRun),
    /// A measured, non-splittable equation measured only for display layout.
    Equation(Box<crate::equation::EqBox>),
    /// An inline table occupies one indivisible advance in a mixed text line.
    Table {
        width: f32,
        height: f32,
        start: u32,
    },
    /// Advance to the next tab position (v1: fixed interval)
    Tab,
    /// Forced line break (CharCtrl LINE_BREAK=10): splits lines inside one paragraph (code blocks and so on).
    /// Value = WCHAR position where the line after the break starts (for text_start in lineseg synthesis).
    LineBreak(u32),
}

/// Hancom's BREAK_WORD setting moves a whitespace-delimited Hangul word to the next line
/// before falling back to glyph breaks when the word is wider than a fresh line (#643).
pub(crate) fn wraps_at_hangul_words(doc: &Document, para: &Paragraph) -> bool {
    doc.header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .is_some_and(|shape| !shape.break_non_latin_keep_word())
}

/// Return glyph sources and the width at each recognized word's first glyph.
/// Carry the start across style runs so changing a character style cannot invent a boundary.
pub(crate) fn hangul_word_widths(items: &[InlineItem]) -> Vec<(Vec<String>, Vec<f32>)> {
    let mut widths: Vec<_> = items
        .iter()
        .map(|item| match item {
            InlineItem::Run(run) => (glyph_source_sequences(run), vec![0.0; run.glyphs.len()]),
            _ => (Vec::new(), Vec::new()),
        })
        .collect();
    let mut at_boundary = true;
    let mut word: Option<(usize, usize)> = None;
    for (item_index, item) in items.iter().enumerate() {
        let InlineItem::Run(run) = item else {
            word = None;
            at_boundary = true;
            continue;
        };
        for (glyph_index, glyph) in run.glyphs.iter().enumerate() {
            let source = &widths[item_index].0[glyph_index];
            if !source.is_empty() && source.chars().all(|c| ('가'..='힣').contains(&c)) {
                if at_boundary {
                    word = Some((item_index, glyph_index));
                }
                if let Some((run_index, start)) = word {
                    widths[run_index].1[start] += glyph.x_advance;
                }
                at_boundary = false;
            } else {
                at_boundary = source_is_space(run, source);
                if let Some((run_index, start)) = word.take()
                    && !at_boundary
                {
                    // A mixed-script token is outside the measured Hangul cases.
                    widths[run_index].1[start] = 0.0;
                }
            }
        }
    }
    widths
}

/// Maps Unicode to the seven HWP language slots (U3: boundary characters still to be corrected by measurement).
pub(crate) fn lang_slot_of(c: char) -> usize {
    match c as u32 {
        // Hangul syllables, jamo and compatibility jamo
        0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F => 0,
        // CJK ideographs
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF => 2,
        // Kana
        0x3040..=0x30FF | 0x31F0..=0x31FF => 3,
        // Latin letters, digits and basic punctuation: Latin slot
        0x0000..=0x024F => 1,
        // Other symbols
        _ => 5,
    }
}

/// Resolves the paragraph's (WCHAR position → character shape ID) mapping.
pub(crate) fn shape_id_at(para: &Paragraph, pos: u32) -> u16 {
    para.char_shape_runs
        .iter()
        .rev()
        .find(|(start, _)| *start <= pos)
        .map(|(_, id)| id.0)
        .unwrap_or(0)
}

pub(crate) fn unsized_inline_equation(
    para: &Paragraph,
    control_index: usize,
) -> Option<&hwp_model::Equation> {
    let hwp_model::Control::Generic(control) = para.controls.get(control_index)? else {
        return None;
    };
    control
        .equation
        .as_deref()
        .filter(|eq| control.ctrl_id == *b"eqed" && crate::equation::needs_inline_measurement(eq))
}

pub(crate) fn has_unsized_inline_equation(para: &Paragraph) -> bool {
    para.chars.iter().any(|ch| {
        matches!(
            ch,
            HwpChar::ExtCtrl { ctrl_id, ctrl_index: Some(index), .. }
                if ctrl_id == b"eqed" && unsized_inline_equation(para, *index as usize).is_some()
        )
    })
}

/// Shapes a whole paragraph (or a WCHAR range of it).
/// `range` holds WCHAR offsets [start, end); used to split by lineseg line.
pub fn shape_range(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    range: (u32, u32),
    warnings: &mut RenderIssueAccumulator,
) -> Vec<InlineItem> {
    shape_range_notes(store, doc, para, range, &HashMap::new(), warnings)
}

/// `shape_range` plus footnote/endnote markers (ctrl_index→number). Only the body path uses it.
pub fn shape_range_notes(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    range: (u32, u32),
    marks: &HashMap<u32, u32>,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<InlineItem> {
    shape_range_dynamic(
        store,
        doc,
        para,
        range,
        &mut CharCursor::default(),
        marks,
        None,
        false,
        None,
        warnings,
    )
}

/// `shape_range_notes` with page-aware automatic-number substitution.
///
/// Page-kind `atno` controls are resolved at layout time because the same
/// header/footer paragraph is reused on every page. Other automatic-number
/// kinds remain untouched for their dedicated renderers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_range_page(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    range: (u32, u32),
    marks: &HashMap<u32, u32>,
    page_number: Option<u32>,
    measure_equations: bool,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<InlineItem> {
    shape_range_dynamic(
        store,
        doc,
        para,
        range,
        &mut CharCursor::default(),
        marks,
        page_number,
        measure_equations,
        None,
        warnings,
    )
}

/// Where a line-by-line walk over one paragraph stands: the index of a character and its WCHAR
/// position. Shaping line after line from it reads each character once or twice; from the start
/// of the paragraph every line would read all the text before it (#879).
#[derive(Default)]
pub(crate) struct CharCursor {
    index: usize,
    pos: u32,
}

/// Shape a body or nested flow, with the eligible table at its source anchor.
/// `cursor` belongs to `para`: a new one for each paragraph, the same one for all its lines.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shape_range_flow(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    range: (u32, u32),
    cursor: &mut CharCursor,
    marks: &HashMap<u32, u32>,
    page_number: Option<u32>,
    measure_equations: bool,
    table: Option<(usize, f32, f32)>,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<InlineItem> {
    shape_range_dynamic(
        store,
        doc,
        para,
        range,
        cursor,
        marks,
        page_number,
        measure_equations,
        table,
        warnings,
    )
}

#[allow(clippy::too_many_arguments)]
fn shape_range_dynamic(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    range: (u32, u32),
    cursor: &mut CharCursor,
    marks: &HashMap<u32, u32>,
    page_number: Option<u32>,
    measure_equations: bool,
    table: Option<(usize, f32, f32)>,
    warnings: &mut RenderIssueAccumulator,
) -> Vec<InlineItem> {
    // 1. Collect text pieces at (character shape, language) boundaries
    struct Piece {
        shape_id: u16,
        lang: usize,
        text: String,
        start: u32,
    }
    let mut pieces: Vec<Piece> = Vec::new();
    let mut items: Vec<(usize, InlineItem)> = Vec::new(); // (insert position in pieces, tab)
    if cursor.pos > range.0 {
        *cursor = CharCursor::default();
    }
    let mut pos = cursor.pos;

    for ch in &para.chars[cursor.index..] {
        if pos >= range.1 {
            break;
        }
        let w = ch.wchar_width();
        if pos < range.0 {
            cursor.index += 1;
            cursor.pos += w;
        } else {
            match ch {
                HwpChar::Text(c) => {
                    let shape_id = shape_id_at(para, pos);
                    let lang = lang_slot_of(*c);
                    match pieces.last_mut() {
                        Some(last) if last.shape_id == shape_id && last.lang == lang => {
                            last.text.push(*c);
                        }
                        _ => pieces.push(Piece {
                            shape_id,
                            lang,
                            text: c.to_string(),
                            start: pos,
                        }),
                    }
                }
                HwpChar::InlineCtrl { code, .. } if *code == ctrl_char::TAB => {
                    items.push((pieces.len(), InlineItem::Tab));
                    // Text after a tab starts a new piece
                    pieces.push(Piece {
                        shape_id: shape_id_at(para, pos + 8),
                        lang: 0,
                        text: String::new(),
                        start: pos + 8,
                    });
                }
                // Footnote/endnote anchor: put the superscript number marker at its place in the body.
                HwpChar::ExtCtrl {
                    ctrl_index: Some(ci),
                    ..
                } if marks.contains_key(ci) => {
                    if let Some(run) = note_mark_run(store, doc, para, pos, marks[ci]) {
                        items.push((pieces.len(), InlineItem::Run(run)));
                    }
                }
                HwpChar::ExtCtrl {
                    ctrl_index: Some(ci),
                    ..
                } if table.is_some_and(|(index, _, _)| index == *ci as usize) => {
                    let (_, width, height) = table.expect("matched the inline table");
                    items.push((
                        pieces.len(),
                        InlineItem::Table {
                            width,
                            height,
                            start: pos,
                        },
                    ));
                    pieces.push(Piece {
                        shape_id: shape_id_at(para, pos + w),
                        lang: 0,
                        text: String::new(),
                        start: pos + w,
                    });
                }
                HwpChar::ExtCtrl {
                    ctrl_id,
                    ctrl_index: Some(ci),
                    ..
                } if measure_equations && ctrl_id == b"eqed" => {
                    if let Some(equation) = unsized_inline_equation(para, *ci as usize) {
                        let equation =
                            crate::equation::measure_inline(store, doc, equation, (pos, pos + w));
                        items.push((pieces.len(), InlineItem::Equation(Box::new(equation))));
                        // Keep the text after the object out of the preceding glyph run.
                        pieces.push(Piece {
                            shape_id: shape_id_at(para, pos + w),
                            lang: 0,
                            text: String::new(),
                            start: pos + w,
                        });
                    }
                }
                // Automatic page number (atno): shape the same header/footer paragraph again on each page
                // with the current number. Leave an empty piece boundary after the synthesized run so the
                // body pieces before and after it do not merge and change order.
                HwpChar::ExtCtrl {
                    ctrl_id,
                    ctrl_index: Some(ci),
                    ..
                } if ctrl_id == b"atno"
                    && page_number.is_some()
                    && page_auto_control(para, *ci as usize).is_some() =>
                {
                    let number = page_number.expect("is_some");
                    if let Some(auto) = page_auto_control(para, *ci as usize) {
                        let text = crate::page_number::format_page_number(
                            number,
                            auto.format,
                            auto.user_char,
                            auto.prefix_char,
                            auto.suffix_char,
                            warnings,
                        );
                        if let Some(run) = auto_number_run(
                            store,
                            doc,
                            para,
                            pos,
                            &text,
                            if auto.superscript {
                                AutoSuperscript::Generic
                            } else {
                                AutoSuperscript::None
                            },
                        ) {
                            items.push((pieces.len(), InlineItem::Run(run)));
                            pieces.push(Piece {
                                shape_id: shape_id_at(para, pos + 8),
                                lang: 0,
                                text: String::new(),
                                start: pos + 8,
                            });
                        }
                    }
                }
                // A note's own number (atno kind 1/2) prints in its stored shape and
                // decorations, like a page number does (rule B19, #672). The note area passes
                // in the same computed number the body marker shows (`render_one_note`). A
                // figure or table caption number (kind 3/4) prints its stored value the same
                // way, with or without a page number in scope (#600 GE-6).
                HwpChar::ExtCtrl {
                    ctrl_id,
                    ctrl_index: Some(ci),
                    ..
                } if ctrl_id == b"atno" && is_stored_atno(para, *ci as usize) => {
                    if let Some((text, superscript, note)) =
                        note_auto_text(para, *ci as usize, warnings)
                    {
                        let superscript = match (superscript, note) {
                            (false, _) => AutoSuperscript::None,
                            (true, true) => AutoSuperscript::Note,
                            (true, false) => AutoSuperscript::Generic,
                        };
                        if let Some(run) =
                            auto_number_run(store, doc, para, pos, &text, superscript)
                        {
                            items.push((pieces.len(), InlineItem::Run(run)));
                            pieces.push(Piece {
                                shape_id: shape_id_at(para, pos + 8),
                                lang: 0,
                                text: String::new(),
                                start: pos + 8,
                            });
                        }
                    }
                }
                // HYPHEN (24) and NB_SPACE (30) carry real glyph advances (GG-20).
                // Preserve NB_SPACE as U+00A0 in the run source so both wrapping paths
                // can suppress the break points immediately before and after it.
                HwpChar::CharCtrl(code)
                    if matches!(*code, ctrl_char::HYPHEN | ctrl_char::NB_SPACE) =>
                {
                    let c = if *code == ctrl_char::HYPHEN {
                        '-'
                    } else {
                        '\u{00a0}'
                    };
                    let shape_id = shape_id_at(para, pos);
                    let lang = lang_slot_of(c);
                    match pieces.last_mut() {
                        Some(last) if last.shape_id == shape_id && last.lang == lang => {
                            last.text.push(c);
                        }
                        _ => pieces.push(Piece {
                            shape_id,
                            lang,
                            text: c.to_string(),
                            start: pos,
                        }),
                    }
                }
                // FW_SPACE (31) gets a fixed 1em advance after relative-size and
                // width-scaling adjustments, independent of the proportional space glyph.
                HwpChar::CharCtrl(code) if *code == ctrl_char::FW_SPACE => {
                    let shape = doc.header.char_shapes.get(shape_id_at(para, pos) as usize);
                    if let Some(run) = fw_space_run(store, doc, shape, pos) {
                        items.push((pieces.len(), InlineItem::Run(run)));
                        pieces.push(Piece {
                            shape_id: shape_id_at(para, pos + 1),
                            lang: 0,
                            text: String::new(),
                            start: pos + 1,
                        });
                    }
                }
                // Forced line break: split lines inside the same paragraph (code blocks, shift+enter).
                HwpChar::CharCtrl(code) if *code == ctrl_char::LINE_BREAK => {
                    items.push((pieces.len(), InlineItem::LineBreak(pos + 1)));
                    // Text after the break starts a new piece (so it does not merge into the one before).
                    pieces.push(Piece {
                        shape_id: shape_id_at(para, pos + 1),
                        lang: 0,
                        text: String::new(),
                        start: pos + 1,
                    });
                }
                _ => {} // v1 rendering leaves out the other controls
            }
        }
        pos += w;
    }

    // 2. Shape each piece
    let mut out = Vec::new();
    let mut item_iter = items.into_iter().peekable();
    for (piece_idx, piece) in pieces.into_iter().enumerate() {
        while let Some((at, _)) = item_iter.peek() {
            if *at <= piece_idx {
                let (_, item) = item_iter.next().expect("peek 확인됨");
                out.push(item);
            } else {
                break;
            }
        }
        if piece.text.is_empty() {
            continue;
        }
        let shape = doc.header.char_shapes.get(piece.shape_id as usize);
        let runs = shape_piece(store, doc, shape, piece.lang, &piece.text, piece.start);
        if runs.is_empty() {
            warnings.push(
                RenderIssueCode::ShapingFailed,
                piece.text.len().to_le_bytes(),
            );
        }
        for run in runs {
            out.push(InlineItem::Run(run));
        }
    }
    for (_, item) in item_iter {
        out.push(item);
    }
    out
}

pub(crate) fn page_auto_control(
    para: &Paragraph,
    control_index: usize,
) -> Option<crate::page_number::AutoNumber> {
    auto_control(para, control_index).filter(|auto| auto.kind == 0)
}

fn auto_control(para: &Paragraph, control_index: usize) -> Option<crate::page_number::AutoNumber> {
    let hwp_model::Control::Generic(control) = para.controls.get(control_index)? else {
        return None;
    };
    if control.ctrl_id != *b"atno" {
        return None;
    }
    crate::page_number::parse_atno(&control.data)
}

/// The atno kinds drawn with their stored number: footnote and endnote (1, 2; rule B19, #672)
/// and figure and table caption numbers (3, 4; #600 GE-6).
fn is_stored_kind(kind: u8) -> bool {
    matches!(kind, 1..=4)
}

/// Whether control `control_index` is an atno drawn with its stored number (kinds 1 to 4).
fn is_stored_atno(para: &Paragraph, control_index: usize) -> bool {
    auto_control(para, control_index).is_some_and(|auto| is_stored_kind(auto.kind))
}

/// An atno with a stored number (kinds 1 to 4) and that value: a note's own marker (rule B19,
/// #672) or a figure or table caption number (#600 GE-6), drawn inline where Hancom put it.
/// The stored number is printed as is, never renumbered.
fn note_auto_control(
    para: &Paragraph,
    control_index: usize,
) -> Option<(crate::page_number::AutoNumber, u32)> {
    let auto = auto_control(para, control_index).filter(|auto| is_stored_kind(auto.kind))?;
    let hwp_model::Control::Generic(control) = para.controls.get(control_index)? else {
        return None;
    };
    let number = u16::from_le_bytes([*control.data.get(4)?, *control.data.get(5)?]);
    Some((auto, u32::from(number)))
}

/// The printed text of a stored number (atno kinds 1 to 4), whether it is superscript, and
/// whether it is a note number (kind 1 or 2, drawn at the note superscript size), e.g. `(i)`
/// for footnote 1 in ROMAN_SMALL with `(` `)` (probe `issue-672/notes-c`).
fn note_auto_text(
    para: &Paragraph,
    control_index: usize,
    warnings: &mut RenderIssueAccumulator,
) -> Option<(String, bool, bool)> {
    let (auto, number) = note_auto_control(para, control_index)?;
    let text = crate::page_number::format_page_number(
        number,
        auto.format,
        auto.user_char,
        auto.prefix_char,
        auto.suffix_char,
        warnings,
    );
    Some((text, auto.superscript, matches!(auto.kind, 1 | 2)))
}

/// How an autoNum's superscript decoration is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AutoSuperscript {
    None,
    /// The generic superscript char attribute (page numbers; not measured against Hancom).
    Generic,
    /// A note number, at the size and raise measured on Hancom (rule B19, #672).
    Note,
}

/// Applies an autoNum's superscript decoration to its char shape.
///
/// A note number follows Hancom: 75% of the body size with its baseline 0.2 em (of the body
/// size) above the text baseline. In HCR Batang `(i)` `(ii)` `(iii)` are 6.978/9.136/11.295 pt
/// wide in issue-672 notes-b/c, 7.53 pt each against the font's advances, with the baseline
/// 2.02 pt up at 10 pt. The generic superscript bit (65%, +0.34 em) drew them 1 pt narrower, so
/// the note text started early (rule B19, #672). The char offset is a percentage of the scaled
/// size, so 0.2 em of the body is 27% of the 75% size.
fn apply_auto_superscript(shape: &mut CharShape, superscript: AutoSuperscript) {
    match superscript {
        AutoSuperscript::None => {}
        AutoSuperscript::Generic => shape.attr |= 1 << 15,
        AutoSuperscript::Note => {
            shape.base_size = (shape.base_size as f32 * 0.75).round() as i32;
            for offset in &mut shape.offsets {
                *offset = offset.saturating_add(27);
            }
        }
    }
}

fn auto_number_run(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    pos: u32,
    text: &str,
    superscript: AutoSuperscript,
) -> Option<ShapedRun> {
    let base_id = shape_id_at(para, pos);
    let mut shape = doc
        .header
        .char_shapes
        .get(base_id as usize)
        .cloned()
        .unwrap_or_else(|| CharShape {
            ratios: [100; LANG_COUNT],
            rel_sizes: [100; LANG_COUNT],
            base_size: 1000,
            shade_color: 0xFFFF_FFFF,
            ..CharShape::default()
        });
    apply_auto_superscript(&mut shape, superscript);
    let lang = if text.chars().any(|c| ('가'..='힣').contains(&c)) {
        0
    } else {
        1
    };
    // Keep the whole decorated value in one run. Missing decoration glyphs
    // become tofu rather than making later characters disappear.
    let face_id = shape.face_ids.get(lang).copied().unwrap_or(0);
    let face_name = doc
        .header
        .fonts
        .get(lang)
        .and_then(|faces| faces.get(face_id as usize))
        .map(|face| face.name.as_str())
        .unwrap_or("");
    let bold = shape.is_bold() || is_heavy_name(face_name);
    let selection = store.resolve_selection(doc, lang, face_id, bold)?;
    shape_with_font(
        &selection.font,
        &shape,
        lang,
        text,
        pos,
        selection.faux_bold,
    )
}

/// Shapes one piece. When the resolved primary font lacks some characters (.notdef), only those
/// characters move to a coverage fallback font, with a separate [`ShapedRun`] per font boundary
/// (e.g. macOS "휴먼명조" has no ❍ (U+274D): fall back to HCR/Noto, so no tofu (□) shows).
fn shape_piece(
    store: &mut FontStore,
    doc: &Document,
    shape: Option<&CharShape>,
    lang: usize,
    text: &str,
    start_wchar: u32,
) -> Vec<ShapedRun> {
    let default_shape = CharShape::default();
    let cs = shape.unwrap_or(&default_shape);
    let face_id = cs.face_ids.get(lang).copied().unwrap_or(0);

    // Resolve the requested weight before splitting by glyph coverage. This
    // lets a real bold face flow through all primary segments and leaves faux
    // bold only on a family with no exact bold face.
    let face_name = doc
        .header
        .fonts
        .get(lang)
        .and_then(|faces| faces.get(face_id as usize))
        .map(|face| face.name.as_str())
        .unwrap_or("");
    let bold = cs.is_bold() || is_heavy_name(face_name);
    let Some(primary_selection) = store.resolve_selection(doc, lang, face_id, bold) else {
        return Vec::new();
    };
    let primary = primary_selection.font.clone();
    let primary_faux_bold = primary_selection.faux_bold;

    // Assign a font per character: primary if it has the glyph, else the coverage fallback font.
    let primary_face = rustybuzz::ttf_parser::Face::parse(&primary.data, primary.index).ok();
    let primary_covers = |c: char| {
        // Spaces and control characters always use primary (no needless fallback split).
        c.is_whitespace()
            || primary_face
                .as_ref()
                .and_then(|f| f.glyph_index(c))
                .is_some_and(|g| g.0 != 0)
    };

    // Split into (font, text, start wchar) segments. start_wchar is an offset in UTF-16 code
    // units, so each character advances it by len_utf16() (BMP=1, others=2); otherwise a non-BMP
    // character would shift start_wchar and break link ranges and the lineseg mapping.
    let mut segments: Vec<(Arc<LoadedFont>, String, u32, bool)> = Vec::new();
    let mut cur = start_wchar;
    for c in text.chars() {
        let selection = if primary_covers(c) {
            FontSelection {
                font: primary.clone(),
                faux_bold: primary_faux_bold,
            }
        } else {
            store
                .font_covering_selection(c, bold)
                .unwrap_or_else(|| FontSelection {
                    font: primary.clone(),
                    faux_bold: primary_faux_bold,
                })
        };
        match segments.last_mut() {
            Some((f, t, _, faux_bold))
                if Arc::ptr_eq(f, &selection.font) && *faux_bold == selection.faux_bold =>
            {
                t.push(c)
            }
            _ => segments.push((selection.font, c.to_string(), cur, selection.faux_bold)),
        }
        cur += c.len_utf16() as u32;
    }

    segments
        .into_iter()
        .filter_map(|(font, seg_text, seg_start, faux_bold)| {
            shape_with_font(&font, cs, lang, &seg_text, seg_start, faux_bold)
        })
        .collect()
}

/// Shapes FW_SPACE as a space glyph, then overrides its advance with the
/// effective 1em width (relative size and width scaling, excluding tracking).
fn fw_space_run(
    store: &mut FontStore,
    doc: &Document,
    shape: Option<&CharShape>,
    pos: u32,
) -> Option<ShapedRun> {
    let mut run = shape_piece(store, doc, shape, 1, " ", pos)
        .into_iter()
        .next()?;
    let em = run.size_pt * run.x_scale;
    for g in &mut run.glyphs {
        g.x_advance = em;
    }
    run.width_pt = em * run.glyphs.len() as f32;
    run.fw_space = true;
    Some(run)
}

/// Letter spacing factor. Hangul multiplies **the character's own advance** by the spacing %
/// (`advance × (100 + pct) / 100`); it does not add a fixed share of the font size.
///
/// For full-width Hangul characters (1.0 em) the two readings agree, but Latin tells them apart.
/// Oracle measurement (11pt, spacing -10%, HCR Dotum, the 6 letters of `Career`): product 31.99pt
/// against 32.07pt measured, sum 29.52pt. Sub/superscript and relative size are already in
/// `size_pt`, so the factor alone covers them too. Details: 07-hangul-compat-rules B9.
fn letter_spacing_ratio(pct: i8) -> f32 {
    (100.0 + f32::from(pct)) / 100.0
}

/// Width of a space (pt). With `글꼴에 어울리는 빈칸` (font-matched space, CHAR_SHAPE bit25) off, Hangul
/// uses **a fixed 1/2 em** instead of the font's space glyph. Oracle measurement: on a line at 11pt with
/// spacing 0 a space is 5.49pt (0.499 em), while the space glyph of the same font is 0.3 em (3.30pt).
fn fixed_space_pt(cs: &CharShape, size_pt: f32, x_scale: f32) -> Option<f32> {
    (!cs.uses_font_space()).then_some(size_pt * 0.5 * x_scale)
}

/// Shapes text with one resolved font into a [`ShapedRun`], applying script,
/// letter spacing, scaling, shade, shadow, outline, emboss, and engrave fields. `bold` is
/// synthetic weight selected by the caller only when an exact Bold face is absent.
fn shape_with_font(
    font: &Arc<LoadedFont>,
    cs: &CharShape,
    lang: usize,
    text: &str,
    start_wchar: u32,
    bold: bool,
) -> Option<ShapedRun> {
    let face = rustybuzz::Face::from_slice(&font.data, font.index)?;
    let upem = face.units_per_em() as f32;

    // Size: base size × relative size % of the language
    let base = if cs.base_size > 0 { cs.base_size } else { 1000 };
    let rel = cs.rel_sizes.get(lang).copied().unwrap_or(100).max(1);
    let full_size = (base as f32 / 100.0) * (rel as f32 / 100.0);
    // Super/subscript: shrink to ~65% and shift the baseline (from the full size). Add the manual position (offsets%).
    let (sup, sub) = (cs.is_superscript(), cs.is_subscript());
    let size_pt = if sup || sub {
        full_size * 0.65
    } else {
        full_size
    };
    let scale = size_pt / upem;
    let y_raise = {
        let mut r = full_size * cs.char_offset(lang) as f32 / 100.0;
        if sup {
            r += full_size * 0.34;
        }
        if sub {
            r -= full_size * 0.16;
        }
        r
    };

    let spacing_ratio = letter_spacing_ratio(cs.spacings.get(lang).copied().unwrap_or(0));
    let x_scale = cs.ratios.get(lang).copied().unwrap_or(100).max(1) as f32 / 100.0;
    let space_pt = fixed_space_pt(cs, size_pt, x_scale);

    // Keep U+00A0 in the run source for wrap semantics while shaping it as an
    // ordinary space, so NB_SPACE takes the same width as a regular one.
    let shaping_text = if text.contains('\u{00a0}') {
        Cow::Owned(text.replace('\u{00a0}', " "))
    } else {
        Cow::Borrowed(text)
    };
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(&shaping_text);
    // A character shape with kerning (bit30) off does not use the font's kerning pairs. rustybuzz
    // turns `kern` on by default, so it must be turned off explicitly for the widths of Latin words
    // to match Hangul (measured: 0.35pt difference for `Career` at 11pt in HCR Dotum).
    let kern_off = [rustybuzz::Feature::new(
        rustybuzz::ttf_parser::Tag::from_bytes(b"kern"),
        0,
        ..,
    )];
    let features: &[rustybuzz::Feature] = if cs.uses_kerning() { &[] } else { &kern_off };
    let output = rustybuzz::shape(&face, features, buffer);

    let mut glyphs = Vec::with_capacity(output.len());
    let mut width = 0.0f32;
    for (info, gpos) in output.glyph_infos().iter().zip(output.glyph_positions()) {
        // A space never joins a shaping cluster, so its cluster byte identifies it.
        let is_space = shaping_text.as_bytes().get(info.cluster as usize) == Some(&b' ');
        let natural = match space_pt {
            Some(fixed) if is_space => fixed,
            _ => gpos.x_advance as f32 * scale * x_scale,
        };
        let advance = natural * spacing_ratio;
        glyphs.push(Glyph {
            id: info.glyph_id as u16,
            x_advance: advance,
            x_offset: gpos.x_offset as f32 * scale * x_scale,
            y_offset: gpos.y_offset as f32 * scale + y_raise,
        });
        width += advance;
    }

    Some(ShapedRun {
        font: font.clone(),
        size_pt,
        x_scale,
        color: cs.text_color,
        bold,
        italic: cs.is_italic(),
        underline_kind: cs.underline_kind(),
        underline_shape: cs.underline_shape_code(),
        strike: cs.has_strike(),
        strike_shape: cs.strike_shape_code(),
        emphasis: cs.emphasis_kind(),
        underline_color: cs.underline_color,
        shade_color: if cs.has_shade() {
            cs.shade_color
        } else {
            0xFFFF_FFFF
        },
        shadow: cs.has_shadow().then_some(cs.shadow_color),
        shadow_gap: cs.shadow_gap,
        outline: cs.has_outline(),
        emboss: cs.is_emboss(),
        engrave: cs.is_engrave(),
        border_fill_id: cs.border_fill_id,
        glyphs,
        width_pt: width,
        text: text.to_string(),
        start_wchar,
        fw_space: false,
    })
}

/// Whether the font name belongs to a heavy/bold family, for the faux-bold decision on substitutes.
fn is_heavy_name(name: &str) -> bool {
    const HEAVY: &[&str] = &[
        "견고딕",
        "견명조",
        "헤드라인",
        "굵은",
        "Heavy",
        "Black",
        "ExtraBold",
        "Ultra",
        "Bold",
    ];
    HEAVY.iter().any(|k| name.contains(k))
}

/// Hyperlink color (COLORREF 0x00BBGGRR = blue).
const LINK_BLUE: u32 = 0x00CC_0000;

/// WCHAR ranges [start, end) of the link text of the hyperlinks (`%hlk` fields) in a paragraph:
/// between FIELD_START (ExtCtrl code 3, ctrl_id %hlk) and FIELD_END (InlineCtrl code 4).
pub fn hyperlink_ranges(para: &Paragraph) -> Vec<(u32, u32)> {
    const FIELD_START: u16 = 3;
    const FIELD_END: u16 = 4;
    let mut ranges = Vec::new();
    let mut wpos = 0u32;
    for (i, ch) in para.chars.iter().enumerate() {
        if let HwpChar::ExtCtrl { code, ctrl_id, .. } = ch
            && *code == FIELD_START
            && ctrl_id == b"%hlk"
        {
            let start = wpos + ch.wchar_width();
            let mut end = start;
            for next in &para.chars[i + 1..] {
                if let HwpChar::InlineCtrl { code, .. } = next
                    && *code == FIELD_END
                {
                    break;
                }
                end += next.wchar_width();
            }
            if end > start {
                ranges.push((start, end));
            }
        }
        wpos += ch.wchar_width();
    }
    ranges
}

/// Gives runs inside a link range an underline and the link color (field boundary controls cut
/// the pieces, so link text is its own Run and start_wchar decides). No effect for empty ranges.
pub fn apply_link_style(items: &mut [InlineItem], links: &[(u32, u32)]) {
    if links.is_empty() {
        return;
    }
    for item in items.iter_mut() {
        if let InlineItem::Run(run) = item
            && links
                .iter()
                .any(|&(a, b)| run.start_wchar >= a && run.start_wchar < b)
        {
            run.underline_kind = 1;
            run.color = LINK_BLUE;
            run.underline_color = LINK_BLUE;
        }
    }
}

/// Shapes any string with the default character shape (for synthesized text such as equation approximations).
/// Uses the Hangul slot font when the text has Hangul, else the Latin slot font.
pub fn shape_plain(
    store: &mut FontStore,
    doc: &Document,
    text: &str,
    size_pt: f32,
    color: u32,
    italic: bool,
) -> Option<ShapedRun> {
    let cs = CharShape {
        // Rounded: 8.4 pt is a little less than 840 hundredths in f32.
        base_size: (size_pt * 100.0).round() as i32,
        ratios: [100; LANG_COUNT],
        rel_sizes: [100; LANG_COUNT],
        attr: u32::from(italic), // bit0 = italic (equation variables)
        text_color: color,
        // 0xFFFFFFFF = no shading. The default 0 would read as "opaque black background" and cover the
        // marker with a black box (shared by footnote, equation and list markers: the black bar trap).
        shade_color: 0xFFFF_FFFF,
        ..CharShape::default()
    };
    let lang = if text.chars().any(|c| ('가'..='힣').contains(&c)) {
        0
    } else {
        1
    };
    // Synthesized text (equations, markers) places a single Run, so shape it whole with the primary font.
    // The per-character fallback of shape_piece splits into several Runs; taking only the first segment
    // here would lose the remaining characters. Unsupported characters stay tofu but are not dropped
    // (per-character fallback is only for the body path, shape_range).
    let face_id = cs.face_ids.get(lang).copied().unwrap_or(0);
    let selection = store.resolve_selection(doc, lang, face_id, cs.is_bold())?;
    shape_with_font(&selection.font, &cs, lang, text, 0, selection.faux_bold)
}

/// Shapes external text (sources without a document CharShape, such as WMF ExtTextOut) with one
/// resolved font. A minimal CharShape path: size, color and italic only, no decoration.
pub(crate) fn shape_text_with_font(
    font: &Arc<LoadedFont>,
    size_pt: f32,
    color: u32,
    italic: bool,
    text: &str,
    faux_bold: bool,
) -> Option<ShapedRun> {
    let cs = CharShape {
        base_size: (size_pt * 100.0).round() as i32,
        ratios: [100; LANG_COUNT],
        rel_sizes: [100; LANG_COUNT],
        attr: u32::from(italic), // bit0 = italic
        text_color: color,
        // 0xFFFFFFFF = no shading (see the black bar trap comment in shape_plain).
        shade_color: 0xFFFF_FFFF,
        ..CharShape::default()
    };
    let lang = if text.chars().any(|c| ('가'..='힣').contains(&c)) {
        0
    } else {
        1
    };
    shape_with_font(font, &cs, lang, text, 0, faux_bold)
}

/// Shapes synthetic text with a source document character shape. Positioned
/// page numbers use this path so their font, weight, size, and decorations
/// match the run containing the page-number control.
pub(crate) fn shape_plain_with_char_shape(
    store: &mut FontStore,
    doc: &Document,
    text: &str,
    char_shape_id: hwp_model::CharShapeId,
) -> Option<ShapedRun> {
    let shape = doc.header.char_shapes.get(char_shape_id.0 as usize)?;
    let lang = if text.chars().any(|c| ('가'..='힣').contains(&c)) {
        0
    } else {
        1
    };
    let face_id = shape.face_ids.get(lang).copied().unwrap_or(0);
    let face_name = doc
        .header
        .fonts
        .get(lang)
        .and_then(|faces| faces.get(face_id as usize))
        .map(|face| face.name.as_str())
        .unwrap_or("");
    let bold = shape.is_bold() || is_heavy_name(face_name);
    let selection = store.resolve_selection(doc, lang, face_id, bold)?;
    shape_with_font(&selection.font, shape, lang, text, 0, selection.faux_bold)
}

/// Footnote/endnote marker in the body (superscript number). Follows the character shape around it at
/// ~65% size with a raised baseline. The glyph↔WCHAR mapping (start_wchar) stays at the anchor.
fn note_mark_run(
    store: &mut FontStore,
    doc: &Document,
    para: &Paragraph,
    pos: u32,
    number: u32,
) -> Option<ShapedRun> {
    let base_id = shape_id_at(para, pos);
    let base = doc.header.char_shapes.get(base_id as usize).cloned();
    let base_size = base
        .as_ref()
        .map(|c| if c.base_size > 0 { c.base_size } else { 1000 })
        .unwrap_or(1000);
    let mut cs = base.unwrap_or_else(|| CharShape {
        ratios: [100; LANG_COUNT],
        rel_sizes: [100; LANG_COUNT],
        shade_color: 0xFFFF_FFFF,
        ..CharShape::default()
    });
    cs.base_size = ((base_size as f32) * 0.65).max(500.0) as i32;
    cs.attr = 0; // a marker needs no synthesized effect such as bold or italic
    let text = number.to_string();
    // A marker is a single run (digits): take only the first segment.
    let mut run = shape_piece(store, doc, Some(&cs), 1, &text, pos)
        .into_iter()
        .next()?;
    // Superscript: raise it (y-up coordinates; the backend raises by y_offset from baseline-y).
    let raise = (base_size as f32 / 100.0) * 0.34;
    for g in &mut run.glyphs {
        g.y_offset += raise;
    }
    Some(run)
}

#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::fonts::LoadedFont;
    use std::sync::Arc;

    fn synthetic_run(text: &str, glyph_ids: &[u16]) -> ShapedRun {
        let glyphs: Vec<Glyph> = glyph_ids
            .iter()
            .copied()
            .map(|id| Glyph {
                id,
                x_advance: 10.0,
                x_offset: 0.0,
                y_offset: 0.0,
            })
            .collect();
        ShapedRun {
            font: Arc::new(LoadedFont {
                data: Arc::new(Vec::new()),
                index: 0,
                family: String::new(),
            }),
            size_pt: 10.0,
            x_scale: 1.0,
            color: 0,
            bold: false,
            italic: false,
            underline_kind: 0,
            underline_shape: 0,
            strike: false,
            strike_shape: 0,
            emphasis: 0,
            underline_color: 0xFFFF_FFFF,
            shade_color: 0xFFFF_FFFF,
            shadow: None,
            shadow_gap: (0, 0),
            outline: false,
            emboss: false,
            engrave: false,
            border_fill_id: 0,
            width_pt: glyphs.iter().map(|glyph| glyph.x_advance).sum(),
            glyphs,
            text: text.to_string(),
            start_wchar: 0,
            fw_space: false,
        }
    }

    fn glyph_info(cluster: u32) -> rustybuzz::GlyphInfo {
        let mut info = rustybuzz::GlyphInfo::default();
        info.cluster = cluster;
        info
    }

    fn empty_font() -> Arc<LoadedFont> {
        Arc::new(LoadedFont {
            data: Arc::new(Vec::new()),
            index: 0,
            family: String::new(),
        })
    }

    fn field_start() -> HwpChar {
        HwpChar::ExtCtrl {
            code: 3,
            ctrl_id: *b"%hlk",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        }
    }
    fn field_end() -> HwpChar {
        HwpChar::InlineCtrl {
            code: 4,
            payload: vec![0; 12],
        }
    }

    #[test]
    fn 하이퍼링크_범위() {
        let para = Paragraph {
            chars: vec![
                HwpChar::Text('a'),
                field_start(),
                HwpChar::Text('네'),
                HwpChar::Text('이'),
                HwpChar::Text('버'),
                field_end(),
                HwpChar::Text('b'),
            ],
            ..Paragraph::default()
        };
        // a=1 WCHAR, ExtCtrl=8 → link starts at 1+8=9, '네이버'=3 → (9, 12).
        assert_eq!(hyperlink_ranges(&para), vec![(9, 12)]);
        let plain = Paragraph {
            chars: vec![HwpChar::Text('a')],
            ..Paragraph::default()
        };
        assert!(hyperlink_ranges(&plain).is_empty());
    }

    fn run_at(start: u32) -> InlineItem {
        InlineItem::Run(ShapedRun {
            font: empty_font(),
            size_pt: 10.0,
            x_scale: 1.0,
            color: 0,
            bold: false,
            italic: false,
            underline_kind: 0,
            underline_shape: 0,
            strike: false,
            strike_shape: 0,
            emphasis: 0,
            underline_color: 0xFFFF_FFFF,
            shade_color: 0xFFFF_FFFF,
            shadow: None,
            shadow_gap: (0, 0),
            outline: false,
            emboss: false,
            engrave: false,
            border_fill_id: 0,
            glyphs: Vec::new(),
            width_pt: 0.0,
            text: String::new(),
            start_wchar: start,
            fw_space: false,
        })
    }

    #[test]
    fn 링크_스타일_적용() {
        let mut items = vec![run_at(0), run_at(9), run_at(20)];
        apply_link_style(&mut items, &[(9, 12)]);
        let und: Vec<bool> = items
            .iter()
            .map(|i| matches!(i, InlineItem::Run(r) if r.underline_kind == 1))
            .collect();
        assert_eq!(und, vec![false, true, false]); // only 9 is in the link range
        if let InlineItem::Run(r) = &items[1] {
            assert_eq!(r.color, LINK_BLUE);
            assert_eq!(r.underline_color, LINK_BLUE);
        }
        // An empty range has no effect.
        let mut items2 = vec![run_at(9)];
        apply_link_style(&mut items2, &[]);
        assert!(matches!(&items2[0], InlineItem::Run(r) if r.underline_kind == 0));
    }

    #[test]
    fn shadow_offset_uses_serialized_gap() {
        // An unspecified gap retains the legacy 0.06em fallback.
        let run = synthetic_run("x", &[1]);
        let (dx, dy) = run.shadow_offset();
        assert!(
            (dx - 0.6).abs() < 0.01 && (dy - 0.6).abs() < 0.01,
            "default 0.06em"
        );
        // Serialized percentages scale with the font size (GG-11).
        let mut run = synthetic_run("x", &[1]);
        run.shadow_gap = (10, -5);
        let (dx, dy) = run.shadow_offset();
        assert!((dx - 1.0).abs() < 0.01, "x = 10% of 10pt");
        assert!((dy + 0.5).abs() < 0.01, "y = -5% of 10pt");
    }

    #[test]
    fn shape_plain_전체_텍스트_보존() {
        // Regression guard: shape_plain must shape the whole text and not, as an old version did, take
        // only the first fallback segment and drop the remaining characters. Without fonts, resolve
        // gives None and the check is skipped (CI with fonts catches it).
        let doc = hwp_convert::from_markdown("x"); // includes the default_header font (HCR Batang)
        let mut store = FontStore::new();
        let text = "abc 123 가나다";
        if let Some(run) = shape_plain(&mut store, &doc, text, 10.0, 0, false) {
            assert_eq!(run.text, text, "전체 텍스트 보존(세그먼트 누락 없음)");
            assert!(!run.glyphs.is_empty(), "글리프 생성됨");
        }
    }

    /// Both paths that take a size in points keep it to the hundredth: 8.4 is a little less than
    /// 840 hundredths in f32 (#1016).
    #[test]
    fn a_fractional_size_is_not_cut_off() {
        let doc = hwp_convert::from_markdown("x");
        let mut store = FontStore::new();
        let Some(plain) = shape_plain(&mut store, &doc, "1", 8.4, 0, false) else {
            return; // no font on this host
        };
        assert_eq!(plain.size_pt, 8.4);
        let named = shape_text_with_font(&plain.font, 8.4, 0, false, "1", false).unwrap();
        assert_eq!(named.size_pt, 8.4);
    }

    /// Shapes one synthetic paragraph for inline-control advance assertions.
    fn shape_chars(doc: &Document, store: &mut FontStore, chars: Vec<HwpChar>) -> Vec<InlineItem> {
        let para = Paragraph {
            chars,
            ..Paragraph::default()
        };
        let mut warns = RenderIssueAccumulator::new();
        shape_range(store, doc, &para, (0, para.wchar_len()), &mut warns)
    }

    fn runs_width(items: &[InlineItem]) -> f32 {
        items
            .iter()
            .map(|i| match i {
                InlineItem::Run(r) => r.width_pt,
                _ => 0.0,
            })
            .sum()
    }

    #[test]
    fn inline_control_advances_gg20() {
        let doc = hwp_convert::from_markdown("x");
        let mut store = FontStore::new();
        // Font-less environments cannot exercise the shaping assertions.
        if shape_chars(&doc, &mut store, vec![HwpChar::Text('a')]).is_empty() {
            return;
        }
        // NB_SPACE (30) retains the ordinary-space advance but remains identifiable
        // in the shaped source so the wrapping paths can suppress adjacent breaks.
        let nb = shape_chars(
            &doc,
            &mut store,
            vec![
                HwpChar::Text('a'),
                HwpChar::CharCtrl(ctrl_char::NB_SPACE),
                HwpChar::Text('b'),
            ],
        );
        let sp = shape_chars(
            &doc,
            &mut store,
            vec![HwpChar::Text('a'), HwpChar::Text(' '), HwpChar::Text('b')],
        );
        assert_eq!(nb.len(), 1, "NB_SPACE should remain in the surrounding run");
        if let InlineItem::Run(r) = &nb[0] {
            assert_eq!(r.text, "a\u{00a0}b");
            assert!(source_has_no_break_space("\u{00a0}"));
        }
        assert!(
            (runs_width(&nb) - runs_width(&sp)).abs() < 0.01,
            "NB_SPACE must use the ordinary space advance"
        );
        // HYPHEN (24) uses the natural '-' glyph advance.
        let hy = shape_chars(&doc, &mut store, vec![HwpChar::CharCtrl(ctrl_char::HYPHEN)]);
        let dash = shape_chars(&doc, &mut store, vec![HwpChar::Text('-')]);
        if let InlineItem::Run(r) = &hy[0] {
            assert_eq!(r.text, "-");
        }
        assert!(
            (runs_width(&hy) - runs_width(&dash)).abs() < 0.01,
            "HYPHEN must use the '-' glyph advance"
        );
        // FW_SPACE (31) uses the effective 1em width, independent of the
        // proportional space glyph.
        let fw = shape_chars(
            &doc,
            &mut store,
            vec![HwpChar::CharCtrl(ctrl_char::FW_SPACE)],
        );
        let cs = &doc.header.char_shapes[0];
        let em = cs.base_size as f32 / 100.0 * f32::from(cs.rel_sizes[1]) / 100.0
            * f32::from(cs.ratios[1])
            / 100.0;
        assert!(
            (runs_width(&fw) - em).abs() < 0.01,
            "FW_SPACE should be 1em ({em}); actual {}",
            runs_width(&fw)
        );
        // #643 review: the FW_SPACE run is marked, so B12's ordinary-space rule skips it.
        if let InlineItem::Run(r) = &fw[0] {
            assert!(r.fw_space);
            assert!(!source_is_space(r, " "));
        }
        let sp = shape_chars(&doc, &mut store, vec![HwpChar::Text(' ')]);
        if let InlineItem::Run(r) = &sp[0] {
            assert!(!r.fw_space);
            assert!(source_is_space(r, " "));
        }
    }

    #[test]
    fn letter_spacing_scales_each_glyph_advance_b9() {
        // Letter spacing multiplies the character's own advance; size and sub/superscript are already in size_pt.
        assert!((letter_spacing_ratio(0) - 1.0).abs() < 1e-6);
        assert!((letter_spacing_ratio(-10) - 0.9).abs() < 1e-6);
        assert!((letter_spacing_ratio(50) - 1.5).abs() < 1e-6);
        // Damaged values must stay finite too (spacing is -50..50, but a file can hold anything).
        assert!(letter_spacing_ratio(i8::MAX).is_finite());
        assert!(letter_spacing_ratio(i8::MIN).is_finite());
    }

    #[test]
    fn fixed_space_follows_use_font_space_bit_b9() {
        // With bit25 off use a fixed 1/2 em, with it on the font's space glyph.
        let mut cs = CharShape {
            base_size: 1100,
            ..CharShape::default()
        };
        assert_eq!(fixed_space_pt(&cs, 11.0, 1.0), Some(5.5));
        // The width ratio applies to spaces too.
        assert_eq!(fixed_space_pt(&cs, 11.0, 0.5), Some(2.75));
        cs.attr |= 1 << 25;
        assert!(cs.uses_font_space());
        assert_eq!(fixed_space_pt(&cs, 11.0, 1.0), None);
    }

    #[test]
    fn shaping_clusters_preserve_ligatures_combining_text_and_slices() {
        let ligature_infos = [glyph_info(0), glyph_info(1), glyph_info(4), glyph_info(5)];
        let sources = sources_from_clusters("office", &ligature_infos);
        assert_eq!(sources, ["o", "ffi", "c", "e"]);

        let combining_infos = [glyph_info(0), glyph_info(0)];
        let sources = sources_from_clusters("x\u{301}", &combining_infos);
        assert_eq!(sources.concat(), "x\u{301}");
        assert!(sources.iter().all(|source| source != "\u{fffd}"));

        let ligature = synthetic_run("ffi", &[42]);
        assert_eq!(ligature.slice(0, 1).text, "ffi");
    }
}

#[cfg(test)]
mod note_number_tests {
    use super::*;

    fn atno_para(data: Vec<u8>) -> Paragraph {
        let mut para = Paragraph::default();
        para.chars.push(HwpChar::ExtCtrl {
            code: 18,
            ctrl_id: *b"atno",
            payload: vec![0; 12],
            ctrl_index: Some(0),
        });
        para.controls
            .push(hwp_model::Control::Generic(hwp_model::GenericControl {
                ctrl_id: *b"atno",
                data,
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: None,
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }));
        para
    }

    /// Rule B19 (#672): the payload Hancom saved for footnote 2 of `issue-672/notes-c.hwpx`
    /// (ROMAN_SMALL, "(" ")", superscript) prints `(ii)`, the marker Hancom drew.
    #[test]
    fn note_auto_number_prints_its_stored_value_and_shape() {
        let data = hex(b"311000000200000028002900");
        let mut warns = RenderIssueAccumulator::new();
        let (text, sup, _) = note_auto_text(&atno_para(data), 0, &mut warns).expect("note number");
        assert_eq!(text, "(ii)");
        assert!(sup);
        // An endnote number (kind 2) prints too; a page number (kind 0) is not a note number.
        let end = hex(b"321000000100000028002900");
        assert_eq!(
            note_auto_text(&atno_para(end), 0, &mut warns).map(|t| t.0),
            Some("(i)".to_string())
        );
        let page = hex(b"000000000400000000000000");
        assert!(note_auto_text(&atno_para(page), 0, &mut warns).is_none());
    }

    /// Rule B19 (#672): a superscript note number is drawn at Hancom's 75% size and raised
    /// 0.2 em of the body (27% of the scaled size), not with the generic 65% superscript bit.
    /// A page number keeps the generic bit (not measured).
    #[test]
    fn superscript_note_number_uses_hancom_size_and_raise() {
        let body = CharShape {
            base_size: 1000,
            ..CharShape::default()
        };
        let mut note = body.clone();
        apply_auto_superscript(&mut note, AutoSuperscript::Note);
        assert_eq!(note.base_size, 750);
        assert!(!note.is_superscript());
        assert_eq!(note.char_offset(1), 27);
        let mut page = body.clone();
        apply_auto_superscript(&mut page, AutoSuperscript::Generic);
        assert_eq!((page.base_size, page.is_superscript()), (1000, true));
        let mut plain = body.clone();
        apply_auto_superscript(&mut plain, AutoSuperscript::None);
        assert_eq!(plain, body);
    }

    /// Lines shaped through one cursor are the lines shaped on their own, whatever the ranges cut,
    /// and the cursor stands at the line's first character instead of the paragraph's (#879).
    #[test]
    fn a_cursor_shapes_the_same_lines_without_reading_earlier_text_again() {
        let doc = hwp_convert::from_markdown("x");
        let mut store = FontStore::new();
        let mut para = atno_para(hex(b"030000000700000000000000"));
        let atno = para.chars.remove(0);
        para.chars = "ab 가".chars().map(HwpChar::Text).collect();
        para.chars.push(atno);
        para.chars.extend("𠀀c".chars().map(HwpChar::Text));
        para.chars.push(HwpChar::CharCtrl(ctrl_char::LINE_BREAK));
        para.chars.extend("d𠀁e".chars().map(HwpChar::Text));
        let end = para.wchar_len();
        let mut shape = |range: (u32, u32), cursor: &mut CharCursor| {
            let mut warns = RenderIssueAccumulator::new();
            let marks = HashMap::new();
            let items = shape_range_flow(
                &mut store, &doc, &para, range, cursor, &marks, None, false, None, &mut warns,
            );
            let item = |item: &InlineItem| match item {
                InlineItem::Run(run) => format!("{}@{}", run.text, run.start_wchar),
                InlineItem::LineBreak(next) => format!("break {next}"),
                _ => unreachable!("no other item in this paragraph"),
            };
            items.iter().map(item).collect::<Vec<_>>()
        };
        for a in 0..=end {
            for b in a..=end {
                let mut cursor = CharCursor::default();
                // The last range starts before the one it follows, so the walk starts over.
                for range in [(0, a), (a, b), (b, end), (a, end)] {
                    let alone = shape(range, &mut CharCursor::default());
                    assert_eq!(shape(range, &mut cursor), alone, "{a} {b}: {range:?}");
                    if range.0 < range.1 {
                        let before = para.chars[..cursor.index].iter();
                        let before: u32 = before.map(HwpChar::wchar_width).sum();
                        assert_eq!(before, cursor.pos);
                        assert!(cursor.pos >= range.0, "{a} {b}: {range:?}");
                    }
                }
            }
        }
    }

    /// #600 GE-6: a figure (kind 3) or table (kind 4) caption number draws its stored value
    /// inline, both with and without a page number in scope; the page arm takes only kind 0.
    #[test]
    fn caption_number_draws_its_stored_value_with_and_without_a_page_number() {
        let doc = hwp_convert::from_markdown("x");
        let mut store = FontStore::new();
        for (payload, label, expected) in [
            ("030000000700000000000000", "Fig. ", "7"),
            ("040000000400000000000000", "Table ", "4"),
        ] {
            let mut para = atno_para(hex(payload.as_bytes()));
            let atno = para.chars.remove(0);
            para.chars = label.chars().map(HwpChar::Text).collect();
            para.chars.push(atno);
            para.chars.extend(" caption".chars().map(HwpChar::Text));
            for page_number in [None, Some(3)] {
                let mut warns = RenderIssueAccumulator::new();
                let items = shape_range_dynamic(
                    &mut store,
                    &doc,
                    &para,
                    (0, para.wchar_len()),
                    &mut CharCursor::default(),
                    &HashMap::new(),
                    page_number,
                    false,
                    None,
                    &mut warns,
                );
                let numbers: Vec<&str> = items
                    .iter()
                    .filter_map(|item| match item {
                        InlineItem::Run(run) if run.text == expected => Some(run.text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    numbers,
                    [expected],
                    "{label}{expected} with page_number {page_number:?}"
                );
            }
        }
    }

    fn hex(s: &[u8]) -> Vec<u8> {
        s.chunks(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }
}
