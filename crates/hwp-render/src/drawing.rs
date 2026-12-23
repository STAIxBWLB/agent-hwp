//! One authored drawing object outside its document: whether its text fits, and its picture (#879).

use hwp_model::{Control, Document, HwpUnit, PageDef, Paragraph, Section, SectionDef, ShapeGeom};

use crate::{ChartFonts, FontStore, display::Item, issues::RenderIssueAccumulator};

/// The indices of the control's paragraph lists whose text is taller than its box.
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
    let owners = object.text_owners();
    Ok(object
        .paragraph_lists
        .iter()
        .zip(owners)
        .enumerate()
        .filter(|(_, (list, owner))| {
            let bottom = list
                .paragraphs
                .iter()
                .flat_map(|p| &p.line_segs)
                .map(|line| i64::from(line.v_pos) + i64::from(line.line_height))
                .max()
                .unwrap_or(0);
            owner.is_some_and(|owner| {
                let shape = &object.gso_shapes[owner];
                let [_, _, top, below] = shape.text_margins.unwrap_or_default();
                bottom > i64::from(shape.h) - i64::from(top) - i64::from(below)
            })
        })
        .map(|(index, _)| index)
        .collect())
}

/// Draws the object the way a page does and returns it as a PNG.
///
/// The picture covers the object's box plus the half of a border that lies outside it, so the
/// raster is slightly larger than the box and is scaled onto it by the caller.
// ponytail: an arrowhead wider than the box is cut at its edge. Measure the display list's
// bounds instead when an authored line has to keep a head that sticks out.
pub fn render_drawing_png(
    document: &Document,
    control: &Control,
    scope: &mut ChartFonts<'_>,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let Control::Generic(object) = control else {
        return Err("only a drawing object has a picture".into());
    };
    let mut object = object.clone();
    let (w, h) = match (&object.container_box, &object.gso_shapes[..]) {
        (Some(group), _) => (group.w, group.h),
        (None, [shape]) => (shape.w, shape.h),
        _ => return Err("a drawing picture needs one shape or one group".into()),
    };
    let [left, top, right, bottom] = object.gso_shapes.iter().fold([0; 4], |pad, shape| {
        let b = painted_box(shape);
        [
            pad[0].max(-b[0]),
            pad[1].max(-b[1]),
            pad[2].max(b[2] - w),
            pad[3].max(b[3] - h),
        ]
    });
    if let Some(group) = &mut object.container_box {
        (group.anchored, group.x, group.y) = (false, left, top);
    } else {
        let shape = &mut object.gso_shapes[0];
        (shape.anchored, shape.x, shape.y) = (false, left, top);
    }
    let has_text = !object.paragraph_lists.is_empty();
    let mut shell = shell(
        document,
        Control::Generic(object),
        w + left + right,
        h + top + bottom,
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
    let page = list.pages.first().ok_or("the drawing has no page")?;
    let pixels = |pt: f32| (pt * 96. / 72.).ceil();
    if pixels(page.width_pt).max(pixels(page.height_pt)) > 8192.
        || pixels(page.width_pt) * pixels(page.height_pt) > 16. * 1024. * 1024.
    {
        return Err("shape picture exceeds image bounds".into());
    }
    let rendered = crate::png::render_png(&list, 96.).map_err(|e| e.to_string())?;
    let picture = rendered.first().ok_or("the drawing has no page")?;
    let png = picture.encode_png().map_err(|e| e.to_string())?;
    Ok((png, warnings))
}

/// Font messages are worded for charts; the same resolver serves both.
fn about_shapes(message: String) -> String {
    message.replacen("chart_font", "shape_font", 1)
}

/// `[left, top, right, bottom]` of the outline and its border, in the object's coordinates.
fn painted_box(shape: &ShapeGeom) -> [i32; 4] {
    let half = if shape.border_width > 0 {
        shape.border_width / 2 + 1
    } else {
        0
    };
    // An arc's points are its centre and axis ends, which are not corners of what it paints.
    let outline = if shape.points.is_empty() || shape.kind == hwp_model::ShapeKind::Arc {
        [0, 0, shape.w, shape.h]
    } else {
        shape
            .points
            .iter()
            .fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |b, &(x, y)| {
                [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
            })
    };
    [
        shape.x + outline[0] - half,
        shape.y + outline[1] - half,
        shape.x + outline[2] + half,
        shape.y + outline[3] + half,
    ]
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
    crate::lineseg::synthesize_linesegs(shell, fonts, &mut RenderIssueAccumulator::new());
    scope
        .resolution_warnings(shell)
        .map(drop)
        .map_err(about_shapes)
}
