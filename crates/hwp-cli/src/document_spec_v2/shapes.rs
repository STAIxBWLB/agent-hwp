//! Native drawing shapes and groups for DocumentSpec v2.1 (#879).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use hwp_model::{
    ContainerBox, Control, GenericControl, GradientSpec, ParagraphList, ShapeGeom, ShapeKind,
};
use serde::{Deserialize, Serialize};

use super::{
    DocumentSpecV2, MAX_VISUAL_TEXT, VisualContent, VisualPlacement, VisualSpec, color_to_bgr,
    compile_error, is_invalid_authoring_character, issue, parse_color,
};
use crate::document_spec::{
    self, BlockCompiler, BlockDefaults, BlockSpec, ComposeError, DocumentSpec, RunSpec,
    SectionSpec, SpecIssue, StyleSpec,
};

/// Hangul 12.30 lays out no label in a group of one shape: the label stays in the file but is
/// not drawn.
const MIN_CHILDREN: usize = 2;
const MAX_CHILDREN: usize = 500;
const MAX_POINTS: usize = 1000;
const MIN_BORDER_MM: f32 = 0.1;
const MAX_BORDER_MM: f32 = 10.0;
const DEFAULT_PADDING_MM: f32 = 1.0;
/// A text margin is stored in 16 bits: 65535 HWPUNIT.
const MAX_PADDING_MM: f32 = 231.19;
/// The least height, in millimetres, that padding must leave for text.
const MIN_TEXT_HEIGHT_MM: f32 = 1.0;
/// The least width, in HWPUNIT, that padding and indent must leave for text: at less than 8 pt the
/// renderer lays text out without the side margins, and text past an indent as wide as the box is
/// drawn outside it.
const MIN_TEXT_WIDTH: i32 = 800;
/// Layout time grows with the lines times the characters, and a break makes a line of nothing.
const MAX_LINE_BREAKS: usize = 1000;
/// In percent. Lines closer than their own height overlap, and then the last line of a label need
/// not be the lowest.
const MIN_LINE_SPACING: i32 = 100;
/// Decimal millimetres do not add up exactly in `f32`.
const EPSILON_MM: f32 = 0.001;
/// The model's "no fill" colour.
const NO_COLOR: u32 = 0xFFFF_FFFF;

/// One drawing shape. Its box is the visual's, or the group child's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeSpec {
    pub kind: ShapeKindSpec,
    /// Points from the top left of the box: the two ends of a line, the corners of a polygon, or
    /// the centre, start and end of an arc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points_mm: Option<Vec<[f32; 2]>>,
    /// Corner rounding of a rectangle: 0 is square, 50 is a semicircle on the short side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius_percent: Option<u8>,
    /// `#RRGGBB` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<ShapeGradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<ShapeBorder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_start: Option<ArrowHead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrow_end: Option<ArrowHead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<ShapeText>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKindSpec {
    Rect,
    Ellipse,
    Line,
    Polygon,
    /// A quarter of an ellipse.
    Arc,
    Chevron,
    PentagonArrow,
    Hexagon,
    Triangle,
    SpeechBubble,
    Ribbon,
}

/// A linear gradient between two colours.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeGradient {
    pub stops: [String; 2],
    pub angle_deg: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeBorder {
    pub style: BorderStyle,
    pub width_mm: f32,
    pub color: String,
}

/// In the order of the model's border style codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BorderStyle {
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
    LongDash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowHead {
    None,
    Arrow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeText {
    /// Paragraphs of text and line breaks, in the document's named styles.
    pub blocks: Vec<BlockSpec>,
    #[serde(default)]
    pub vertical_align: VerticalAlign,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding_mm: Option<f32>,
}

/// In the order of the model's vertical alignment codes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlign {
    Top,
    #[default]
    Center,
    Bottom,
}

/// Shapes that move and scale as one object. Later children paint over earlier ones.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupSpec {
    pub children: Vec<GroupChild>,
}

/// A shape and its box, measured from the top left of the group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupChild {
    pub x_mm: f32,
    pub y_mm: f32,
    pub width_mm: f32,
    pub height_mm: f32,
    pub shape: ShapeSpec,
}

