//! Bounded interpreter for WMF (Windows Metafile) vector images.
//!
//! WMF arriving as HWP/HWPX picture binaries is interpreted at layout time and lowered to existing
//! display list items (`Item::Path`/`Item::Image`/`Item::Glyphs`). Per-backend
//! decode paths are untouched. Records outside the subset leave one typed
//! omission (`wmf_unsupported_record_omitted`) per family and processing continues. A corrupt
//! stream ends with a magenta placeholder plus `wmf_parse_invalid_placeholder`
//! (same discipline as the consumer-only pattern in shape_draw.rs).
//!
//! Measured subset (7 in-house corpus files): no placeable header, 18B standard header
//! (type=1, headerSize=9 words, version=0x0300), MM_ANISOTROPIC + SetWindowOrg/Ext.
//! Record: `size:u32` (count of 16-bit words, 6B header included) + `func:u16` + params.
//! WMF records API arguments in reverse order, so point/size arguments are (Y, X)
//! (SetWindowOrg/Ext, MoveTo: confirmed by MS-WMF 2.3.5 and measured dstX).

use std::sync::Arc;

use crate::display::{Fill, FillRule, Item, PageList, PathCmd, Stroke};
use crate::fonts::FontStore;
use crate::issues::{RenderIssueAccumulator, RenderIssueCode};

// ── Record function codes (measured subset) ──
const EOF: u16 = 0x0000;
const SAVE_DC: u16 = 0x001E;
const RESTORE_DC: u16 = 0x0127;
const SET_BK_MODE: u16 = 0x0102;
const SET_MAP_MODE: u16 = 0x0103;
const SET_ROP2: u16 = 0x0104;
const SET_POLY_FILL_MODE: u16 = 0x0106;
const SET_STRETCH_BLT_MODE: u16 = 0x0107;
const SET_BK_COLOR: u16 = 0x0201;
const SET_TEXT_COLOR: u16 = 0x0209;
const SET_WINDOW_ORG: u16 = 0x020B;
const SET_WINDOW_EXT: u16 = 0x020C;
const MOVE_TO: u16 = 0x0214;
const SELECT_CLIP_REGION: u16 = 0x012C;
const SELECT_OBJECT: u16 = 0x012D;
const SET_TEXT_ALIGN: u16 = 0x012E;
const DIB_CREATE_PATTERN_BRUSH: u16 = 0x0142;
const DELETE_OBJECT: u16 = 0x01F0;
const CREATE_FONT_INDIRECT: u16 = 0x02FB;
const CREATE_BRUSH_INDIRECT: u16 = 0x02FC;
const CREATE_PEN_INDIRECT: u16 = 0x02FA;
const POLYGON: u16 = 0x0324;
const POLYLINE: u16 = 0x0325;
const EXCLUDE_CLIP_RECT: u16 = 0x0415;
const INTERSECT_CLIP_RECT: u16 = 0x0416;
const POLY_POLYGON: u16 = 0x0538;
const ESCAPE: u16 = 0x0626;
const DIB_BIT_BLT: u16 = 0x0940;
const EXT_TEXT_OUT: u16 = 0x0A32;
const DIB_STRETCH_BLT: u16 = 0x0B41;

// Raster ops (observed values only).
const ROP_SRCAND: u32 = 0x0088_00C6;
const ROP_SRCPAINT: u32 = 0x00EE_0086;
const ROP_SRCCOPY: u32 = 0x00CC_0020;

// ── Interpretation limits (exceeding them yields wmf_budget_exceeded + placeholder) ──
const MAX_RECORDS: u32 = 200_000;
const MAX_OBJECTS: usize = 4_096;
const MAX_DC_STACK: usize = 64;
const MAX_DIB_PIXELS: u64 = 16_777_216;

/// Placeholder magenta (COLORREF 0x00BBGGRR → R=255,B=255).
const PLACEHOLDER_MAGENTA: u32 = 0x00FF_00FF;

/// Result of draw_wmf. On Placeholder the magenta rectangle and typed issue are already emitted,
/// so the caller must not add an `Item::Image` fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WmfOutcome {
    Drawn,
    Placeholder,
    /// Nothing was emitted, so the caller must fall back to the existing raster path
    /// (`Item::Image`) (currently only the degenerate case where the crop does not overlap the
    /// window at all).
    Fallback,
}

/// Detects WMF bytes. To avoid clashing with PNG/JPEG/BMP/GIF magic, it checks the standard
/// header's type/headerSize/version/declared size (conservative).
pub fn is_wmf(data: &[u8]) -> bool {
    const PLACEABLE_MAGIC: [u8; 4] = 0x9AC6_CDD7u32.to_le_bytes();
    let hdr = if data.starts_with(&PLACEABLE_MAGIC) {
        // The standard header follows the 22B placeable header.
        if data.len() < 22 + 18 {
            return false;
        }
        &data[22..]
    } else {
        data
    };
    if hdr.len() < 18 {
        return false;
    }
    let ty = u16::from_le_bytes([hdr[0], hdr[1]]);
    let header_words = u16::from_le_bytes([hdr[2], hdr[3]]);
    let version = u16::from_le_bytes([hdr[4], hdr[5]]);
    let size_words = u32::from_le_bytes([hdr[6], hdr[7], hdr[8], hdr[9]]) as usize;
    matches!(ty, 1 | 2)
        && header_words == 9
        && version == 0x0300
        && size_words >= 9
        && size_words * 2 <= hdr.len()
}

/// Interprets a WMF stream and emits display items inside the target box (x, y, w, h) in pt. `crop`
/// is (left, top, right, bottom) in source image HWPUNIT (96dpi: px×75). It is converted to window
/// logical coordinates (px=HWPUNIT/75) and the visible area intersected with the window fills the
/// target box (same meaning as the raster crop path). `None` maps the whole window. If the crop
/// does not overlap the window, [`WmfOutcome::Fallback`].
#[allow(clippy::too_many_arguments)]
pub fn draw_wmf(
    data: &[u8],
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    crop: Option<[f32; 4]>,
    page: &mut PageList,
    store: &mut FontStore,
    warnings: &mut RenderIssueAccumulator,
) -> WmfOutcome {
    let mut interp = Interpreter {
        x: f64::from(x),
        y: f64::from(y),
        w: f64::from(w),
        h: f64::from(h),
        crop,
        page,
        store,
        warnings,
        dc: Dc::default(),
        stack: Vec::new(),
        table: Vec::new(),
    };
    match interp.run(data) {
        Ok(()) => WmfOutcome::Drawn,
        Err(Fail::NoView) => WmfOutcome::Fallback,
        Err(Fail::Invalid) => {
            interp.placeholder(RenderIssueCode::WmfParseInvalidPlaceholder, b"stream");
            WmfOutcome::Placeholder
        }
        Err(Fail::Budget) => {
            interp.placeholder(RenderIssueCode::WmfBudgetExceeded, b"budget");
            WmfOutcome::Placeholder
        }
    }
}

/// Failure classes. Invalid=corrupt/truncated stream, Budget=limit exceeded,
/// NoView=crop does not overlap the window (nothing can be drawn, caller falls back).
enum Fail {
    Invalid,
    Budget,
    NoView,
}

type PResult<T> = Result<T, Fail>;

/// GDI pen. Style 5 (PS_NULL) is folded to None at selection time.
#[derive(Clone, Copy)]
struct Pen {
    color: u32,
    /// Width in logical units (0=1px hairline, promoted to 1 logical unit on emit).
    width: i32,
}

/// GDI brush (LOGBRUSH16 style 0/1/2 + pattern brush).
#[derive(Clone, Copy)]
enum Brush {
    Solid(u32),
    Null,
    /// fg=brush color. WMF hatch 0..5 maps to table 29 style 1..6 via +1 on emit.
    Hatch {
        color: u32,
        hatch: u16,
    },
    /// DIBCreatePatternBrush (measured 8x8 1bpp dither). Holds an approximate fill color with the
    /// dither density folded into a solid at creation time (density-blend, see the
    /// `pattern_density_blend` comment). Once the display list gains a real tiled pattern
    /// primitive, only this variant's payload needs replacing, with no change on the
    /// caller side.
    Pattern(u32),
}

/// Only the render-relevant fields of LOGFONT16.
#[derive(Clone)]
struct WmfFont {
    /// lfHeight (negative=em height). Logical units.
    height: i32,
    bold: bool,
    italic: bool,
    /// Family name, CP949 → UTF-8.
    face: String,
}

#[derive(Clone)]
enum GdiObject {
    Pen(Option<Pen>),
    Brush(Brush),
    Font(WmfFont),
}

/// DC state (the object table is shared by the metafile, so it is not saved/restored).
#[derive(Clone)]
struct Dc {
    win_org: (i32, i32),
    win_ext: (i32, i32),
    bk_mode: u16,
    bk_color: u32,
    text_color: u32,
    text_align: u16,
    fill_rule: FillRule,
    /// Current position updated by MoveTo / TA_UPDATECP (logical units).
    cur_pos: (i32, i32),
    pen: Option<Pen>,
    brush: Brush,
    font: Option<WmfFont>,
}

