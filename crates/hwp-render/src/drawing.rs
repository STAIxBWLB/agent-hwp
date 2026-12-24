//! One authored drawing object outside its document: whether its text fits, and its picture (#879).

use hwp_model::{Control, Document, HwpUnit, PageDef, Paragraph, Section, SectionDef, ShapeGeom};

use crate::{
    ChartFonts, FontStore,
    display::{Item, PageList, PathCmd},
    issues::RenderIssueAccumulator,
};

/// The indices of the control's paragraph lists whose text leaves its box, below or at a side.
///
/// `document` supplies the styles and fonts; `control` must describe its shapes in `gso_shapes`.
pub fn drawing_text_overflow(
    document: &Document,
    control: &Control,
    scope: &mut ChartFonts<'_>,
) -> Result<Vec<usize>, String> {
    let mut shell = shell(document, control.clone(), 0, 0);
    scope.start_visual();
    lay_out_text(&mut shell, scope)?;
    let Some(Control::Generic(object)) = shell.sections[0].paragraphs[0].controls.get(1) else {
        return Err("drawing text needs a drawing object".into());
    };
    let fonts = scope.store(&shell).map_err(about_shapes)?;
    let mut issues = RenderIssueAccumulator::new();
    let widths = crate::lineseg::shape_text_widths(object);
    let owners = object.text_owners();
    Ok(object
        .paragraph_lists
        .iter()
        .zip(owners.into_iter().zip(widths))
        .enumerate()
        .filter(|(_, (list, (owner, width)))| {
            let bottom = list
                .paragraphs
                .iter()
                .flat_map(|p| &p.line_segs)
                .map(|line| i64::from(line.v_pos) + i64::from(line.line_height))
                .max()
                .unwrap_or(0);
            let too_tall = owner.is_some_and(|owner| {
                let shape = &object.gso_shapes[owner];
                let [_, _, top, below] = shape.text_margins.unwrap_or_default();
                bottom > i64::from(shape.h) - i64::from(top) - i64::from(below)
            });
            too_tall
                || width.is_some_and(|width| {
                    list.paragraphs.iter().any(|paragraph| {
                        crate::layout::text_leaves_list_sideways(
                            fonts,
                            &shell,
                            paragraph,
                            width,
                            &mut issues,
                        )
                    })
                })
        })
        .map(|(index, _)| index)
        .collect())
}

/// HWPUNIT per pixel at 96 dpi, the resolution of a drawing's picture.
const PIXEL: i32 = 75;

/// The area a drawing's picture covers: the object's box and everything its borders and
/// arrowheads paint outside it. All lengths are HWPUNIT, and the picture is drawn at 96 dpi, so
/// placing it at `width` by `height` shows the object at its true size (#879).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawingFrame {
    /// Distance from the left edge of the picture to the object's box.
    pub left: i32,
    /// Distance from the top edge of the picture to the object's box.
    pub top: i32,
    /// A whole number of pixels.
    pub width: i32,
    /// A whole number of pixels.
    pub height: i32,
}

impl DrawingFrame {
    /// Measures `shapes`, whose coordinates are relative to the `width` by `height` box of the
    /// object. Text is not measured: [`drawing_text_overflow`] reports text that leaves its box.
    pub fn new(shapes: &[ShapeGeom], (width, height): (i32, i32)) -> Self {
        let mut page = PageList {
            width_pt: 0.,
            height_pt: 0.,
            items: Vec::new(),
        };
        crate::shape_draw::draw_ir_shapes(shapes, &mut page, &mut RenderIssueAccumulator::new());
        let mut area = [
            0.,
            0.,
            width.max(1) as f32 / 100.,
            height.max(1) as f32 / 100.,
        ];
        for item in &page.items {
            let Item::Path {
                commands, stroke, ..
            } = item
            else {
                continue;
            };
            let Some(path) = crate::png::outline(commands) else {
                continue;
            };
            // The PNG backend draws a thinner line one pixel wide.
            let border = stroke.as_ref().and_then(|stroke| {
                let stroke = tiny_skia::Stroke {
                    width: stroke.width.max(PIXEL as f32 / 100.),
                    ..Default::default()
                };
                path.stroke(&stroke, 96. / 72.)
            });
            for painted in [Some(&path), border.as_ref()].into_iter().flatten() {
                let b = painted.bounds();
                area = [
                    area[0].min(b.left()),
                    area[1].min(b.top()),
                    area[2].max(b.right()),
                    area[3].max(b.bottom()),
                ];
            }
        }
        let side = |low: f32, high: f32| {
            let before = (f64::from(-low) * 100.).ceil() as i32;
            let length = f64::from(before) + (f64::from(high) * 100.).ceil();
            let pixels = (length / f64::from(PIXEL)).ceil() as i32;
            (before, pixels.min(i32::MAX / PIXEL) * PIXEL)
        };
        let (left, width) = side(area[0], area[2]);
        let (top, height) = side(area[1], area[3]);
        Self {
            left,
            top,
            width,
            height,
        }
    }