impl ShapeText {
    fn padding(&self) -> f32 {
        self.padding_mm.unwrap_or(DEFAULT_PADDING_MM)
    }
}

/// Checks a shape or group visual; other content is not this module's.
pub(super) fn validate(
    spec: &DocumentSpecV2,
    visual: &VisualSpec,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    if !matches!(
        visual.content,
        VisualContent::Shape(_) | VisualContent::Group(_)
    ) {
        return;
    }
    let path = format!("{path}.content");
    let mut check = Check {
        label: DocumentSpec {
            version: spec.document.version,
            metadata: Default::default(),
            page: Default::default(),
            styles: spec.document.styles.clone(),
            lists: BTreeMap::new(),
            sections: vec![SectionSpec {
                id: Some("shape".into()),
                page: None,
                columns: None,
                header: None,
                footer: None,
                page_number: None,
                blocks: Vec::new(),
            }],
        },
        text_chars: 0,
        line_breaks: 0,
        issues,
    };
    match &visual.content {
        VisualContent::Shape(shape) => {
            check.shape(shape, visual.width_mm, visual.height_mm, &path);
        }
        VisualContent::Group(group) => {
            check.group(group, visual.width_mm, visual.height_mm, &path);
        }
        _ => {}
    }
    if check.text_chars > MAX_VISUAL_TEXT || check.line_breaks > MAX_LINE_BREAKS {
        check.refuse(
            "limit_exceeded",
            path,
            format!(
                "shape text must contain at most {MAX_VISUAL_TEXT} characters and {MAX_LINE_BREAKS} line breaks"
            ),
        );
    }
}

struct Check<'a> {
    /// The document's styles, and the blocks of the label being checked.
    label: DocumentSpec,
    text_chars: usize,
    line_breaks: usize,
    issues: &'a mut Vec<SpecIssue>,
}