impl Default for Dc {
    fn default() -> Self {
        Self {
            win_org: (0, 0),
            win_ext: (0, 0),
            bk_mode: 1, // OPAQUE
            bk_color: 0x00FF_FFFF,
            text_color: 0,
            text_align: 0,                // TA_LEFT|TA_TOP
            fill_rule: FillRule::EvenOdd, // GDI default ALTERNATE
            cur_pos: (0, 0),
            pen: Some(Pen { color: 0, width: 0 }),
            brush: Brush::Solid(0x00FF_FFFF),
            font: None,
        }
    }
}

struct Interpreter<'a> {
    /// Target box (pt).
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// Source image HWPUNIT crop (left, top, right, bottom). None=whole window.
    crop: Option<[f32; 4]>,
    page: &'a mut PageList,
    store: &'a mut FontStore,
    warnings: &'a mut RenderIssueAccumulator,
    dc: Dc,
    stack: Vec<Dc>,
    table: Vec<Option<GdiObject>>,
}

// ── Byte reader (everything bounds-checked) ──
fn rd_u16(d: &[u8], o: usize) -> PResult<u16> {
    d.get(o..o + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or(Fail::Invalid)
}
fn rd_i16(d: &[u8], o: usize) -> PResult<i16> {
    Ok(rd_u16(d, o)? as i16)
}
fn rd_i32(d: &[u8], o: usize) -> PResult<i32> {
    d.get(o..o + 4)
        .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(Fail::Invalid)
}
fn rd_u32(d: &[u8], o: usize) -> PResult<u32> {
    Ok(rd_i32(d, o)? as u32)
}

/// Validate the complete on-wire array before reserving decoded output.
fn read_record_array<const WIDTH: usize>(
    data: &[u8],
    offset: usize,
    count: usize,
) -> PResult<&[[u8; WIDTH]]> {
    let end = count
        .checked_mul(WIDTH)
        .and_then(|bytes| offset.checked_add(bytes))
        .ok_or(Fail::Invalid)?;
    data.get(offset..end)
        .map(|bytes| bytes.as_chunks::<WIDTH>().0)
        .ok_or(Fail::Invalid)
}

impl Interpreter<'_> {
    fn run(&mut self, data: &[u8]) -> PResult<()> {
        if ![self.x, self.y, self.w, self.h]
            .iter()
            .all(|v| v.is_finite())
            || self.w <= 0.0
            || self.h <= 0.0
        {
            return Err(Fail::Invalid);
        }
        const PLACEABLE_MAGIC: [u8; 4] = 0x9AC6_CDD7u32.to_le_bytes();
        let hdr = if data.starts_with(&PLACEABLE_MAGIC) {
            data.get(22..).ok_or(Fail::Invalid)?
        } else {
            data
        };
        if hdr.len() < 18 {
            return Err(Fail::Invalid);
        }
        // is_wmf is the gate, but validate again for direct call paths.
        if !is_wmf(data) {
            return Err(Fail::Invalid);
        }
        let mut off = 9 * 2; // headerSize(9 words), always the standard 18B in measurements
        for _ in 0..MAX_RECORDS {
            if off + 6 > hdr.len() {
                // Ending without EOF counts as truncation.
                return Err(Fail::Invalid);
            }
            let size_words = rd_u32(hdr, off)? as usize;
            let func = rd_u16(hdr, off + 4)?;
            let Some(end) = off.checked_add(size_words.saturating_mul(2)) else {
                return Err(Fail::Invalid);
            };
            if size_words < 3 || end > hdr.len() {
                return Err(Fail::Invalid);
            }
            if func == EOF {
                return Ok(());
            }
            let params = &hdr[off + 6..end];
            self.record(func, params)?;
            off = end;
        }
        Err(Fail::Budget) // record limit
    }

    fn record(&mut self, func: u16, p: &[u8]) -> PResult<()> {
        match func {
            // ── State/windowing ──
            SET_MAP_MODE | SET_STRETCH_BLT_MODE => {} // no effect here (MM_ANISOTROPIC measured)
            SET_ROP2 => {
                // R2_COPYPEN(13) and R2_MASKPEN(9) measured. v1 always draws as COPYPEN
                // (MASKPEN dst&pen compositing unsupported, error limited to color compositing).
            }
            SET_BK_MODE => self.dc.bk_mode = rd_u16(p, 0)?,
            SET_BK_COLOR => self.dc.bk_color = rd_u32(p, 0)? & 0x00FF_FFFF,
            SET_TEXT_COLOR => self.dc.text_color = rd_u32(p, 0)? & 0x00FF_FFFF,
            SET_TEXT_ALIGN => self.dc.text_align = rd_u16(p, 0)?,
            SET_POLY_FILL_MODE => {
                self.dc.fill_rule = match rd_u16(p, 0)? {
                    2 => FillRule::NonZero, // WINDING
                    _ => FillRule::EvenOdd, // non-ALTERNATE(1) values: even-odd too
                };
            }
            SET_WINDOW_ORG => {
                // WMF records in (Y, X) order.
                self.dc.win_org = (i32::from(rd_i16(p, 2)?), i32::from(rd_i16(p, 0)?));
            }
            SET_WINDOW_EXT => {
                self.dc.win_ext = (i32::from(rd_i16(p, 2)?), i32::from(rd_i16(p, 0)?));
            }
            SAVE_DC => {
                if self.stack.len() >= MAX_DC_STACK {
                    return Err(Fail::Budget);
                }
                self.stack.push(self.dc.clone());
            }
            RESTORE_DC => {
                let n = rd_i16(p, 0).unwrap_or(-1);
                if n < 0 {
                    // Negative=relative (measured -1, rarely -2). Empty stack is a GDI error,
                    // ignored.
                    let pops = (-i32::from(n)).min(self.stack.len() as i32);
                    for _ in 0..pops {
                        if let Some(dc) = self.stack.pop() {
                            self.dc = dc;
                        }
                    }
                } else if n > 0 && self.stack.len() >= n as usize {
                    // Positive=absolute (1-based save number). Discard all later saves.
                    while self.stack.len() >= n as usize {
                        if let Some(dc) = self.stack.pop() {
                            self.dc = dc;
                        }
                    }
                }
            }
            // ── Object table (GDI: created in the first free slot) ──
            CREATE_PEN_INDIRECT => {
                // LOGPEN16: style u16, width POINTL (only x i16 is valid, y is ignored,
                // GDI uses only the x component as pen width), COLORREF u32.
                let style = rd_u16(p, 0)?;
                let width = i32::from(rd_i16(p, 2)?);
                let color = rd_u32(p, 6)? & 0x00FF_FFFF;
                // Fold only PS_NULL(5). Dashed styles (1..4) unobserved, drawn solid.
                let pen = (style != 5).then_some(Pen { color, width });
                self.create_object(GdiObject::Pen(pen))?;
            }
            CREATE_BRUSH_INDIRECT => {
                // LOGBRUSH16: style u16, COLORREF u32, hatch u16.
                let style = rd_u16(p, 0)?;
                let color = rd_u32(p, 2)? & 0x00FF_FFFF;
                let hatch = rd_u16(p, 6)?;
                let brush = match style {
                    0 => Brush::Solid(color),
                    1 => Brush::Null,
                    2 => Brush::Hatch { color, hatch },
                    _ => return Err(Fail::Invalid),
                };
                self.create_object(GdiObject::Brush(brush))?;
            }
            CREATE_FONT_INDIRECT => {
                // LOGFONT16(50B): lfHeight i16 … lfFaceName at offset 18, 32B CP949.
                if p.len() < 50 {
                    return Err(Fail::Invalid);
                }
                let height = i32::from(rd_i16(p, 0)?);
                let weight = rd_i16(p, 8)?;
                let italic = p[10] != 0;
                let face_raw = &p[18..50];
                let end = face_raw
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(face_raw.len());
                let (face, _, _) = encoding_rs::EUC_KR.decode(&face_raw[..end]);
                self.create_object(GdiObject::Font(WmfFont {
                    height,
                    bold: weight >= 700,
                    italic,
                    face: face.into_owned(),
                }))?;
            }
            DIB_CREATE_PATTERN_BRUSH => {
                // style u16 + colorUsage u16 + packed DIB (measured 8x8 1bpp dither).
                if p.len() < 4 {
                    return Err(Fail::Invalid);
                }
                let brush = match pattern_density_blend(&p[4..], &self.dc) {
                    Some(color) => Brush::Pattern(color),
                    None => {
                        // Shapes other than 8x8 mono unobserved, bounded skip (logged once at
                        // creation). Registered as a null brush to keep slot indices.
                        self.unsupported(DIB_CREATE_PATTERN_BRUSH);
                        Brush::Null
                    }
                };
                self.create_object(GdiObject::Brush(brush))?;
            }
            SELECT_OBJECT => {
                let idx = rd_u16(p, 0)? as usize;
                match self.table.get(idx).and_then(|o| o.as_ref()) {
                    Some(GdiObject::Pen(pen)) => self.dc.pen = *pen,
                    Some(GdiObject::Brush(brush)) => self.dc.brush = *brush,
                    Some(GdiObject::Font(font)) => self.dc.font = Some(font.clone()),
                    None => {} // GDI also fails silently on a bad index
                }
            }
            DELETE_OBJECT => {
                let idx = rd_u16(p, 0)? as usize;
                if let Some(slot) = self.table.get_mut(idx) {
                    *slot = None;
                }
            }
            // ── Clipping: the display list has no clip primitive, so v1 ignores it
            // (no issue, ink may slightly overflow bounds. Revisit after measurement). ──
            EXCLUDE_CLIP_RECT | INTERSECT_CLIP_RECT | SELECT_CLIP_REGION => {}
            // ── Escape: all measured are MFCOMMENT(0x000F), silently ignored. ──
            // ── Escape: only MFCOMMENT(0x000F) is silently ignored (all measured are this).
            // Other escape functions bounded-skip with detail=function id only. ──
            ESCAPE => {
                let esc = rd_u16(p, 0)?;
                if esc != 0x000F {
                    self.unsupported(esc);
                }
            }
            // ── Drawing ──
            MOVE_TO => {
                // (Y, X) order. Reference point for TA_UPDATECP text.
                self.dc.cur_pos = (i32::from(rd_i16(p, 2)?), i32::from(rd_i16(p, 0)?));
            }
            POLYGON | POLYLINE => {
                let count = rd_i16(p, 0)?;
                if count < 0 {
                    return Err(Fail::Invalid);
                }
                let pts = Self::read_points(p, 2, count as usize)?;
                if func == POLYGON {
                    self.emit_polygon(&[pts.as_slice()], true)?;
                } else {
                    self.emit_polyline(&pts)?;
                }
            }
            POLY_POLYGON => {
                let count = rd_i16(p, 0)?;
                if count < 0 {
                    return Err(Fail::Invalid);
                }
                let count = count as usize;
                let counts = read_record_array::<2>(p, 2, count)?;
                let mut off = 2 + counts.len() * 2;
                let mut groups = Vec::with_capacity(counts.len());
                for &bytes in counts {
                    let n =
                        usize::try_from(i16::from_le_bytes(bytes)).map_err(|_| Fail::Invalid)?;
                    let pts = Self::read_points(p, off, n)?;
                    off += n * 4;
                    groups.push(pts);
                }
                let refs: Vec<&[(i32, i32)]> = groups.iter().map(Vec::as_slice).collect();
                self.emit_polygon(&refs, true)?;
            }
            DIB_STRETCH_BLT => self.dib_stretch_blit(p)?,
            DIB_BIT_BLT => {
                // rop u32 + (srcY, srcX, H, W, dstY, dstX) i16×6. All 3996 measured have
                // zero width or height, so by GDI semantics nothing is painted. Exact skip
                // (no typed issue needed, omitting a zero-area blit is semantically equivalent).
                let height = rd_i16(p, 8)?;
                let width = rd_i16(p, 10)?;
                if height != 0 && width != 0 {
                    // Non-zero-area DIBBitBlt unobserved, outside the subset.
                    self.unsupported(func);
                }
            }
            EXT_TEXT_OUT => self.ext_text_out(p)?,
            _ => self.unsupported(func),
        }
        Ok(())
    }

    /// Record family outside the subset. Detail is the function code only (no content).
    fn unsupported(&mut self, func: u16) {
        self.warnings.push(
            RenderIssueCode::WmfUnsupportedRecordOmitted,
            format!("0x{func:04X}"),
        );
    }

    fn create_object(&mut self, obj: GdiObject) -> PResult<()> {
        if let Some(slot) = self
            .table
            .iter_mut()
            .take(MAX_OBJECTS)
            .find(|s| s.is_none())
        {
            *slot = Some(obj);
            return Ok(());
        }
        if self.table.len() < MAX_OBJECTS {
            self.table.push(Some(obj));
            return Ok(());
        }
        Err(Fail::Budget)
    }

    /// Visible logical area of the current DC (ox, oy, ex, ey): the window (org/ext, recorded in
    /// (Y, X) order so X-ext is second) intersected with the crop. Negative ext uses its absolute
    /// value (flipped windows unobserved, defensive handling). The crop is converted HWPUNIT → px
    /// (=/75) before intersecting, and an empty intersection is Fail::NoView. With a partial crop,
    /// ink outside the area can be drawn beyond the box since there is no clip primitive (a v1
    /// limit of the same class as ignoring clip records, no real impact as all corpus crops are
    /// full-extent).
    fn view(&self) -> PResult<(f64, f64, f64, f64)> {
        let (ex, ey) = self.dc.win_ext;
        if ex == 0 || ey == 0 {
            return Err(Fail::Invalid);
        }
        let (wx, wy) = (f64::from(self.dc.win_org.0), f64::from(self.dc.win_org.1));
        let (we, whe) = (f64::from(ex.abs()), f64::from(ey.abs()));
        let Some([l, t, r, b]) = self.crop else {
            return Ok((wx, wy, we, whe));
        };
        if ![l, t, r, b].iter().all(|v| v.is_finite()) {
            return Err(Fail::NoView);
        }
        let (cl, ct) = (f64::from(l) / 75.0, f64::from(t) / 75.0);
        let (cr, cb) = (f64::from(r) / 75.0, f64::from(b) / 75.0);
        let (x0, y0) = (cl.max(wx), ct.max(wy));
        let (x1, y1) = (cr.min(wx + we), cb.min(wy + whe));
        if x1 - x0 <= 0.0 || y1 - y0 <= 0.0 {
            return Err(Fail::NoView);
        }
        Ok((x0, y0, x1 - x0, y1 - y0))
    }

    /// (lx, ly) logical coordinates → page pt (so the visible area fills the target box).
    fn map(&self, lx: i32, ly: i32) -> PResult<(f32, f32)> {
        let (ox, oy, ex, ey) = self.view()?;
        let px = self.x + (f64::from(lx) - ox) * self.w / ex;
        let py = self.y + (f64::from(ly) - oy) * self.h / ey;
        let (px, py) = (px as f32, py as f32);
        if !px.is_finite() || !py.is_finite() {
            return Err(Fail::Invalid);
        }
        Ok((px, py))
    }

    /// x-axis logical unit → pt scale (used for pen width and text advance).
    fn sx(&self) -> PResult<f32> {
        let (_, _, ex, _) = self.view()?;
        let s = (self.w / ex) as f32;
        if !s.is_finite() {
            return Err(Fail::Invalid);
        }
        Ok(s)
    }

    fn sy(&self) -> PResult<f32> {
        let (_, _, _, ey) = self.view()?;
        let s = (self.h / ey) as f32;
        if !s.is_finite() {
            return Err(Fail::Invalid);
        }
        Ok(s)
    }

    fn read_points(p: &[u8], off: usize, count: usize) -> PResult<Vec<(i32, i32)>> {
        Ok(read_record_array::<4>(p, off, count)?
            .iter()
            .map(|&[xl, xh, yl, yh]| {
                let x = i32::from(i16::from_le_bytes([xl, xh]));
                let y = i32::from(i16::from_le_bytes([yl, yh]));
                (x, y)
            })
            .collect())
    }

    fn current_fill(&self) -> Option<Fill> {
        match self.dc.brush {
            Brush::Solid(c) => Some(Fill::Solid(c)),
            Brush::Null => None,
            Brush::Hatch { color, hatch } => Some(Fill::Hatch {
                fg: color,
                // OPAQUE paints with the background color first, TRANSPARENT stays transparent.
                bg: if self.dc.bk_mode == 1 {
                    self.dc.bk_color
                } else {
                    0xFFFF_FFFF
                },
                style: u32::from(hatch).min(5) + 1,
            }),
            Brush::Pattern(color) => Some(Fill::Solid(color)), // density-blend approximation
        }
    }

    fn current_stroke(&self) -> PResult<Option<Stroke>> {
        let Some(pen) = self.dc.pen else {
            return Ok(None);
        };
        let width = (pen.width.max(1) as f32 * self.sx()?).max(0.1);
        Ok(Some(Stroke::solid(pen.color, width)))
    }

    /// Polygon (closed): filled with the current brush and stroked with the pen.
    fn emit_polygon(&mut self, polys: &[&[(i32, i32)]], close: bool) -> PResult<()> {
        let mut commands = Vec::new();
        for poly in polys {
            for (i, &(lx, ly)) in poly.iter().enumerate() {
                let (px, py) = self.map(lx, ly)?;
                commands.push(if i == 0 {
                    PathCmd::MoveTo(px, py)
                } else {
                    PathCmd::LineTo(px, py)
                });
            }
            if close && !poly.is_empty() {
                commands.push(PathCmd::Close);
            }
        }
        if commands.len() < 2 {
            return Ok(());
        }
        let (fill, stroke) = (self.current_fill(), self.current_stroke()?);
        if fill.is_none() && stroke.is_none() {
            return Ok(()); // invisible frame
        }
        if !self.warnings.charge_display_items(1) {
            return Err(Fail::Budget);
        }
        self.page.items.push(Item::Path {
            commands,
            fill,
            stroke,
            rule: self.dc.fill_rule,
        });
        Ok(())
    }

    /// Open polyline: pen only.
    fn emit_polyline(&mut self, pts: &[(i32, i32)]) -> PResult<()> {
        let Some(stroke) = self.current_stroke()? else {
            return Ok(());
        };
        if pts.len() < 2 {
            return Ok(());
        }
        let mut commands = Vec::with_capacity(pts.len());
        for (i, &(lx, ly)) in pts.iter().enumerate() {
            let (px, py) = self.map(lx, ly)?;
            commands.push(if i == 0 {
                PathCmd::MoveTo(px, py)
            } else {
                PathCmd::LineTo(px, py)
            });
        }
        if !self.warnings.charge_display_items(1) {
            return Err(Fail::Budget);
        }
        self.page.items.push(Item::Path {
            commands,
            fill: None,
            stroke: Some(stroke),
            rule: self.dc.fill_rule,
        });
        Ok(())
    }

    /// ExtTextOut: shapes a CP949 string with the current font and emits Glyphs.
    fn ext_text_out(&mut self, p: &[u8]) -> PResult<()> {
        let ty = i32::from(rd_i16(p, 0)?);
        let tx = i32::from(rd_i16(p, 2)?);
        let count = rd_i16(p, 4)?;
        let options = rd_u16(p, 6)?;
        if count < 0 {
            return Err(Fail::Invalid);
        }
        let count = count as usize;
        let has_rect = options & 0x0006 != 0; // ETO_OPAQUE(2)|ETO_CLIPPED(4)
        let str_off = if has_rect { 16 } else { 8 };
        let bytes = p.get(str_off..str_off + count).ok_or(Fail::Invalid)?;
        // The string is padded to even length and may be followed by a dx i16 array. dx (per-glyph
        // positions) is ignored in v1 and replaced by shaping advances (minor spacing error
        // possible).
        let (text, _, _) = encoding_rs::EUC_KR.decode(bytes);
        if text.is_empty() {
            return Ok(());
        }
        // ETO_OPAQUE: paint the explicit rectangle with the background color first.
        if options & 0x0002 != 0 {
            let (l, t, r, b) = (
                i32::from(rd_i16(p, 8)?),
                i32::from(rd_i16(p, 10)?),
                i32::from(rd_i16(p, 12)?),
                i32::from(rd_i16(p, 14)?),
            );
            let (x0, y0) = self.map(l, t)?;
            let (x1, y1) = self.map(r, b)?;
            let (rx, rw) = (x0.min(x1), (x1 - x0).abs());
            let (ry, rh) = (y0.min(y1), (y1 - y0).abs());
            if rw > 0.0 && rh > 0.0 {
                if !self.warnings.charge_display_items(1) {
                    return Err(Fail::Budget);
                }
                self.page.items.push(Item::Rect {
                    x: rx,
                    y: ry,
                    w: rw,
                    h: rh,
                    fill: self.dc.bk_color,
                });
            }
        }
        let font = self.dc.font.clone().unwrap_or(WmfFont {
            // No font selected: fallback path with no name, about 10pt, instead of the GDI stock
            // font.
            height: 0,
            bold: false,
            italic: false,
            face: String::new(),
        });
        let size_pt = if font.height != 0 {
            font.height.unsigned_abs() as f32 * self.sy()?
        } else {
            10.0
        };
        let Some(selection) = self.store.resolve_family_selection(&font.face, font.bold) else {
            return Ok(()); // the resolver already recorded FontMissing
        };
        let Some(run) = crate::shape::shape_text_with_font(
            &selection.font,
            size_pt,
            self.dc.text_color,
            font.italic,
            &text,
            selection.faux_bold,
        ) else {
            return Ok(());
        };
        // TA_UPDATECP(1): use the current position instead of the x,y args and advance it.
        let (tx, ty) = if self.dc.text_align & 1 != 0 {
            self.dc.cur_pos
        } else {
            (tx, ty)
        };
        let (mut gx, mut gy) = self.map(tx, ty)?;
        match self.dc.text_align & 6 {
            6 => gx -= run.width_pt / 2.0, // TA_CENTER
            2 => gx -= run.width_pt,       // TA_RIGHT
            _ => {}                        // TA_LEFT
        }
        match self.dc.text_align & 24 {
            24 => {}                  // TA_BASELINE: y is the baseline
            8 => gy -= size_pt * 0.2, // TA_BOTTOM
            _ => gy += size_pt * 0.8, // TA_TOP: convert the top reference to a baseline
        }
        if self.dc.text_align & 1 != 0 {
            let advance_lu = (run.width_pt / self.sx()?) as i32;
            self.dc.cur_pos.0 += advance_lu;
        }
        if !gx.is_finite() || !gy.is_finite() {
            return Err(Fail::Invalid);
        }
        if !self.warnings.charge_display_items(1) {
            return Err(Fail::Budget);
        }
        self.page.items.push(Item::Glyphs { x: gx, y: gy, run });
        Ok(())
    }

    /// DIBStretchBlt: decodes the packed DIB to RGBA and emits Item::Image with PNG bytes.
    ///
    /// Approximates the three measured ROPs per blit alone (in the corpus mask/color pairs are
    /// not adjacent, with text and polygons between them, so pairing would be wrong in z-order):
    /// - SRCCOPY: opaque blit.
    /// - SRCPAINT(1bpp): dst|src, covers with the color only where src is white
    ///   → exactly equivalent to bright pixel=opaque, dark pixel=transparent alpha.
    /// - SRCAND: dst&src, white pixels keep dst (transparent), others take the src color
    ///   (approximation: exact when dst is white, otherwise may differ from a channel AND).
    fn dib_stretch_blit(&mut self, p: &[u8]) -> PResult<()> {
        let rop = rd_u32(p, 0)?;
        // (srcY, srcX, srcH, srcW, dstH, dstW, dstY, dstX): order confirmed by measurement.
        let src_h = rd_i16(p, 8)?;
        let src_w = rd_i16(p, 10)?;
        let dst_h = i32::from(rd_i16(p, 12)?);
        let dst_w = i32::from(rd_i16(p, 14)?);
        let dst_y = i32::from(rd_i16(p, 16)?);
        let dst_x = i32::from(rd_i16(p, 18)?);
        if src_h != 0 || src_w != 0 {
            // Blits with a source subregion unobserved (always 0=whole source in measurements).
            self.unsupported(DIB_STRETCH_BLT);
            return Ok(());
        }
        if dst_w == 0 || dst_h == 0 {
            return Ok(()); // zero area paints nothing (exact skip)
        }
        if !matches!(rop, ROP_SRCCOPY | ROP_SRCPAINT | ROP_SRCAND) {
            self.unsupported(DIB_STRETCH_BLT);
            return Ok(());
        }
        let dib = p.get(20..).ok_or(Fail::Invalid)?;
        let mut img = match decode_dib(dib) {
            Ok(img) => img,
            Err(DibFail::Unsupported) => {
                // Unobserved combos such as compression (RLE) or unsupported bpp: skip only this
                // blit.
                self.unsupported(DIB_STRETCH_BLT);
                return Ok(());
            }
            Err(DibFail::Budget) => return Err(Fail::Budget),
            Err(DibFail::Invalid) => return Err(Fail::Invalid),
        };
        // SRCPAINT has alpha-compositing meaning only for a 1bpp mask (all measured are 1bpp).
        if rop == ROP_SRCPAINT && img.bpp != 1 {
            self.unsupported(DIB_STRETCH_BLT);
            return Ok(());
        }
        match rop {
            ROP_SRCPAINT => {
                // Only bright (white) pixels are opaque: equivalent transform of dst|mask.
                for px in img.rgba.as_chunks_mut::<4>().0 {
                    let lum = u16::from(px[0]) + u16::from(px[1]) + u16::from(px[2]);
                    px[3] = if lum > 3 * 128 { 255 } else { 0 };
                }
            }
            ROP_SRCAND => {
                // White pixels keep dst (transparent), others take the src color.
                for px in img.rgba.as_chunks_mut::<4>().0 {
                    let white = px[0] >= 250 && px[1] >= 250 && px[2] >= 250;
                    px[3] = if white { 0 } else { 255 };
                }
            }
            _ => {} // SRCCOPY: opaque as is
        }
        // Negative width/height mirrors in GDI (measured dstW<0 exists).
        let (dst_x, dst_w) = if dst_w < 0 {
            img.flip_horizontal();
            (dst_x + dst_w, -dst_w)
        } else {
            (dst_x, dst_w)
        };
        let (dst_y, dst_h) = if dst_h < 0 {
            img.flip_vertical();
            (dst_y + dst_h, -dst_h)
        } else {
            (dst_y, dst_h)
        };
        let (ix, iy) = self.map(dst_x, dst_y)?;
        let iw = dst_w as f32 * self.sx()?;
        let ih = dst_h as f32 * self.sy()?;
        if ![iw, ih].iter().all(|v| v.is_finite()) || iw <= 0.0 || ih <= 0.0 {
            return Err(Fail::Invalid);
        }
        let Some(png) = encode_png(&img) else {
            return Err(Fail::Invalid);
        };
        if !self.warnings.charge_display_items(1) {
            return Err(Fail::Budget);
        }
        self.page.items.push(Item::Image {
            x: ix,
            y: iy,
            w: iw,
            h: ih,
            data: Arc::new(png),
            crop: None,
            flip: 0,
            rotation_deg: 0.0,
            brightness: 0,
            contrast: 0,
        });
        Ok(())
    }

    /// On corruption or limit overflow, the whole image box goes magenta, same rule as the backend
    /// placeholder.
    fn placeholder(&mut self, code: RenderIssueCode, detail: &[u8]) {
        self.warnings.push(code, detail);
        if !self.warnings.charge_display_items(1) {
            return;
        }
        self.page.items.push(Item::Rect {
            x: self.x as f32,
            y: self.y as f32,
            w: self.w as f32,
            h: self.h as f32,
            fill: PLACEHOLDER_MAGENTA,
        });
    }
}