    /// The size of the picture in pixels.
    pub fn pixels(&self) -> (u32, u32) {
        (
            self.width.unsigned_abs() / PIXEL.unsigned_abs(),
            self.height.unsigned_abs() / PIXEL.unsigned_abs(),
        )
    }
}

/// Draws the object the way a page does and returns it as a PNG, with the area it covers.
pub fn render_drawing_png(
    document: &Document,
    control: &Control,
    scope: &mut ChartFonts<'_>,
) -> Result<(Vec<u8>, DrawingFrame, Vec<String>), String> {
    let Control::Generic(object) = control else {
        return Err("only a drawing object has a picture".into());
    };
    let mut object = object.clone();
    let size = match (&object.container_box, &mut object.gso_shapes[..]) {
        (Some(group), _) => (group.w, group.h),
        (None, [shape]) => {
            (shape.x, shape.y) = (0, 0);
            (shape.w, shape.h)
        }
        _ => return Err("a drawing picture needs one shape or one group".into()),
    };
    let frame = DrawingFrame::new(&object.gso_shapes, size);
    let (width_px, height_px) = frame.pixels();
    // The most `width_px` and `height_px` hold in document-report-v2.schema.json.
    if width_px.max(height_px) > 4096 {
        return Err("shape picture exceeds image bounds".into());
    }
    if let Some(group) = &mut object.container_box {
        (group.anchored, group.x, group.y) = (false, frame.left, frame.top);
    } else {
        let shape = &mut object.gso_shapes[0];
        (shape.anchored, shape.x, shape.y) = (false, frame.left, frame.top);
    }
    let has_text = !object.paragraph_lists.is_empty();
    let mut shell = shell(
        document,
        Control::Generic(object),
        // One unit short: the backend rounds a page up to whole pixels, and would add one to an
        // exact size.
        frame.width - 1,
        frame.height - 1,
    );
    let mut warnings = Vec::new();
    let mut no_fonts = FontStore::new_isolated();
    let fonts = if has_text {
        scope.start_visual();
        lay_out_text(&mut shell, scope)?;
        warnings = scope
            .resolution_warnings(document)
            .map_err(about_shapes)?
            .into_iter()
            .map(about_shapes)
            .collect();
        scope.store(document).map_err(about_shapes)?
    } else {
        &mut no_fonts
    };
    let mut list =
        crate::layout::layout_document(&shell, fonts, &mut RenderIssueAccumulator::new());
    list.pages.truncate(1);
    if list.pages.iter().flat_map(|page| &page.items).any(
        |item| matches!(item, Item::Glyphs { run, .. } if run.glyphs.iter().any(|g| g.id == 0)),
    ) {
        warnings.push("shape_font_missing_glyph".into());
    }
    let dashes: f64 = list
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .map(dash_count)
        .sum();
    if dashes > MAX_DASHES {
        return Err("shape outline has too many dashes to draw; use a solid border".into());
    }
    let rendered = crate::png::render_png(&list, 96.).map_err(|e| e.to_string())?;
    let picture = rendered.first().ok_or("the drawing has no page")?;
    let png = picture.encode_png().map_err(|e| e.to_string())?;
    Ok((png, frame, warnings))
}