impl Check<'_> {
    fn refuse(&mut self, code: &str, path: String, message: impl Into<String>) {
        self.issues.push(issue(code, path, message));
    }

    fn color(&mut self, value: &str, path: String) {
        if parse_color(value).is_none() {
            self.refuse("invalid_color", path, "color must use #RRGGBB");
        }
    }

    fn group(&mut self, group: &GroupSpec, width: f32, height: f32, path: &str) {
        if !(MIN_CHILDREN..=MAX_CHILDREN).contains(&group.children.len()) {
            self.refuse(
                "invalid_group",
                format!("{path}.children"),
                format!(
                    "a group needs {MIN_CHILDREN} to {MAX_CHILDREN} children; use a shape for one"
                ),
            );
            return;
        }
        for (index, child) in group.children.iter().enumerate() {
            let path = format!("{path}.children[{index}]");
            let numbers = [child.x_mm, child.y_mm, child.width_mm, child.height_mm];
            if numbers.iter().any(|n| !n.is_finite())
                || child.x_mm < 0.0
                || child.y_mm < 0.0
                || child.width_mm <= 0.0
                || child.height_mm <= 0.0
                || child.x_mm + child.width_mm > width + EPSILON_MM
                || child.y_mm + child.height_mm > height + EPSILON_MM
            {
                self.refuse(
                    "invalid_group_child",
                    path.clone(),
                    "a child needs a positive size and must lie inside the group",
                );
            }
            self.shape(
                &child.shape,
                child.width_mm,
                child.height_mm,
                &format!("{path}.shape"),
            );
        }
    }

    fn shape(&mut self, shape: &ShapeSpec, width: f32, height: f32, path: &str) {
        use ShapeKindSpec::{Arc, Line, Polygon, Rect};
        // A size that is not positive is refused where it is stated.
        if (width > 0.0 && hwp(width) == 0) || (height > 0.0 && hwp(height) == 0) {
            self.refuse(
                "invalid_shape_size",
                path.to_string(),
                "the shape is smaller than one HWPUNIT (1/7200 inch) and would not be stored",
            );
        }
        let open = matches!(shape.kind, Line | Arc);
        let filled = match shape.fill.as_deref() {
            None | Some("none") => false,
            Some(fill) => {
                self.color(fill, format!("{path}.fill"));
                true
            }
        };
        if filled && open {
            self.refuse(
                "unsupported_shape_field",
                format!("{path}.fill"),
                "a line or arc has no fill",
            );
        }
        if let Some(gradient) = &shape.gradient {
            for (index, stop) in gradient.stops.iter().enumerate() {
                self.color(stop, format!("{path}.gradient.stops[{index}]"));
            }
            // Both formats store whole degrees.
            if !(0.0..=360.0).contains(&gradient.angle_deg) || gradient.angle_deg.fract() != 0.0 {
                self.refuse(
                    "invalid_gradient",
                    format!("{path}.gradient.angle_deg"),
                    "gradient angle must be a whole number of degrees from 0 to 360",
                );
            }
            if filled || open {
                self.refuse(
                    "unsupported_shape_field",
                    format!("{path}.gradient"),
                    "use either fill or gradient, and neither on a line or arc",
                );
            }
        }
        if let Some(border) = &shape.border {
            self.color(&border.color, format!("{path}.border.color"));
            if !(MIN_BORDER_MM..=MAX_BORDER_MM).contains(&border.width_mm) {
                self.refuse(
                    "invalid_border",
                    format!("{path}.border.width_mm"),
                    format!("border width must be {MIN_BORDER_MM} to {MAX_BORDER_MM} mm"),
                );
            }
        } else if open {
            self.refuse(
                "missing_border",
                format!("{path}.border"),
                "a line or arc is drawn by its border",
            );
        }
        if !filled
            && !open
            && shape.gradient.is_none()
            && shape.border.is_none()
            && shape.text.is_none()
        {
            self.refuse(
                "invisible_shape",
                path.to_string(),
                "a shape needs a fill, gradient, border or text",
            );
        }
        if shape
            .corner_radius_percent
            .is_some_and(|radius| shape.kind != Rect || radius > 50)
        {
            self.refuse(
                "invalid_corner_radius",
                format!("{path}.corner_radius_percent"),
                "corner radius is 0 to 50 and only for a rect",
            );
        }
        for (name, arrow) in [
            ("arrow_start", shape.arrow_start),
            ("arrow_end", shape.arrow_end),
        ] {
            if arrow.is_some() && shape.kind != Line {
                self.refuse(
                    "unsupported_shape_field",
                    format!("{path}.{name}"),
                    "only a line has arrowheads",
                );
            }
        }
        let count = shape.points_mm.as_ref().map(Vec::len);
        let (valid, need) = match shape.kind {
            Line => (
                count == Some(2),
                "a line needs its two ends in points_mm".to_string(),
            ),
            Arc => (
                count == Some(3),
                "an arc needs its centre, start and end in points_mm".to_string(),
            ),
            Polygon => (
                count.is_some_and(|n| (3..=MAX_POINTS).contains(&n)),
                format!("a polygon needs 3 to {MAX_POINTS} points in points_mm"),
            ),
            _ => (count.is_none(), "this kind has no points_mm".to_string()),
        };
        if !valid {
            self.refuse("invalid_points", format!("{path}.points_mm"), need);
        } else {
            for (index, &[x, y]) in shape.points_mm.iter().flatten().enumerate() {
                let inside = |v: f32, max: f32| (0.0..=max + EPSILON_MM).contains(&v);
                if !inside(x, width) || !inside(y, height) {
                    self.refuse(
                        "invalid_points",
                        format!("{path}.points_mm[{index}]"),
                        "a point must lie inside the shape's box",
                    );
                }
            }
            // Points that differ in millimetres can meet in HWPUNIT, which leaves nothing to draw.
            let points = shape.points_mm.as_deref().unwrap_or_default();
            let stored: Vec<_> = stored_points(points, hwp(width), hwp(height)).collect();
            let flat = matches!(shape.kind, Arc | Polygon) && on_one_line(&stored);
            let stored: HashSet<_> = stored.into_iter().collect();
            let least = match shape.kind {
                Line => 2,
                Arc | Polygon => 3,
                _ => 0,
            };
            if stored.len() < least {
                self.refuse(
                    "invalid_points",
                    format!("{path}.points_mm"),
                    format!("fewer than {least} points stay apart in HWPUNIT (1/7200 inch)"),
                );
            } else if flat {
                self.refuse(
                    "invalid_points",
                    format!("{path}.points_mm"),
                    "the points lie on one line; draw it as a line",
                );
            }
        }
        if let Some(text) = &shape.text {
            let path = format!("{path}.text");
            if open {
                self.refuse(
                    "unsupported_shape_field",
                    path.clone(),
                    "a line or arc has no text",
                );
            }
            self.text(text, width, height, &path);
        }
    }

    fn text(&mut self, text: &ShapeText, width: f32, height: f32, path: &str) {
        let padding = text.padding();
        if !((0.0..=MAX_PADDING_MM).contains(&padding)
            && height - 2.0 * padding >= MIN_TEXT_HEIGHT_MM
            && hwp(width).saturating_sub(2 * hwp(padding)) >= MIN_TEXT_WIDTH)
        {
            self.refuse(
                "invalid_padding",
                format!("{path}.padding_mm"),
                format!(
                    "padding is 0 to {MAX_PADDING_MM} mm and must leave at least 8 pt (2.83 mm) of width and {MIN_TEXT_HEIGHT_MM} mm of height for text"
                ),
            );
        }
        if text.blocks.is_empty() {
            self.refuse(
                "empty_text",
                format!("{path}.blocks"),
                "shape text needs a paragraph",
            );
            return;
        }
        let mut supported = true;
        for (index, block) in text.blocks.iter().enumerate() {
            let path = format!("{path}.blocks[{index}]");
            let BlockSpec::Paragraph {
                list: None, runs, ..
            } = block
            else {
                supported = false;
                self.refuse(
                    "unsupported_shape_block",
                    path,
                    "shape text holds paragraphs without a list",
                );
                continue;
            };
            for (index, run) in runs.iter().enumerate() {
                match run {
                    RunSpec::Text { text, .. } => {
                        self.text_chars += text.chars().count();
                        if text.chars().any(is_invalid_authoring_character) {
                            self.refuse(
                                "invalid_text",
                                format!("{path}.runs[{index}].text"),
                                "shape text must be XML-safe without CR",
                            );
                        }
                    }
                    RunSpec::LineBreak => self.line_breaks += 1,
                    _ => {
                        supported = false;
                        self.refuse(
                            "unsupported_shape_run",
                            format!("{path}.runs[{index}]"),
                            "shape text holds text and line breaks",
                        );
                    }
                }
            }
            // The renderer leaves out the empty line after a last break.
            let last = runs
                .iter()
                .rposition(|run| !matches!(run, RunSpec::Text { text, .. } if text.is_empty()));
            if let Some(last) = last
                && matches!(runs[last], RunSpec::LineBreak)
            {
                self.refuse(
                    "trailing_line_break",
                    format!("{path}.runs[{last}]"),
                    "a paragraph of shape text cannot end in a line break; use an empty paragraph",
                );
            }
        }
        if !supported {
            return;
        }
        // The document's own rules for paragraphs, runs and style names.
        let sections = &mut self.label.sections;
        sections[0].blocks.clone_from(&text.blocks);
        if let Err(error) = document_spec::validate_blocks_in_width(&self.label, width) {
            for mut found in error.issues() {
                let rest = found
                    .path
                    .strip_prefix("$.sections[0].blocks")
                    .unwrap_or_default();
                found.path = format!("{path}.blocks{rest}");
                self.issues.push(found);
            }
        }
    }
}