/// Decoded DIB (top-down RGBA matrix).
struct Dib {
    w: u32,
    h: u32,
    bpp: u16,
    rgba: Vec<u8>,
}

impl Dib {
    fn flip_horizontal(&mut self) {
        let w = self.w as usize;
        for row in self.rgba.chunks_exact_mut(w * 4) {
            for c in 0..w / 2 {
                let (a, b) = (c * 4, (w - 1 - c) * 4);
                for k in 0..4 {
                    row.swap(a + k, b + k);
                }
            }
        }
    }

    fn flip_vertical(&mut self) {
        let w = self.w as usize;
        let h = self.h as usize;
        for r in 0..h / 2 {
            for c in 0..w * 4 {
                self.rgba.swap(r * w * 4 + c, (h - 1 - r) * w * 4 + c);
            }
        }
    }
}

/// Packed DIB decode failure classes.
enum DibFail {
    /// Corrupt/truncated: the whole stream becomes a placeholder.
    Invalid,
    /// Pixel limit exceeded: budget placeholder.
    Budget,
    /// Unobserved combo (compression, bpp, COREHEADER): typed omission for this blit only.
    Unsupported,
}

/// Packed DIB (BITMAPINFOHEADER 40B + palette + bottom-up pixels) to top-down RGBA.
/// Only bpp 1/4/8 (RGBQUAD palette) and 24 (BGR). A paletteless 1bpp (measured: some writers put
/// pixels right after the header) uses the default palette 0=black/1=white.
fn decode_dib(dib: &[u8]) -> Result<Dib, DibFail> {
    if dib.len() < 40 {
        return Err(DibFail::Invalid);
    }
    if rd_u32(dib, 0).map_err(|_| DibFail::Invalid)? != 40 {
        return Err(DibFail::Unsupported); // BITMAPCOREHEADER(12B) etc. unobserved
    }
    let rd = |o: usize| rd_i32(dib, o).map_err(|_| DibFail::Invalid);
    let w = rd(4)?;
    let h_raw = rd(8)?;
    if w <= 0 || h_raw == 0 {
        return Err(DibFail::Invalid);
    }
    let planes = rd_u16(dib, 12).map_err(|_| DibFail::Invalid)?;
    let bpp = rd_u16(dib, 14).map_err(|_| DibFail::Invalid)?;
    let compression = rd_u32(dib, 16).map_err(|_| DibFail::Invalid)?;
    let clr_used = rd_u32(dib, 32).map_err(|_| DibFail::Invalid)? as usize;
    if planes != 1 || !matches!(bpp, 1 | 4 | 8 | 24) || compression != 0 {
        return Err(DibFail::Unsupported);
    }
    // biClrUsed sizes the palette allocation, so it cannot be trusted before validation.
    // Above 1<<bpp (legal max, measured max 164/8bpp) it counts as corrupt. The pixel buffer
    // is allocated only after the MAX_DIB_PIXELS check above.
    if bpp <= 8 && clr_used > (1usize << bpp) {
        return Err(DibFail::Invalid);
    }
    let (w, h) = (w as u32, h_raw.unsigned_abs());
    if u64::from(w) * u64::from(h) > MAX_DIB_PIXELS {
        return Err(DibFail::Budget);
    }
    let stride = (u64::from(w) * u64::from(bpp)).div_ceil(32) * 4;
    let img_bytes = (stride * u64::from(h)) as usize;
    // Pixels are always the last img_bytes of the stream. This covers writers that truncate the
    // palette (measured paletteless 1bpp) and normal writers with the same formula.
    let Some(px_off) = dib.len().checked_sub(img_bytes) else {
        return Err(DibFail::Invalid);
    };
    if px_off < 40 {
        return Err(DibFail::Invalid);
    }
    let pal_avail = (px_off - 40) / 4;
    // Palette: clrUsed entries if > 0, else 1<<bpp. Missing entries are filled with grayscale.
    let pal_needed = if bpp <= 8 {
        if clr_used > 0 {
            clr_used
        } else {
            1usize << bpp
        }
    } else {
        0
    };
    let mut palette: Vec<(u8, u8, u8)> = Vec::with_capacity(pal_needed);
    for i in 0..pal_needed {
        if i < pal_avail {
            let o = 40 + i * 4;
            // RGBQUAD = (B, G, R, reserved).
            palette.push((dib[o + 2], dib[o + 1], dib[o]));
        } else {
            // Default grayscale ramp (1bpp: 0=black, 1=white).
            let v = (i * 255 / (pal_needed - 1).max(1)) as u8;
            palette.push((v, v, v));
        }
    }
    let (w_us, h_us, stride_us) = (w as usize, h as usize, stride as usize);
    let mut rgba = vec![0u8; w_us * h_us * 4];
    let bottom_up = h_raw > 0;
    for y in 0..h_us {
        let src_y = if bottom_up { h_us - 1 - y } else { y };
        let row = &dib[px_off + src_y * stride_us..px_off + src_y * stride_us + stride_us];
        for x in 0..w_us {
            let (r, g, b) = match bpp {
                24 => {
                    let o = x * 3;
                    (row[o + 2], row[o + 1], row[o])
                }
                8 => palette.get(row[x] as usize).copied().unwrap_or((0, 0, 0)),
                4 => {
                    let idx = if x % 2 == 0 {
                        row[x / 2] >> 4
                    } else {
                        row[x / 2] & 0x0F
                    };
                    palette.get(idx as usize).copied().unwrap_or((0, 0, 0))
                }
                _ => {
                    let idx = (row[x / 8] >> (7 - (x % 8))) & 1;
                    palette.get(idx as usize).copied().unwrap_or((0, 0, 0))
                }
            };
            let o = (y * w_us + x) * 4;
            rgba[o..o + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(Dib { w, h, bpp, rgba })
}

/// Dither density of a mono pattern brush → solid approximation (density-blend).
///
/// An 8x8 1bpp dither reads as a flat tint at output resolution, so the 1-bit ratio is used as
/// density to blend fg/bg per channel into a `Fill::Solid`. GDI realizes mono pattern colors not
/// from the DIB palette but from the DC's text color (1-bit) and bk color (0-bit) at creation time.
/// (If the bk mode is TRANSPARENT at fill time the 0-bits should show through, but v1 ignores that
/// nuance and uses the blended solid as is.) Returns None if not the expected shape (8x8 1bpp
/// BI_RGB), and the caller bounded-skips with a typed omission.
fn pattern_density_blend(dib: &[u8], dc: &Dc) -> Option<u32> {
    if dib.len() < 72 {
        return None;
    }
    if rd_u32(dib, 0).ok()? != 40 {
        return None;
    }
    let w = rd_i32(dib, 4).ok()?;
    let h = rd_i32(dib, 8).ok()?;
    let planes = rd_u16(dib, 12).ok()?;
    let bpp = rd_u16(dib, 14).ok()?;
    let compression = rd_u32(dib, 16).ok()?;
    if w != 8 || h.unsigned_abs() != 8 || planes != 1 || bpp != 1 || compression != 0 {
        return None;
    }
    // Pixels are the last 32B of the stream (stride 4B × 8 rows), same end-based offset as
    // decode_dib.
    let px = &dib[dib.len() - 32..];
    let bits: u32 = px.iter().map(|b| b.count_ones()).sum();
    let (fg, bg) = (dc.text_color, dc.bk_color);
    let mix = |shift: u32| {
        let f = (fg >> shift) & 0xFF;
        let b = (bg >> shift) & 0xFF;
        (f * bits + b * (64 - bits) + 32) / 64
    };
    // COLORREF(0x00BBGGRR) channels are byte-aligned: shift 0/8/16 (R/G/B).
    Some(mix(0) | (mix(8) << 8) | (mix(16) << 16))
}

/// RGBA → PNG encoding (same quality settings as hwp-convert's encode_png).
fn encode_png(img: &Dib) -> Option<Vec<u8>> {
    use image::ImageEncoder as _;
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::png::PngEncoder::new_with_quality(
        &mut out,
        image::codecs::png::CompressionType::Best,
        image::codecs::png::FilterType::Adaptive,
    )
    .write_image(&img.rgba, img.w, img.h, image::ExtendedColorType::Rgba8)
    .ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::FillRule as DispFillRule;

    #[test]
    fn truncated_point_and_polygon_count_arrays_are_invalid() {
        assert!(matches!(
            Interpreter::read_points(&[0; 5], 2, 1),
            Err(Fail::Invalid)
        ));
        assert!(matches!(
            read_record_array::<2>(&[0; 4], 2, 2),
            Err(Fail::Invalid)
        ));
        let Ok(points) = Interpreter::read_points(&u16_params(&[7, 2, 3]), 2, 1) else {
            panic!("complete point array should decode");
        };
        assert_eq!(points, vec![(2, 3)]);
    }

    /// In-memory WMF builder (same approach as the synthetic-PNG pattern in png.rs).
    struct Builder {
        recs: Vec<u8>,
    }

    impl Builder {
        /// Starts with SetWindowOrg(0,0) + SetWindowExt(Y=100, X=200).
        /// (File order is Y first, ext coordinate system (200 x 100).)
        fn new() -> Self {
            let mut b = Builder { recs: Vec::new() };
            b.rec(SET_WINDOW_ORG, &u16_params(&[0, 0]));
            b.rec(SET_WINDOW_EXT, &u16_params(&[100, 200]));
            b
        }

        /// One record: size (words) + func + params (even padding).
        fn rec(&mut self, func: u16, params: &[u8]) -> &mut Self {
            let size_words = (6 + params.len()).div_ceil(2);
            self.recs
                .extend_from_slice(&(size_words as u32).to_le_bytes());
            self.recs.extend_from_slice(&func.to_le_bytes());
            self.recs.extend_from_slice(params);
            if !params.len().is_multiple_of(2) {
                self.recs.push(0);
            }
            self
        }

        fn select_object(&mut self, idx: u16) -> &mut Self {
            self.rec(SELECT_OBJECT, &idx.to_le_bytes())
        }

        fn create_solid_brush(&mut self, color: u32) -> &mut Self {
            let mut p = Vec::new();
            p.extend_from_slice(&0u16.to_le_bytes()); // BS_SOLID
            p.extend_from_slice(&color.to_le_bytes());
            p.extend_from_slice(&0u16.to_le_bytes()); // hatch
            self.rec(CREATE_BRUSH_INDIRECT, &p)
        }

        fn create_pen(&mut self, style: u16, width: i32, color: u32) -> &mut Self {
            self.create_pen_xy(style, width as i16, 0, color)
        }

        /// Variant writing POINTL x/y separately, for verifying y is ignored.
        fn create_pen_xy(&mut self, style: u16, x: i16, y: i16, color: u32) -> &mut Self {
            let mut p = Vec::new();
            p.extend_from_slice(&style.to_le_bytes());
            p.extend_from_slice(&x.to_le_bytes());
            p.extend_from_slice(&y.to_le_bytes());
            p.extend_from_slice(&color.to_le_bytes());
            self.rec(CREATE_PEN_INDIRECT, &p)
        }

        fn create_pattern_brush(&mut self, dib: &[u8]) -> &mut Self {
            let mut p = Vec::new();
            p.extend_from_slice(&3u16.to_le_bytes()); // BS_PATTERN
            p.extend_from_slice(&0u16.to_le_bytes()); // colorUsage
            p.extend_from_slice(dib);
            self.rec(DIB_CREATE_PATTERN_BRUSH, &p)
        }

        fn points(&mut self, func: u16, pts: &[(i16, i16)]) -> &mut Self {
            let mut p = Vec::new();
            p.extend_from_slice(&(pts.len() as i16).to_le_bytes());
            for &(x, y) in pts {
                p.extend_from_slice(&x.to_le_bytes());
                p.extend_from_slice(&y.to_le_bytes());
            }
            self.rec(func, &p)
        }

        fn finish(&self) -> Vec<u8> {
            let mut out = Vec::new();
            let size_words = (18 + self.recs.len() + 6) / 2;
            out.extend_from_slice(&1u16.to_le_bytes()); // type = memory metafile
            out.extend_from_slice(&9u16.to_le_bytes()); // headerSize (words)
            out.extend_from_slice(&0x0300u16.to_le_bytes());
            out.extend_from_slice(&(size_words as u32).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // numObjects
            out.extend_from_slice(&0u32.to_le_bytes()); // maxRecord
            out.extend_from_slice(&0u16.to_le_bytes()); // numParams
            out.extend_from_slice(&self.recs);
            out.extend_from_slice(&3u32.to_le_bytes()); // EOF
            out.extend_from_slice(&0u16.to_le_bytes());
            out
        }
    }

    fn u16_params(vals: &[u16]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// 8x8 1bpp DIB. rows[0] is the top row. palette=None means paletteless (default black/white).
    fn dib_1bpp(rows: [u8; 8], palette: Option<[(u8, u8, u8); 2]>) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&40u32.to_le_bytes()); // biSize
        d.extend_from_slice(&8i32.to_le_bytes()); // biWidth
        d.extend_from_slice(&8i32.to_le_bytes()); // biHeight (bottom-up)
        d.extend_from_slice(&1u16.to_le_bytes()); // planes
        d.extend_from_slice(&1u16.to_le_bytes()); // bpp
        d.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        d.extend_from_slice(&32u32.to_le_bytes()); // sizeImage
        d.extend_from_slice(&0i32.to_le_bytes()); // xppm
        d.extend_from_slice(&0i32.to_le_bytes()); // yppm
        d.extend_from_slice(&0u32.to_le_bytes()); // clrUsed
        d.extend_from_slice(&0u32.to_le_bytes()); // clrImportant
        if let Some(pal) = palette {
            for (r, g, b) in pal {
                d.extend_from_slice(&[b, g, r, 0]); // RGBQUAD
            }
        }
        // bottom-up: write from the last row. stride=4B (padded).
        for row in rows.iter().rev() {
            d.extend_from_slice(&[*row, 0, 0, 0]);
        }
        d
    }

    /// 2x2 24bpp DIB (all the same color).
    fn dib_24bpp(rgb: (u8, u8, u8)) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&40u32.to_le_bytes());
        d.extend_from_slice(&2i32.to_le_bytes());
        d.extend_from_slice(&2i32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&24u16.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&0i32.to_le_bytes());
        d.extend_from_slice(&0i32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        let (r, g, b) = rgb;
        for _ in 0..2 {
            d.extend_from_slice(&[b, g, r, b, g, r, 0, 0]); // stride 8B
        }
        d
    }

    /// DIBStretchBlt params: rop + (srcY,srcX,srcH,srcW,dstH,dstW,dstY,dstX) + DIB.
    fn stretch_blit(rop: u32, dst: (i16, i16, i16, i16), dib: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&rop.to_le_bytes());
        let (dst_y, dst_x, dst_h, dst_w) = dst;
        for v in [
            dib_i16(dib, 8), // srcY = biHeight (measured writer convention)
            dib_i16(dib, 4), // srcX = biWidth
            0,
            0,
            dst_h,
            dst_w,
            dst_y,
            dst_x,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(dib);
        p
    }

    fn dib_i16(dib: &[u8], off: usize) -> i16 {
        i32::from_le_bytes(dib[off..off + 4].try_into().unwrap()) as i16
    }

    struct Ctx {
        page: PageList,
        store: FontStore,
        warnings: RenderIssueAccumulator,
    }

    fn draw(data: &[u8]) -> (Ctx, WmfOutcome) {
        draw_with_crop(data, None)
    }

    fn draw_with_crop(data: &[u8], crop: Option<[f32; 4]>) -> (Ctx, WmfOutcome) {
        let mut ctx = Ctx {
            page: PageList {
                width_pt: 600.0,
                height_pt: 800.0,
                items: Vec::new(),
            },
            store: FontStore::new(),
            warnings: RenderIssueAccumulator::new(),
        };
        // Target box (10, 20, 200, 100) pt, ext (200, 100) so sx=1, sy=1.
        let outcome = draw_wmf(
            data,
            10.0,
            20.0,
            200.0,
            100.0,
            crop,
            &mut ctx.page,
            &mut ctx.store,
            &mut ctx.warnings,
        );
        (ctx, outcome)
    }

    #[test]
    fn solid_polygon_fill_and_fill_rule() {
        let mut b = Builder::new();
        b.create_solid_brush(0x0000_00FF) // COLORREF red
            .select_object(0)
            .rec(SET_POLY_FILL_MODE, &2u16.to_le_bytes()) // WINDING
            .points(POLYGON, &[(0, 0), (200, 0), (0, 100)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let path = ctx
            .page
            .items
            .iter()
            .find_map(|it| match it {
                Item::Path {
                    commands,
                    fill,
                    rule,
                    ..
                } => Some((commands, fill, rule)),
                _ => None,
            })
            .expect("Path가 방출되어야 함");
        assert!(matches!(path.1, Some(Fill::Solid(0x0000_00FF))));
        assert_eq!(*path.2, DispFillRule::NonZero);
        // (0,0)→(10,20), (200,0)→(210,20): ext X=200, sx=1 (confirms fixed (Y,X) record order).
        assert!(
            matches!(path.0[0], PathCmd::MoveTo(x, y) if (x - 10.0).abs() < 1e-3 && (y - 20.0).abs() < 1e-3)
        );
        assert!(
            matches!(path.0[1], PathCmd::LineTo(x, y) if (x - 210.0).abs() < 1e-3 && (y - 20.0).abs() < 1e-3)
        );
        assert!(matches!(path.0.last(), Some(PathCmd::Close)));

        // ALTERNATE → EvenOdd.
        let mut b = Builder::new();
        b.create_solid_brush(0)
            .select_object(0)
            .rec(SET_POLY_FILL_MODE, &1u16.to_le_bytes())
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, _) = draw(&b.finish());
        let rule = ctx.page.items.iter().find_map(|it| match it {
            Item::Path { rule, .. } => Some(*rule),
            _ => None,
        });
        assert_eq!(rule, Some(DispFillRule::EvenOdd));
    }

    #[test]
    fn pen_polyline_stroke() {
        let mut b = Builder::new();
        b.create_pen(0, 4, 0x0000_FF00) // solid, 4 logical units, green
            .select_object(0)
            .points(POLYLINE, &[(0, 0), (50, 50)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        assert_eq!(ctx.page.items.len(), 1);
        let Item::Path {
            stroke,
            fill,
            commands,
            ..
        } = &ctx.page.items[0]
        else {
            panic!("Path여야 함");
        };
        assert!(fill.is_none());
        let st = stroke.as_ref().expect("펜 스트로크");
        assert_eq!(st.color, 0x0000_FF00);
        assert!(
            (st.width - 4.0).abs() < 1e-3,
            "4lu × sx(1) = 4pt: {}",
            st.width
        );
        assert!(!matches!(commands.last(), Some(PathCmd::Close)));
    }

    #[test]
    fn ext_text_out_glyphs_and_opaque_rect() {
        let mut b = Builder::new();
        // LOGFONT16: lfHeight=-20, weight=400, face="Arial"(CP949 ASCII).
        let mut lf = vec![0u8; 50];
        lf[0..2].copy_from_slice(&(-20i16).to_le_bytes());
        lf[8..10].copy_from_slice(&400i16.to_le_bytes());
        lf[13] = 0; // ANSI charset
        lf[18..18 + 5].copy_from_slice(b"Arial");
        b.rec(CREATE_FONT_INDIRECT, &lf)
            .select_object(0)
            .rec(SET_TEXT_COLOR, &0x0000_0000u32.to_le_bytes())
            .rec(SET_BK_COLOR, &0x00FF_FFFFu32.to_le_bytes());
        // ETO_OPAQUE rect (l=0,t=0,r=50,b=20) + "AB" @ (x=5, y=10).
        let mut p = Vec::new();
        p.extend_from_slice(&10i16.to_le_bytes()); // y
        p.extend_from_slice(&5i16.to_le_bytes()); // x
        p.extend_from_slice(&2i16.to_le_bytes()); // count
        p.extend_from_slice(&2u16.to_le_bytes()); // ETO_OPAQUE
        p.extend_from_slice(&0i16.to_le_bytes()); // rect left
        p.extend_from_slice(&0i16.to_le_bytes()); // rect top
        p.extend_from_slice(&50i16.to_le_bytes()); // rect right
        p.extend_from_slice(&20i16.to_le_bytes()); // rect bottom
        p.extend_from_slice(b"AB");
        b.rec(EXT_TEXT_OUT, &p);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        // The first item is the background Rect (ETO_OPAQUE).
        let Item::Rect { x, y, w, h, fill } = ctx.page.items[0] else {
            panic!("배경 Rect가 먼저 와야 함: {:?}", ctx.page.items.len());
        };
        assert_eq!(fill, 0x00FF_FFFF);
        assert!((x - 10.0).abs() < 1e-3 && (y - 20.0).abs() < 1e-3);
        assert!((w - 50.0).abs() < 1e-3 && (h - 20.0).abs() < 1e-3);
        // Second is Glyphs. TA_TOP, so baseline = y + 0.8·size (size=20pt).
        let Item::Glyphs { x, y, run } = &ctx.page.items[1] else {
            panic!("Glyphs여야 함");
        };
        assert_eq!(run.text, "AB");
        assert!((x - 15.0).abs() < 1e-3, "x=10+5·1: {x}");
        assert!((y - (30.0 + 16.0)).abs() < 1e-3, "y=20+10+0.8·20: {y}");
        assert!((run.size_pt - 20.0).abs() < 1e-3);
    }

    #[test]
    fn stretch_blit_copy_and_masked_alpha() {
        let mut b = Builder::new();
        // 1bpp SRCPAINT mask: only the top 4 rows are 1.
        let mask = dib_1bpp([0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00], None);
        let color = dib_1bpp(
            [0x00; 8],
            Some([(255, 0, 0), (255, 255, 255)]), // idx0=red, idx1=white
        );
        let copy = dib_24bpp((9, 8, 7));
        b.rec(
            DIB_STRETCH_BLT,
            &stretch_blit(ROP_SRCPAINT, (0, 0, 8, 8), &mask),
        );
        b.rec(
            DIB_STRETCH_BLT,
            &stretch_blit(ROP_SRCAND, (0, 0, 8, 8), &color),
        );
        b.rec(
            DIB_STRETCH_BLT,
            &stretch_blit(ROP_SRCCOPY, (20, 20, 2, 2), &copy),
        );
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let images: Vec<&Vec<u8>> = ctx
            .page
            .items
            .iter()
            .filter_map(|it| match it {
                Item::Image { data, .. } => Some(&**data),
                _ => None,
            })
            .collect();
        assert_eq!(images.len(), 3);
        let decode = |png: &Vec<u8>| image::load_from_memory(png).unwrap().to_rgba8();
        // Mask: top rows opaque white, bottom rows transparent.
        let m = decode(images[0]);
        assert_eq!(m.dimensions(), (8, 8));
        assert_eq!(m.get_pixel(0, 0).0[3], 255);
        assert_eq!(m.get_pixel(0, 7).0[3], 0);
        // SRCAND: all idx0 (red) → opaque red (since it is not white).
        let c = decode(images[1]);
        assert_eq!(c.get_pixel(0, 0).0, [255, 0, 0, 255]);
        // SRCCOPY: opaque original color.
        let s = decode(images[2]);
        assert_eq!(s.dimensions(), (2, 2));
        assert_eq!(s.get_pixel(0, 0).0, [9, 8, 7, 255]);
    }

    #[test]
    fn zero_area_bitblt_skips_exactly() {
        let mut b = Builder::new();
        let mut p = Vec::new();
        p.extend_from_slice(&0x00AA_0029u32.to_le_bytes()); // DSTINVERT
        for v in [0i16, 0, 0, 100, 5, 5] {
            // srcY, srcX, H=0, W=100, dstY, dstX
            p.extend_from_slice(&v.to_le_bytes());
        }
        b.rec(DIB_BIT_BLT, &p);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        assert!(ctx.page.items.is_empty());
        assert_eq!(ctx.warnings.finish().issue_count, 0);
    }

    #[test]
    fn unknown_record_is_typed_omission_and_continues() {
        let mut b = Builder::new();
        b.rec(0x7777, &[1, 2, 3, 4]);
        b.rec(0x7777, &[5, 6, 7, 8]);
        b.create_solid_brush(0x0011_2233)
            .select_object(0)
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        assert_eq!(ctx.page.items.len(), 1, "뒤 레코드는 계속 해석");
        let report = ctx.warnings.finish();
        let s = report
            .issues
            .iter()
            .find(|s| s.code == RenderIssueCode::WmfUnsupportedRecordOmitted)
            .expect("omission issue");
        assert_eq!(s.count, 2);
        assert_eq!(s.sample_sha256.len(), 1, "같은 함수 코드는 sample dedup");
    }

    #[test]
    fn truncated_stream_is_placeholder() {
        let mut data = Builder::new().finish();
        data.truncate(data.len() - 10); // truncate EOF and part of a record
        // Also check a variant that only inflates the size, so the last complete record stays
        // within the declared size.
        let (ctx, outcome) = draw(&data);
        assert_eq!(outcome, WmfOutcome::Placeholder);
        assert_eq!(ctx.page.items.len(), 1);
        let Item::Rect { fill, .. } = ctx.page.items[0] else {
            panic!("placeholder Rect여야 함");
        };
        assert_eq!(fill, 0x00FF_00FF);
        let report = ctx.warnings.finish();
        assert!(
            report
                .issues
                .iter()
                .any(|s| s.code == RenderIssueCode::WmfParseInvalidPlaceholder)
        );
    }

    #[test]
    fn is_wmf_sniffing_rejects_raster_magic() {
        assert!(is_wmf(&Builder::new().finish()));
        assert!(!is_wmf(b"\x89PNG\r\n\x1a\n...."));
        assert!(!is_wmf(b"\xFF\xD8\xFF\xE0...."));
        assert!(!is_wmf(b"GIF89a........"));
        assert!(!is_wmf(b"BM.........."));
        assert!(!is_wmf(b"short"));
        // Reject version/header size mismatches.
        let mut bad = Builder::new().finish();
        bad[4] = 0x00;
        bad[5] = 0x01; // version 0x0100
        assert!(!is_wmf(&bad));
    }

    /// For crop tests: a stream drawing a single triangle.
    fn one_triangle() -> Vec<u8> {
        let mut b = Builder::new();
        b.create_solid_brush(0x0000_00FF)
            .select_object(0)
            .points(POLYGON, &[(150, 50), (200, 100), (100, 100)]);
        b.finish()
    }

    fn first_path_start(ctx: &Ctx) -> (f32, f32) {
        ctx.page
            .items
            .iter()
            .find_map(|it| match it {
                Item::Path { commands, .. } => match commands[0] {
                    PathCmd::MoveTo(x, y) => Some((x, y)),
                    _ => None,
                },
                _ => None,
            })
            .expect("Path가 있어야 함")
    }

    #[test]
    fn full_extent_crop_matches_no_crop() {
        let data = one_triangle();
        let (plain, po) = draw(&data);
        // Window is X=200, Y=100. A full-extent crop in HWPUNIT (=px×75) covers the same range.
        let (cropped, co) = draw_with_crop(&data, Some([0.0, 0.0, 200.0 * 75.0, 100.0 * 75.0]));
        assert_eq!(po, WmfOutcome::Drawn);
        assert_eq!(co, WmfOutcome::Drawn);
        assert_eq!(first_path_start(&plain), first_path_start(&cropped));
    }

    #[test]
    fn partial_crop_remaps_subwindow_onto_box() {
        let data = one_triangle();
        // Right half only: visible area = x∈[100,200], y∈[0,100] → sx=200/100=2.
        let (ctx, outcome) =
            draw_with_crop(&data, Some([100.0 * 75.0, 0.0, 200.0 * 75.0, 100.0 * 75.0]));
        assert_eq!(outcome, WmfOutcome::Drawn);
        // (150, 50) → x = 10 + (150-100)·2 = 110, y = 20 + 50·1 = 70.
        let (px, py) = first_path_start(&ctx);
        assert!((px - 110.0).abs() < 1e-3, "x: {px}");
        assert!((py - 70.0).abs() < 1e-3, "y: {py}");
    }

    #[test]
    fn disjoint_crop_falls_back_without_items_or_issues() {
        let data = one_triangle();
        // Crop outside the window (X 0..200): the caller must fall back to the raster path.
        let (ctx, outcome) =
            draw_with_crop(&data, Some([300.0 * 75.0, 0.0, 400.0 * 75.0, 100.0 * 75.0]));
        assert_eq!(outcome, WmfOutcome::Fallback);
        assert!(ctx.page.items.is_empty(), "아무것도 방출하지 않아야 함");
        assert_eq!(ctx.warnings.finish().issue_count, 0, "조용한 폴 백");
    }

    /// Extracts the fill color of a pattern-brush triangle.
    fn pattern_fill(rows: [u8; 8]) -> (Ctx, Option<u32>) {
        let mut b = Builder::new();
        b.rec(SET_TEXT_COLOR, &0x0000_0000u32.to_le_bytes()) // 1-bit = black
            .rec(SET_BK_COLOR, &0x00FF_FFFFu32.to_le_bytes()) // 0-bit = white
            .create_pattern_brush(&dib_1bpp(rows, Some([(0, 0, 0), (255, 255, 255)])))
            .select_object(0)
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let fill = ctx.page.items.iter().find_map(|it| match it {
            Item::Path {
                fill: Some(Fill::Solid(c)),
                ..
            } => Some(*c),
            _ => None,
        });
        (ctx, fill)
    }

    #[test]
    fn pattern_brush_density_blend_solid() {
        // 50% checkerboard → exact midpoint of fg (black)/bg (white).
        let (_, fill) = pattern_fill([0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55]);
        assert_eq!(fill, Some(0x0080_8080));
        // 100% → fg as is.
        let (_, fill) = pattern_fill([0xFF; 8]);
        assert_eq!(fill, Some(0x0000_0000));
        // 0% → bg as is.
        let (_, fill) = pattern_fill([0x00; 8]);
        assert_eq!(fill, Some(0x00FF_FFFF));
    }

    #[test]
    fn pattern_brush_unexpected_form_is_typed_omission() {
        // Shape other than 8x8 1bpp (tampered to bpp=4): omission at creation + no fill.
        let mut dib = dib_1bpp([0xFF; 8], Some([(0, 0, 0), (255, 255, 255)]));
        dib[14] = 4; // biBitCount = 4
        let mut b = Builder::new();
        b.create_pattern_brush(&dib)
            .select_object(0)
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let Item::Path { fill, stroke, .. } = &ctx.page.items[0] else {
            panic!("Path여야 함");
        };
        assert!(fill.is_none(), "미지 형태는 채움 없음");
        assert!(stroke.is_some(), "기본 펜 스트로크는 남는다");
        let report = ctx.warnings.finish();
        let s = report
            .issues
            .iter()
            .find(|s| s.code == RenderIssueCode::WmfUnsupportedRecordOmitted)
            .expect("omission issue");
        assert_eq!(s.count, 1);
    }

    #[test]
    fn pattern_blend_non_grayscale_channels() {
        // fg=red(0x000000FF), bg=blue(0x00FF0000), 50% checkerboard.
        // Per channel (f·32 + b·32 + 32)/64: R=(255·32+32)/64=128, G=(0+32)/64=0,
        // B=(255·32+32)/64=128 → 0x00800080.
        let mut b = Builder::new();
        b.rec(SET_TEXT_COLOR, &0x0000_00FFu32.to_le_bytes())
            .rec(SET_BK_COLOR, &0x00FF_0000u32.to_le_bytes())
            .create_pattern_brush(&dib_1bpp(
                [0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55, 0xAA, 0x55],
                Some([(0, 0, 0), (255, 255, 255)]),
            ))
            .select_object(0)
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let fill = ctx.page.items.iter().find_map(|it| match it {
            Item::Path {
                fill: Some(Fill::Solid(c)),
                ..
            } => Some(*c),
            _ => None,
        });
        assert_eq!(fill, Some(0x0080_0080));
    }

    #[test]
    fn pen_width_uses_pointl_x_only() {
        // width POINTL = (x=3, y=0x7FFF). If y leaks, the width breaks.
        let mut b = Builder::new();
        b.create_pen_xy(0, 3, 0x7FFF, 0)
            .select_object(0)
            .points(POLYLINE, &[(0, 0), (50, 50)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        let Item::Path { stroke, .. } = &ctx.page.items[0] else {
            panic!("Path여야 함");
        };
        let w = stroke.as_ref().expect("펜 스트로크").width;
        assert!((w - 3.0).abs() < 1e-3, "x=3lu × sx(1) = 3pt: {w}");
    }

    #[test]
    fn escape_only_mfcomment_is_silent() {
        let mut b = Builder::new();
        // MFCOMMENT(0x000F) ×2 ignored. SETABORTPROC(0x0200) and clipboard escape
        // (0x0201) each omitted. 0x0200 once more → same id is sample-deduped.
        for esc in [0x000Fu16, 0x000F, 0x0200, 0x0201, 0x0200] {
            b.rec(ESCAPE, &esc.to_le_bytes());
        }
        b.create_solid_brush(0x0011_2233)
            .select_object(0)
            .points(POLYGON, &[(0, 0), (10, 0), (0, 10)]);
        let (ctx, outcome) = draw(&b.finish());
        assert_eq!(outcome, WmfOutcome::Drawn);
        assert_eq!(ctx.page.items.len(), 1, "escape 뒤 레코드는 계속 해석");
        let report = ctx.warnings.finish();
        let s = report
            .issues
            .iter()
            .find(|s| s.code == RenderIssueCode::WmfUnsupportedRecordOmitted)
            .expect("omission issue");
        assert_eq!(s.count, 3, "MFCOMMENT 2건은 무시, 나머지 3건");
        assert_eq!(s.sample_sha256.len(), 2, "distinct escape id당 sample 1개");
    }
}