/// The most dashes one picture draws. The rasterizer leaves out, without an error, a single line of
/// over a million by its own `f32` length, which rounding moves away from the exact one; the margin
/// covers that. The limit holds for the whole picture so that a group cannot multiply the work.
const MAX_DASHES: f64 = 900_000.;

/// How many dashes a path takes, counted without expanding them. A curve counts by its control
/// polygon, which is never shorter than the curve.
fn dash_count(item: &Item) -> f64 {
    let Item::Path {
        commands,
        stroke: Some(stroke),
        ..
    } = item
    else {
        return 0.;
    };
    if crate::png::stroke_dash(stroke).is_none() {
        return 0.;
    }
    let (mut start, mut at, mut length) = ((0f32, 0f32), (0f32, 0f32), 0f64);
    let mut line_to = |at: &mut (f32, f32), to: (f32, f32)| {
        length += f64::from(to.0 - at.0).hypot(f64::from(to.1 - at.1));
        *at = to;
    };
    for command in commands {
        match *command {
            PathCmd::MoveTo(x, y) => (start, at) = ((x, y), (x, y)),
            PathCmd::LineTo(x, y) => line_to(&mut at, (x, y)),
            PathCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                for to in [(x1, y1), (x2, y2), (x, y)] {
                    line_to(&mut at, to);
                }
            }
            PathCmd::Close => line_to(&mut at, start),
        }
    }
    let period: f64 = stroke.dash.iter().map(|part| f64::from(*part)).sum();
    length / period * (stroke.dash.len() / 2) as f64
}

/// Font messages are worded for charts; the same resolver serves both.
fn about_shapes(message: String) -> String {
    message.replacen("chart_font", "shape_font", 1)
}

/// A one-page document holding only `control`, with the header of `document`.
fn shell(document: &Document, control: Control, width: i32, height: i32) -> Document {
    let zero = HwpUnit(0);
    let page = PageDef {
        width: HwpUnit(width.max(1)),
        height: HwpUnit(height.max(1)),
        margin_left: zero,
        margin_right: zero,
        margin_top: zero,
        margin_bottom: zero,
        margin_header: zero,
        margin_footer: zero,
        gutter: zero,
        attr: 0,
    };
    let section = Control::SectionDef(SectionDef {
        data: Vec::new(),
        page: Some(page),
        extras: Vec::new(),
        secpr_raw_children: Vec::new(),
        secpr_xmlns: Vec::new(),
        footnote_shape_raw: None,
        endnote_shape_raw: None,
        page_border_fills_raw: Vec::new(),
    });
    let mut paragraph = Paragraph::default();
    for (index, control) in [section, control].into_iter().enumerate() {
        let ctrl_id = control.ctrl_id();
        let mut payload = vec![0; 12];
        payload[..4].copy_from_slice(&ctrl_id);
        payload[..4].reverse();
        paragraph.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: if index == 0 {
                hwp_model::ctrl_char::SECTION_COLUMN_DEF
            } else {
                hwp_model::ctrl_char::OBJECT
            },
            ctrl_id,
            payload,
            ctrl_index: Some(index as u32),
        });
        paragraph.controls.push(control);
    }
    paragraph.char_shape_runs = vec![(0, hwp_model::CharShapeId(0))];
    Document {
        header: document.header.clone(),
        sections: vec![Section {
            paragraphs: vec![paragraph],
            extras: Vec::new(),
        }],
        ..Document::default()
    }
}

/// Breaks the object's text into lines, refusing when no font can measure it.
fn lay_out_text(shell: &mut Document, scope: &mut ChartFonts<'_>) -> Result<(), String> {
    let fonts = scope.store(shell).map_err(about_shapes)?;
    let mut issues = RenderIssueAccumulator::new();
    crate::lineseg::synthesize_linesegs(shell, fonts, &mut issues);
    crate::lineseg::synthesize_drawing_text(shell, fonts, &mut issues);
    scope
        .resolution_warnings(shell)
        .map(drop)
        .map_err(about_shapes)
}