/// Builds the drawing object of a shape or group visual. Its text uses the document's styles, so
/// this may add formatting to the document header.
pub(super) fn control(
    document: &mut hwp_model::Document,
    styles: &BTreeMap<String, StyleSpec>,
    visual: &VisualSpec,
    description: &str,
    roots: (&Path, &[PathBuf]),
    path: &str,
) -> Result<Control, ComposeError> {
    let anchored = visual.placement == VisualPlacement::Inline;
    let (w, h) = (hwp(visual.width_mm), hwp(visual.height_mm));
    let mut text = TextCompiler {
        document,
        styles,
        roots,
    };
    let mut object = GenericControl {
        ctrl_id: *b"cont",
        data: Vec::new(),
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
    };
    match &visual.content {
        VisualContent::Shape(shape) => {
            let mut geometry = geometry(shape, [0, 0, w, h]);
            geometry.anchored = anchored;
            geometry.description = Some(description.to_string());
            object.ctrl_id = match geometry.kind {
                ShapeKind::Rect => *b"rect",
                ShapeKind::Ellipse => *b"elli",
                ShapeKind::Line => *b"line",
                ShapeKind::Polygon => *b"poly",
                ShapeKind::Arc => *b"arc ",
                ShapeKind::Curve => *b"curv",
            };
            object.gso_shapes.push(geometry);
            if let Some(content) = &shape.text {
                object.paragraph_lists.push(text.compile(
                    content,
                    visual.width_mm,
                    &format!("{path}.content.text"),
                )?);
            }
        }
        VisualContent::Group(group) => {
            let mut text_boxes = Vec::new();
            let mut text_owners = Vec::new();
            for (index, child) in group.children.iter().enumerate() {
                let geometry = child_geometry(child);
                let bounds = [geometry.x, geometry.y, geometry.w, geometry.h];
                object.gso_shapes.push(geometry);
                if let Some(content) = &child.shape.text {
                    object.paragraph_lists.push(text.compile(
                        content,
                        child.width_mm,
                        &format!("{path}.content.children[{index}].shape.text"),
                    )?);
                    text_boxes.push(Some(bounds));
                    text_owners.push(Some(index));
                }
            }
            object.container_box = Some(ContainerBox {
                x: 0,
                y: 0,
                w,
                h,
                anchored,
                skipped_objects: 0,
                text_boxes,
                text_owners,
                authored: true,
                description: Some(description.to_string()),
            });
        }
        _ => return Err(compile_error(path, "the visual is not a drawing shape")),
    }
    Ok(Control::Generic(object))
}

/// The area the picture of a shape or a group covers, or `None` for another kind of visual. The
/// content must have passed [`validate`].
pub(super) fn picture_frame(visual: &VisualSpec) -> Option<hwp_render::DrawingFrame> {
    let size = (hwp(visual.width_mm), hwp(visual.height_mm));
    let shapes = match &visual.content {
        VisualContent::Shape(shape) => vec![geometry(shape, [0, 0, size.0, size.1])],
        VisualContent::Group(group) => group.children.iter().map(child_geometry).collect(),
        _ => return None,
    };
    Some(hwp_render::DrawingFrame::new(&shapes, size))
}

/// Names every shape whose text needs more height or width than its box leaves.
pub(super) fn report_text_fit(
    document: &hwp_model::Document,
    control: &Control,
    path: &str,
    fonts: &mut hwp_render::ChartFonts<'_>,
    warnings: &mut Vec<String>,
) {
    let Control::Generic(object) = control else {
        return;
    };
    if object.paragraph_lists.is_empty() {
        return;
    }
    let owners = object.text_owners();
    match hwp_render::drawing_text_overflow(document, control, fonts) {
        Ok(lists) => warnings.extend(lists.into_iter().map(|list| {
            let child = match (&object.container_box, owners[list]) {
                (Some(_), Some(child)) => format!(".children[{child}]"),
                _ => String::new(),
            };
            format!(
                "shape_text_fit: {path}.content{child} 글이 도형의 높이나 너비를 넘습니다. 도형을 키우거나 글, 글자 크기, padding_mm을 줄이세요."
            )
        })),
        Err(error) => warnings.push(format!(
            "shape_text_fit_unchecked: {path}.content 글이 도형에 맞는지 확인하지 못했습니다 ({error})"
        )),
    }
}

struct TextCompiler<'a> {
    document: &'a mut hwp_model::Document,
    styles: &'a BTreeMap<String, StyleSpec>,
    roots: (&'a Path, &'a [PathBuf]),
}

impl TextCompiler<'_> {
    /// `width_mm` is that of the shape, padding included.
    fn compile(
        &mut self,
        text: &ShapeText,
        width_mm: f32,
        path: &str,
    ) -> Result<ParagraphList, ComposeError> {
        let styles: Vec<_> = self
            .styles
            .keys()
            .filter_map(|name| {
                // The last row of that name: the template has styles too, and a spec may define
                // one of theirs again. Body paragraphs use the spec's row, which comes later.
                let header = &self.document.header;
                let id = header.styles.iter().rposition(|s| s.name == *name)?;
                Some((name, hwp_model::StyleId(u16::try_from(id).ok()?)))
            })
            .collect();
        let mut compiler = BlockCompiler::over_document(
            std::mem::take(self.document),
            BlockDefaults::COMPOSE,
            self.roots.0,
            self.roots.1,
        );
        let compiled = compile_blocks(&mut compiler, &styles, text, path);
        *self.document = compiler.into_document();
        let paragraphs = compiled?;
        let shapes = &self.document.header.para_shapes;
        let width = i64::from(hwp(width_mm) - 2 * hwp(text.padding()));
        for (index, paragraph) in paragraphs.iter().enumerate() {
            let Some(shape) = shapes.get(usize::from(paragraph.para_shape.0)) else {
                continue;
            };
            // A paragraph shape stores twice the HWPUNIT. The first line loses a positive indent,
            // the others a negative one.
            let taken = [shape.margin_left, shape.margin_right, shape.indent.abs()]
                .map(|side| i64::from(side.max(0) / 2));
            if width - taken.iter().sum::<i64>() < i64::from(MIN_TEXT_WIDTH) {
                return Err(compile_error(
                    format!("{path}.blocks[{index}]"),
                    "the indent and margins of the style must leave at least 8 pt (2.83 mm) of the shape's width for text",
                ));
            }
            // Compose styles state their line spacing in percent.
            if shape.line_spacing_type == 0 && shape.line_spacing < MIN_LINE_SPACING {
                return Err(compile_error(
                    format!("{path}.blocks[{index}]"),
                    format!(
                        "shape text needs a style with line_height_percent of at least {MIN_LINE_SPACING}"
                    ),
                ));
            }
        }
        Ok(ParagraphList {
            header_data: Vec::new(),
            paragraphs,
        })
    }
}

fn compile_blocks(
    compiler: &mut BlockCompiler<'_>,
    styles: &[(&String, hwp_model::StyleId)],
    text: &ShapeText,
    path: &str,
) -> Result<Vec<hwp_model::Paragraph>, ComposeError> {
    for &(name, id) in styles {
        compiler.register_target_style(name, id)?;
    }
    let mut paragraphs = Vec::new();
    for (index, block) in text.blocks.iter().enumerate() {
        paragraphs.extend(compiler.compile_block(block, &format!("{path}.blocks[{index}]"))?);
    }
    Ok(paragraphs)
}

/// Millimetres to HWPUNIT. Unlike a size, a position may be 0.
fn hwp(mm: f32) -> i32 {
    (f64::from(mm) * 7200.0 / 25.4).round() as i32
}

/// The points of a shape in a box of `w` by `h`, as both formats store them.
fn stored_points(points: &[[f32; 2]], w: i32, h: i32) -> impl Iterator<Item = (i32, i32)> {
    points
        .iter()
        .map(move |&[x, y]| (hwp(x).min(w), hwp(y).min(h)))
}

/// Whether the points span no area. Points outside the box, refused on their own, reach this too,
/// so the products of two differences need `i128`.
fn on_one_line(points: &[(i32, i32)]) -> bool {
    let Some(&(x, y)) = points.first() else {
        return true;
    };
    let from = |&(px, py): &(i32, i32)| {
        (
            i128::from(px) - i128::from(x),
            i128::from(py) - i128::from(y),
        )
    };
    let Some((ux, uy)) = points.iter().map(from).find(|&v| v != (0, 0)) else {
        return true;
    };
    points.iter().map(from).all(|(vx, vy)| ux * vy == uy * vx)
}

fn color(value: &str) -> u32 {
    parse_color(value).map_or(NO_COLOR, color_to_bgr)
}

fn child_geometry(child: &GroupChild) -> ShapeGeom {
    let bounds = [child.x_mm, child.y_mm, child.width_mm, child.height_mm];
    geometry(&child.shape, bounds.map(hwp))
}

fn geometry(shape: &ShapeSpec, [x, y, w, h]: [i32; 4]) -> ShapeGeom {
    use ShapeKindSpec as K;
    let kind = match shape.kind {
        K::Rect => ShapeKind::Rect,
        K::Ellipse => ShapeKind::Ellipse,
        K::Line => ShapeKind::Line,
        K::Arc => ShapeKind::Arc,
        _ => ShapeKind::Polygon,
    };
    let mut points: Vec<_> = match &shape.points_mm {
        Some(points) => stored_points(points, w, h).collect(),
        None => preset(shape.kind, w, h),
    };
    // Hangul stores the outline closed: the first corner again at the end.
    if kind == ShapeKind::Polygon && points.first() != points.last() {
        points.extend(points.first().copied());
    }
    let arrow = |head: Option<ArrowHead>| u8::from(head == Some(ArrowHead::Arrow));
    let border = shape.border.as_ref();
    ShapeGeom {
        placement: None,
        kind,
        x,
        y,
        w,
        h,
        points,
        fill: shape.fill.as_deref().map_or(NO_COLOR, color),
        fill_gradient: shape.gradient.as_ref().map(|gradient| GradientSpec {
            radial: false,
            angle_deg: gradient.angle_deg,
            center_x: 0,
            center_y: 0,
            step: 50,
            stops: vec![
                (0.0, color(&gradient.stops[0])),
                (1.0, color(&gradient.stops[1])),
            ],
        }),
        border_color: border.map_or(0, |b| color(&b.color)),
        border_width: border.map_or(0, |b| hwp(b.width_mm)),
        round_ratio: shape.corner_radius_percent.unwrap_or(0),
        border_style: border.map_or(0, |b| b.style as u8),
        arrow_start: arrow(shape.arrow_start),
        arrow_end: arrow(shape.arrow_end),
        anchored: false,
        description: None,
        image_fill_dropped: false,
        text_margins: shape
            .text
            .as_ref()
            .map(|text| [u16::try_from(hwp(text.padding())).unwrap_or(u16::MAX); 4]),
        text_vert_align: shape.text.as_ref().map(|text| text.vertical_align as u8),
    }
}

/// The corners of a named polygon in a box of `w` by `h`; empty for the other kinds.
fn preset(kind: ShapeKindSpec, w: i32, h: i32) -> Vec<(i32, i32)> {
    use ShapeKindSpec as K;
    let point = (h / 2).min(w / 3);
    match kind {
        K::Chevron => vec![
            (0, 0),
            (w - point, 0),
            (w, h / 2),
            (w - point, h),
            (0, h),
            (point, h / 2),
        ],
        K::PentagonArrow => vec![(0, 0), (w - point, 0), (w, h / 2), (w - point, h), (0, h)],
        K::Hexagon => {
            let side = (w / 4).min(h / 2);
            vec![
                (side, 0),
                (w - side, 0),
                (w, h / 2),
                (w - side, h),
                (side, h),
                (0, h / 2),
            ]
        }
        K::Triangle => vec![(w / 2, 0), (w, h), (0, h)],
        K::SpeechBubble => {
            let body = h * 3 / 4;
            vec![
                (0, 0),
                (w, 0),
                (w, body),
                (w * 2 / 5, body),
                (w / 5, h),
                (w / 5, body),
                (0, body),
            ]
        }
        K::Ribbon => vec![
            (0, 0),
            (w, 0),
            (w - point, h / 2),
            (w, h),
            (0, h),
            (point, h / 2),
        ],
        K::Rect | K::Ellipse | K::Line | K::Polygon | K::Arc => Vec::new(),
    }
}
