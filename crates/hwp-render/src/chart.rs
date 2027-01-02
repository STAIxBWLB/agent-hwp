//! Native 2D chart emission for the shared display list.

use hwp_model::{ChartData, ChartKind, ChartLabelPosition, ChartLegend, ChartStacking, Document};

use crate::{
    display::{Fill, FillRule, Item, PageList, PathCmd, Stroke},
    fonts::FontStore,
    issues::{RenderIssueAccumulator, RenderIssueCode},
    shape::shape_plain,
};

const INK: u32 = 0x302b28;
const GRID: u32 = 0xdfd9d4;

#[derive(Clone, Copy)]
struct Box2 {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

/// Resolve fonts once per compose pass. An explicit list never consults system fonts.
pub struct ChartFonts<'a> {
    files: Option<&'a [std::path::PathBuf]>,
    dir: std::path::PathBuf,
    store: Option<FontStore>,
}

fn missing_chart_font(family: &str, isolated: bool) -> String {
    let family = if family.is_empty() {
        "기본 글꼴"
    } else {
        family
    };
    let remedy = if isolated {
        "격리 글꼴 목록에 해당 글꼴 파일을 추가하세요."
    } else {
        "해당 글꼴이 있는 폴더를 HWP_FONT_DIR로 지정하세요."
    };
    format!("chart_font_missing: {family} 글꼴을 찾을 수 없습니다. {remedy}")
}

impl<'a> ChartFonts<'a> {
    pub fn new(files: Option<&'a [std::path::PathBuf]>) -> Self {
        Self {
            files,
            dir: std::env::var_os("HWP_FONT_DIR").map_or_else(|| "fonts".into(), Into::into),
            store: None,
        }
    }
    pub(crate) fn store(&mut self, doc: &Document) -> Result<&mut FontStore, String> {
        if self.store.is_none() {
            if let Some(files) = self.files {
                let mut fonts = FontStore::new_isolated();
                for file in files {
                    fonts
                        .load_file(file)
                        .map_err(|e| {
                            format!(
                                "chart_font_load: {} 글꼴을 읽을 수 없습니다 ({e}). 격리 글꼴 목록에서 해당 경로를 확인하거나 읽을 수 있는 글꼴 파일로 교체하세요.",
                                file.display()
                            )
                        })?;
                }
                if !fonts.use_first_family_as_sans() {
                    let mut families: Vec<_> = doc
                        .header
                        .fonts
                        .iter()
                        .take(2)
                        .filter_map(|slot| slot.first())
                        .map(|face| face.name.as_str())
                        .filter(|name| !name.is_empty())
                        .collect();
                    families.dedup();
                    return Err(missing_chart_font(&families.join(", "), true));
                }
                self.store = Some(fonts);
            } else {
                let mut fonts = FontStore::new();
                fonts.load_dir(&self.dir);
                self.store = Some(fonts);
            }
        }
        Ok(self.store.as_mut().expect("initialized above"))
    }

    /// Forgets which families were asked for, so that [`Self::resolution_warnings`] names those of
    /// one visual. The loaded fonts stay.
    pub(crate) fn start_visual(&mut self) {
        if let Some(store) = &mut self.store {
            store.forget_resolutions();
        }
    }

    /// How each family used since [`Self::start_visual`] was resolved; an error when one has no
    /// font at all.
    pub(crate) fn resolution_warnings(&mut self, doc: &Document) -> Result<Vec<String>, String> {
        let isolated = self.files.is_some();
        self.store(doc)?
            .resolutions
            .iter()
            .map(|resolution| match resolution.outcome {
                crate::fonts::FontResolutionOutcome::Matched => Ok(format!(
                    "chart_font_resolved: {}",
                    resolution.resolved.as_deref().unwrap_or_default()
                )),
                crate::fonts::FontResolutionOutcome::Missing => {
                    Err(missing_chart_font(&resolution.requested, isolated))
                }
                _ => Ok(format!(
                    "chart_font_substituted: {} -> {}",
                    resolution.requested,
                    resolution.resolved.as_deref().unwrap_or_default()
                )),
            })
            .collect()
    }
}

/// Render the same display list as a native chart at 96 dpi using explicit files or the system resolver.
pub fn render_chart_png(
    doc: &Document,
    data: &ChartData,
    width_px: u32,
    height_px: u32,
    scope: &mut ChartFonts<'_>,
) -> Result<(Vec<u8>, Vec<String>), String> {
    data.validate()?;
    if width_px == 0
        || height_px == 0
        || width_px.max(height_px) > 8192
        || u64::from(width_px) * u64::from(height_px) > 16 * 1024 * 1024
    {
        return Err("chart picture exceeds image bounds".into());
    }
    let mut warnings = Vec::new();
    scope.start_visual();
    let (page, fit) = chart_page(
        doc,
        data,
        width_px as f32 * 0.75,
        height_px as f32 * 0.75,
        scope,
    )?;
    if !fit {
        warnings.push("chart_label_fit: some labels could not fit".to_string());
    }
    if page
        .items
        .iter()
        .any(|item| matches!(item, Item::Glyphs{run,..} if run.glyphs.iter().any(|g|g.id==0)))
    {
        warnings.push("chart_font_missing_glyph".into());
    }
    warnings.extend(scope.resolution_warnings(doc)?);
    let list = crate::display::DisplayList { pages: vec![page] };
    let rendered = crate::png::render_png(&list, 96.).map_err(|e| e.to_string())?;
    let bytes = rendered[0].encode_png().map_err(|e| e.to_string())?;
    Ok((bytes, warnings))
}

fn has_visible_labels(data: &ChartData) -> bool {
    data.series.iter().any(|series| {
        series.point_labels.values().any(|&visible| visible)
            || (series.point_labels.len() < series.values.len()
                && series
                    .data_labels
                    .as_ref()
                    .or(data.data_labels.as_ref())
                    .is_some_and(|l| l.show))
    })
}

/// Whether a line of text in `cell`, broken at the width of the cell, is still wider than it. False
/// where the fonts of `scope` cannot be read: then nothing is known about the text.
pub fn cell_text_too_wide(
    doc: &Document,
    table: &hwp_model::control::Table,
    cell: &hwp_model::control::Cell,
    scope: &mut ChartFonts<'_>,
) -> bool {
    let Ok(fonts) = scope.store(doc) else {
        return false;
    };
    let [left, right, ..] = table.cell_margins(cell);
    let width = cell.width.0 - i32::from(left) - i32::from(right);
    let mut issues = crate::RenderIssueAccumulator::new();
    let mut v = 0;
    cell.paragraphs.iter().any(|para| {
        let mut para = para.clone();
        para.line_segs = crate::lineseg::compute_box_linesegs(
            fonts,
            doc,
            &para,
            width,
            true,
            &mut v,
            &mut issues,
        );
        crate::layout::text_leaves_list_sideways(fonts, doc, &para, width, &mut issues)
    })
}

/// Check native labels with the same point geometry and font selection as the PNG.
pub fn chart_labels_fit(
    doc: &Document,
    data: &ChartData,
    width_mm: f32,
    height_mm: f32,
    scope: &mut ChartFonts<'_>,
) -> bool {
    if !has_visible_labels(data) {
        return true;
    }
    data.validate().is_ok()
        && chart_page(
            doc,
            data,
            width_mm * 72. / 25.4,
            height_mm * 72. / 25.4,
            scope,
        )
        .is_ok_and(|(_, fit)| fit)
}

fn chart_page(
    doc: &Document,
    data: &ChartData,
    w: f32,
    h: f32,
    scope: &mut ChartFonts<'_>,
) -> Result<(PageList, bool), String> {
    let side = if matches!(data.legend, ChartLegend::Left | ChartLegend::Right) {
        (w * 0.22).min(85.)
    } else {
        0.
    };
    let header = if data.title.is_empty() { 0. } else { 14. };
    let row = if matches!(data.legend, ChartLegend::Top | ChartLegend::Bottom) {
        14.
    } else {
        0.
    };
    if w < 57. + side || h < 47. + header + row {
        return Err("chart picture has no room for the plot: width_mm 또는 height_mm 값을 늘리거나 제목 또는 범례를 제거하세요.".into());
    }
    let fonts = scope.store(doc)?;
    let mut page = PageList {
        width_pt: w,
        height_pt: h,
        items: Vec::new(),
    };
    let fit = draw(
        doc,
        fonts,
        &mut page,
        &mut RenderIssueAccumulator::new(),
        data,
        false,
        [0., 0., w, h],
    );
    Ok((page, fit))
}

fn number(value: f64, format: Option<&str>) -> String {
    if let Some(pattern) = format {
        let suffix = if pattern.ends_with('%') { "%" } else { "" };
        let v = if suffix.is_empty() {
            value
        } else {
            value * 100.
        };
        let precision = pattern
            .trim_end_matches('%')
            .split_once('.')
            .map_or(0, |(_, digits)| digits.len().min(2));
        format!("{v:.precision$}{suffix}")
    } else if value.abs() > 99999.0 || (value != 0. && value.abs() < 0.001) {
        format!("{value:.1e}")
    } else {
        format!("{value:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

// Choose black or white by relative luminance of the COLORREF fill.
fn label_ink(position: ChartLabelPosition, fill: u32) -> u32 {
    if position == ChartLabelPosition::OutsideEnd {
        return INK;
    }
    let linear = |channel: u32| {
        let c = (channel & 255) as f32 / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let l = 0.2126 * linear(fill) + 0.7152 * linear(fill >> 8) + 0.0722 * linear(fill >> 16);
    if l < 0.179 { 0xffffff } else { 0 }
}

struct Label {
    ink: u32,
    text: String,
    x: f32,
    y: f32,
    align: f32,
}

fn label(data: &ChartData, s: usize, i: usize) -> Option<(String, ChartLabelPosition)> {
    let series = &data.series[s];
    let style = series.data_labels.as_ref().or(data.data_labels.as_ref());
    let visible = series
        .point_labels
        .get(&i)
        .copied()
        .unwrap_or_else(|| style.is_some_and(|l| l.show));
    visible.then(|| {
        let fmt = style.and_then(|l| l.number_format.as_deref());
        // DrawingML showVal formats source values even when the mark uses a normalized extent.
        (number(series.values[i], fmt), data.label_position(style))
    })
}

// Paint labels last so a later series cannot cover text. Keep complete values or report a fit warning.
fn paint_labels(canvas: &mut Canvas<'_>, plot: Box2) -> bool {
    // Bucket by baseline so the label cap (32 series x 512 points) stays affordable.
    let mut rows = std::collections::BTreeMap::<i32, Vec<Box2>>::new();
    let mut omitted = canvas.labels.len();
    for Label {
        text,
        x,
        y,
        align,
        ink,
    } in canvas.labels.drain(..)
    {
        let Some(run) = shape_plain(canvas.fonts, canvas.doc, &text, 8., ink, false) else {
            continue;
        };
        let w = run.width_pt + 2.;
        let h = 10.;
        let left = x - align * w;
        if w > plot.w || h > plot.h {
            continue;
        }
        let x = left.max(plot.x).min(plot.x + plot.w - w);
        let y = (y - h / 2.).max(plot.y).min(plot.y + plot.h - h);
        let rect = Box2 { x, y, w, h };
        let row = ((y - plot.y) / h) as i32;
        if rows
            .range(row - 1..=row + 1)
            .flat_map(|(_, rects)| rects)
            .any(|r| x < r.x + r.w && x + w > r.x && y < r.y + r.h && y + h > r.y)
        {
            continue;
        }
        omitted -= 1;
        rows.entry(row).or_default().push(rect);
        crate::layout::push_run(canvas.page, x + 1., y + 7.5, run, &[], canvas.issues);
    }
    for _ in 0..omitted {
        canvas
            .issues
            .push(RenderIssueCode::ChartLabelFit, "chart label omitted");
    }
    omitted == 0
}

/// Height of the row that holds a horizontal chart's value labels.
const VALUE_LABELS: f32 = 11.0;

struct Canvas<'a> {
    labels: Vec<Label>,
    page: &'a mut PageList,
    fonts: &'a mut FontStore,
    doc: &'a Document,
    issues: &'a mut RenderIssueAccumulator,
    /// `hwp_model::Chart::reversed_categories`: the first bar category is at the top and the value
    /// labels are above the plot. Otherwise a bar chart runs from the bottom up.
    reversed_categories: bool,
}

impl Canvas<'_> {
    fn rect(&mut self, rect: Box2, fill: u32) {
        if rect.w > 0.0 && rect.h > 0.0 && self.issues.charge_display_items(1) {
            self.page.items.push(Item::Rect {
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                fill,
            });
        }
    }

    fn path(&mut self, points: &[(f32, f32)], color: u32, fill: bool) {
        if points.is_empty() || !self.issues.charge_display_items(1) {
            return;
        }
        let mut commands: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                if i == 0 {
                    PathCmd::MoveTo(x, y)
                } else {
                    PathCmd::LineTo(x, y)
                }
            })
            .collect();
        if fill {
            commands.push(PathCmd::Close);
        }
        self.page.items.push(Item::Path {
            commands,
            fill: fill.then_some(Fill::Solid(color)),
            stroke: (!fill).then_some(Stroke::solid(color, 1.1)),
            rule: FillRule::NonZero,
        });
    }

    fn text(&mut self, text: &str, x: f32, y: f32, size: f32, centered: bool, limit: f32) {
        if text.is_empty() || limit <= 0.0 {
            return;
        }
        let max_chars = ((limit / size) * 1.55).floor().max(1.0) as usize;
        let text: String = text.chars().take(max_chars).collect();
        if let Some(run) = shape_plain(self.fonts, self.doc, &text, size, INK, false) {
            let x = if centered { x - run.width_pt / 2.0 } else { x };
            crate::layout::push_run(self.page, x, y, run, &[], self.issues);
        }
    }
}

pub(crate) fn draw(
    doc: &Document,
    fonts: &mut FontStore,
    page: &mut PageList,
    issues: &mut RenderIssueAccumulator,
    data: &ChartData,
    reversed_categories: bool,
    [x, y, w, h]: [f32; 4],
) -> bool {
    let mut canvas = Canvas {
        labels: Vec::new(),
        page,
        fonts,
        doc,
        issues,
        reversed_categories,
    };
    let frame = Box2 { x, y, w, h };
    canvas.rect(frame, 0x00ffffff);
    let circular = matches!(data.kind, ChartKind::Pie | ChartKind::Doughnut);
    let mut plot = Box2 {
        x: x + 37.0,
        y: y + 12.0,
        w: (w - 49.0).max(1.0),
        h: (h - 39.0).max(1.0),
    };
    if !data.title.is_empty() {
        canvas.text(&data.title, x + w / 2.0, y + 15.0, 11.0, true, w - 12.0);
        plot.y += 14.0;
        plot.h -= 14.0;
    }
    if data.legend != ChartLegend::None {
        legend(&mut canvas, data, frame, &mut plot, circular);
    }
    let value_axis = data.axes.as_ref().and_then(|axes| axes.y.as_ref());
    if data.kind == ChartKind::Bar
        && reversed_categories
        && value_axis.and_then(|axis| axis.visible) != Some(false)
    {
        // The value labels leave the row below the plot for one above it.
        plot.y += VALUE_LABELS;
    }
    if plot.w < 8.0 || plot.h < 8.0 {
        for (s, series) in data.series.iter().enumerate() {
            for i in 0..series.values.len() {
                if label(data, s, i).is_some() {
                    canvas
                        .issues
                        .push(RenderIssueCode::ChartLabelFit, "chart plot too small");
                }
            }
        }
        return false;
    }
    let bounds = plot;
    // Leave room beyond the end of the outermost marks, even at the axis bound.
    let mut positive = false;
    let mut negative = false;
    for series in &data.series {
        let style = series.data_labels.as_ref().or(data.data_labels.as_ref());
        if data.label_position(style) != ChartLabelPosition::OutsideEnd {
            continue;
        }
        for (i, &v) in series.values.iter().enumerate() {
            if series
                .point_labels
                .get(&i)
                .copied()
                .unwrap_or_else(|| style.is_some_and(|l| l.show))
            {
                positive |= v >= 0.;
                negative |= v < 0.;
            }
        }
    }
    if circular {
        if positive {
            let pad = 12_f32.min(plot.w.min(plot.h) * 0.2);
            plot.x += pad;
            plot.y += pad;
            plot.w -= 2. * pad;
            plot.h -= 2. * pad;
        }
        slices(&mut canvas, data, plot);
    } else {
        if data.kind == ChartKind::Bar {
            let pad = 36_f32.min(plot.w * 0.22);
            if negative {
                plot.x += pad;
                plot.w -= pad;
            }
            if positive {
                plot.w -= pad;
            }
        } else {
            let pad = 12_f32.min(plot.h * 0.22);
            if positive {
                plot.y += pad;
                plot.h -= pad;
            }
            if negative {
                plot.h -= pad;
            }
        }
        axes(&mut canvas, data, plot);
    }
    paint_labels(&mut canvas, bounds)
}

fn legend(canvas: &mut Canvas<'_>, data: &ChartData, frame: Box2, plot: &mut Box2, circular: bool) {
    let horizontal = matches!(data.legend, ChartLegend::Top | ChartLegend::Bottom);
    let side = (frame.w * 0.22).min(85.0);
    let (x, y) = match data.legend {
        ChartLegend::Top => {
            let y = plot.y + 3.0;
            plot.y += 14.0;
            plot.h -= 14.0;
            (plot.x, y)
        }
        ChartLegend::Bottom => {
            plot.h -= 14.0;
            (plot.x, frame.y + frame.h - 6.0)
        }
        ChartLegend::Left => {
            plot.x += side;
            plot.w -= side;
            (frame.x + 4.0, plot.y + 8.0)
        }
        ChartLegend::Right => {
            plot.w -= side;
            (plot.x + plot.w + 7.0, plot.y + 8.0)
        }
        ChartLegend::None => return,
    };
    let limit = if horizontal {
        (plot.w / 55.0).floor()
    } else {
        (plot.h / 12.0).floor()
    }
    .max(1.0) as usize;
    let labels = if circular {
        data.categories
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    } else {
        data.series
            .iter()
            .map(|series| series.name.as_str())
            .collect()
    };
    let spacing = if horizontal {
        plot.w / labels.len().min(limit).max(1) as f32
    } else {
        0.0
    };
    let shown = labels.len().min(limit);
    // Clustered bars stack upwards, and the legend lists them from the top down.
    let backwards = data.kind == ChartKind::Bar
        && data.stacking == ChartStacking::None
        && !canvas.reversed_categories;
    for (i, label) in labels.into_iter().take(limit).enumerate() {
        let slot = if backwards { shown - 1 - i } else { i } as f32;
        let xx = x + spacing * slot;
        let yy = y + if horizontal { 0.0 } else { 12.0 * slot };
        canvas.rect(
            Box2 {
                x: xx,
                y: yy - 6.0,
                w: 6.0,
                h: 6.0,
            },
            if circular {
                data.point_color(0, i)
            } else {
                data.display_color(i)
            },
        );
        canvas.text(
            label,
            xx + 9.0,
            yy,
            8.0,
            false,
            if horizontal {
                spacing - 10.0
            } else {
                side - 12.0
            },
        );
    }
}

fn slices(canvas: &mut Canvas<'_>, data: &ChartData, plot: Box2) {
    let values = &data.series[0].values;
    let total: f64 = values.iter().sum();
    let center = (plot.x + plot.w / 2.0, plot.y + plot.h / 2.0);
    let radius = plot.w.min(plot.h) * 0.46;
    let mut angle = -std::f32::consts::FRAC_PI_2;
    let hole = if data.kind == ChartKind::Doughnut {
        0.55
    } else {
        0.0
    };
    let point = |a: f32, r| {
        (
            center.0 + a.cos() * radius * r,
            center.1 + a.sin() * radius * r,
        )
    };
    for (i, &value) in values.iter().enumerate() {
        let sweep = std::f32::consts::TAU * (value / total) as f32;
        // A zero slice has no wedge but still owns a label at the current angle.
        if let Some((text, pos)) = label(data, 0, i) {
            let distance = match pos {
                ChartLabelPosition::Center => 0.5 * (hole + 1.),
                ChartLabelPosition::InsideEnd => 0.87,
                ChartLabelPosition::OutsideEnd => 1.08,
            };
            let (x, y) = point(angle + sweep / 2., distance);
            canvas.labels.push(Label {
                ink: label_ink(pos, data.point_color(0, i)),
                text,
                x,
                y,
                align: 0.5,
            });
        }
        if value == 0.0 {
            continue;
        }
        let segments = (sweep / 0.06).ceil().max(1.0) as usize;
        let angles: Vec<_> = (0..=segments)
            .map(|step| angle + sweep * step as f32 / segments as f32)
            .collect();
        let mut points: Vec<_> = angles.iter().map(|&a| point(a, 1.0)).collect();
        if hole == 0.0 {
            points.push(center);
        } else {
            points.extend(angles.iter().rev().map(|&a| point(a, hole)));
        }
        canvas.path(&points, data.point_color(0, i), true);
        angle += sweep;
    }
}

fn axis_ticks(
    canvas: &mut Canvas<'_>,
    data: &ChartData,
    plot: Box2,
    points: usize,
    lo: f64,
    hi: f64,
) -> f32 {
    let horizontal = data.kind == ChartKind::Bar;
    let scatter = data.kind == ChartKind::Scatter;
    let x_axis = data.axes.as_ref().and_then(|a| a.x.as_ref());
    let y_axis = data.axes.as_ref().and_then(|a| a.y.as_ref());
    let show_x = x_axis.and_then(|a| a.visible).unwrap_or(true);
    let show_y = y_axis.and_then(|a| a.visible).unwrap_or(true);
    let y_grid = y_axis.and_then(|a| a.gridlines).unwrap_or(!horizontal);
    let tick_format = y_axis
        .and_then(|axis| axis.number_format.as_deref())
        .or((data.stacking == ChartStacking::Percent).then_some("0%"));
    let value_labels = if canvas.reversed_categories {
        plot.y - 4.0
    } else {
        plot.y + plot.h + VALUE_LABELS
    };
    for step in 0..=4 {
        let relative = step as f32 / 4.0;
        let value = lo + (hi - lo) * f64::from(relative);
        let label = number(value, tick_format);
        if horizontal {
            let x = plot.x + relative * plot.w;
            if y_grid {
                canvas.path(&[(x, plot.y), (x, plot.y + plot.h)], GRID, false);
            }
            if show_y {
                canvas.text(&label, x, value_labels, 7.0, true, plot.w / 5.0);
            }
        } else {
            let y = plot.y + (1.0 - relative) * plot.h;
            if y_grid {
                canvas.path(&[(plot.x, y), (plot.x + plot.w, y)], GRID, false);
            }
            if show_y {
                canvas.text(&label, plot.x - 18.0, y + 2.0, 7.0, true, 31.0);
            }
        }
    }
    let category_space = if horizontal { plot.h } else { plot.w } / points as f32;
    if x_axis.and_then(|a| a.gridlines).unwrap_or(horizontal) {
        for i in 0..=points {
            let pos = i as f32 * category_space;
            if horizontal {
                canvas.path(
                    &[(plot.x, plot.y + pos), (plot.x + plot.w, plot.y + pos)],
                    GRID,
                    false,
                );
            } else {
                canvas.path(
                    &[(plot.x + pos, plot.y), (plot.x + pos, plot.y + plot.h)],
                    GRID,
                    false,
                );
            }
        }
    }
    if show_x && !scatter {
        let step = ((if horizontal { 12.0 } else { 28.0 } / category_space).ceil() as usize).max(1);
        for (i, label) in data.categories.iter().enumerate().step_by(step) {
            let middle = (i as f32 + 0.5) * category_space;
            if horizontal {
                let middle = if canvas.reversed_categories {
                    middle
                } else {
                    plot.h - middle
                };
                canvas.text(label, plot.x - 18.0, plot.y + middle + 2.0, 7.0, true, 31.0);
            } else {
                canvas.text(
                    label,
                    plot.x + middle,
                    plot.y + plot.h + 11.0,
                    7.0,
                    true,
                    category_space * step as f32,
                );
            }
        }
    }
    // `draw` moved the plot down by this much; the axis titles stay where they were.
    let raised = if horizontal && canvas.reversed_categories && show_y {
        VALUE_LABELS
    } else {
        0.0
    };
    canvas.text(
        if show_x { &data.x_label } else { "" },
        plot.x + plot.w / 2.0,
        plot.y + plot.h + 23.0 - raised,
        8.0,
        true,
        plot.w,
    );
    canvas.text(
        if show_y { &data.y_label } else { "" },
        plot.x + 4.0,
        plot.y - 2.0 - raised,
        8.0,
        false,
        plot.w,
    );
    category_space
}

fn axes(canvas: &mut Canvas<'_>, data: &ChartData, plot: Box2) {
    let horizontal = data.kind == ChartKind::Bar;
    let scatter = data.kind == ChartKind::Scatter;
    let stacked = data.stacking != ChartStacking::None;
    let percent = data.stacking == ChartStacking::Percent;
    let points = data
        .series
        .iter()
        .map(|s| s.values.len())
        .max()
        .unwrap_or(1)
        .max(1);
    let mut totals = vec![[0_f64; 2]; points];
    for series in &data.series {
        for (i, &v) in series.values.iter().enumerate() {
            let total = &mut totals[i][usize::from(v < 0.)];
            if stacked {
                *total += v;
            } else if v.abs() > total.abs() {
                *total = v;
            }
        }
    }
    let y_axis = data.axes.as_ref().and_then(|a| a.y.as_ref());
    let mut lo = y_axis
        .and_then(|a| a.min)
        .unwrap_or_else(|| totals.iter().map(|t| t[1]).fold(0., f64::min));
    let mut hi = y_axis.and_then(|a| a.max).unwrap_or_else(|| {
        if percent {
            1.
        } else {
            totals.iter().map(|t| t[0]).fold(0., f64::max)
        }
    });
    if hi <= lo {
        if y_axis.is_some_and(|a| a.max.is_some()) {
            lo = hi - hi.abs().max(1.);
        } else {
            hi = lo + lo.abs().max(1.);
        }
    }
    let (x_lo, x_hi) = data
        .series
        .iter()
        .flat_map(|series| &series.x_values)
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    let fraction = |v: f64, min: f64, max: f64| {
        if max > min {
            ((v - min) / (max - min)).clamp(0., 1.) as f32
        } else {
            0.5
        }
    };
    let value_fraction = |v| fraction(v, lo, hi);
    let category_space = axis_ticks(canvas, data, plot, points, lo, hi);
    let mut offsets = vec![[0_f64; 2]; points];
    let group = if stacked {
        1.
    } else {
        data.series.len() as f32
    };
    let bar = category_space
        * data
            .gap_width_percent
            .map_or(0.76 / group, |gap| 1. / (group + f32::from(gap) / 100.));
    for (sidx, series) in data.series.iter().enumerate() {
        let tint = data.display_color(sidx);
        let mut stroke = Vec::new();
        let mut base = Vec::new();
        for (i, &v) in series.values.iter().enumerate() {
            let color = data.point_color(sidx, i);
            let amount = if percent { v / totals[i][0] } else { v };
            let offset = &mut offsets[i][usize::from(v < 0.)];
            let zero = value_fraction(*offset);
            let val = value_fraction(*offset + amount);
            if stacked {
                *offset += amount;
            }
            let annotation = label(data, sidx, i);
            let position = (i as f32 + 0.5) * category_space;
            let y = plot.y + (1.0 - val) * plot.h;
            match data.kind {
                ChartKind::Column | ChartKind::Bar => {
                    let start =
                        position - group * bar / 2. + if stacked { 0. } else { bar * sidx as f32 };
                    let start = if horizontal && !canvas.reversed_categories {
                        plot.h - start - bar
                    } else {
                        start
                    };
                    if let Some((text, pos)) = annotation {
                        let end = if pos == ChartLabelPosition::Center {
                            (val + zero) * 0.5
                        } else {
                            val
                        };
                        let shift = match pos {
                            ChartLabelPosition::InsideEnd => -1.,
                            ChartLabelPosition::OutsideEnd => 1.,
                            ChartLabelPosition::Center => 0.,
                        } * if v < 0. { -1. } else { 1. };
                        let (x, y, align) = if horizontal {
                            (
                                plot.x + end * plot.w + shift * 2.,
                                plot.y + start + bar / 2.,
                                (1. - shift) * 0.5,
                            )
                        } else {
                            (
                                plot.x + start + bar / 2.,
                                plot.y + (1. - end) * plot.h - shift * 6.,
                                0.5,
                            )
                        };
                        canvas.labels.push(Label {
                            text,
                            x,
                            y,
                            align,
                            ink: label_ink(pos, color),
                        });
                    }
                    let length = (val - zero).abs();
                    if horizontal {
                        canvas.rect(
                            Box2 {
                                x: plot.x + val.min(zero) * plot.w,
                                y: plot.y + start,
                                w: length * plot.w,
                                h: bar,
                            },
                            color,
                        );
                    } else {
                        canvas.rect(
                            Box2 {
                                x: plot.x + start,
                                y: plot.y + (1.0 - val.max(zero)) * plot.h,
                                w: bar,
                                h: length * plot.h,
                            },
                            color,
                        );
                    }
                }
                ChartKind::Scatter | ChartKind::Line => {
                    let x = plot.x
                        + if scatter {
                            series
                                .x_values
                                .get(i)
                                .map_or(position, |v| fraction(*v, x_lo, x_hi) * plot.w)
                        } else {
                            position
                        };
                    canvas.rect(
                        Box2 {
                            x: x - 1.8,
                            y: y - 1.8,
                            w: 3.6,
                            h: 3.6,
                        },
                        color,
                    );
                    if let Some((text, pos)) = annotation {
                        let shift = match pos {
                            ChartLabelPosition::InsideEnd => 8.,
                            ChartLabelPosition::OutsideEnd => -8.,
                            ChartLabelPosition::Center => 0.,
                        };
                        canvas.labels.push(Label {
                            ink: INK,
                            text,
                            x,
                            y: y + shift,
                            align: 0.5,
                        });
                    }
                    stroke.push((x, y));
                }
                ChartKind::Area => {
                    let x = plot.x + position;
                    let baseline = plot.y + (1. - zero) * plot.h;
                    if let Some((text, pos)) = annotation {
                        let y = match pos {
                            ChartLabelPosition::InsideEnd => y + 6.,
                            ChartLabelPosition::OutsideEnd => y - 6.,
                            ChartLabelPosition::Center => (baseline + y) * 0.5,
                        };
                        canvas.labels.push(Label {
                            ink: label_ink(pos, tint),
                            text,
                            x,
                            y,
                            align: 0.5,
                        });
                    }
                    stroke.push((x, y));
                    base.push((x, baseline));
                }
                _ => (),
            }
        }
        if data.kind == ChartKind::Line {
            canvas.path(&stroke, tint, false);
        } else if data.kind == ChartKind::Area {
            stroke.extend(base.into_iter().rev());
            canvas.path(&stroke, tint, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn additional_chart_kinds_emit_geometry_without_font_dependencies() {
        let document = Document::default();
        let mut fonts = FontStore::new_isolated();
        for kind in [
            ChartKind::Bar,
            ChartKind::Doughnut,
            ChartKind::Area,
            ChartKind::Scatter,
        ] {
            let mut data = ChartData {
                kind,
                title: String::new(),
                categories: Vec::new(),
                series: vec![hwp_model::ChartSeries {
                    name: String::new(),
                    values: vec![2.0, 6.0],
                    x_values: if kind == ChartKind::Scatter {
                        vec![0.0, 1.0]
                    } else {
                        Vec::new()
                    },
                    color: Some("#173F73".into()),
                    point_colors: vec![],
                    point_labels: Default::default(),
                    data_labels: None,
                }],
                legend: ChartLegend::None,
                x_label: String::new(),
                y_label: String::new(),
                stacking: Default::default(),
                data_labels: None,
                axes: None,
                gap_width_percent: None,
            };
            assert!(data.validate().is_ok());
            let mut page = PageList {
                width_pt: 400.0,
                height_pt: 220.0,
                items: Vec::new(),
            };
            draw(
                &document,
                &mut fonts,
                &mut page,
                &mut RenderIssueAccumulator::new(),
                &data,
                false,
                [0.0, 0.0, 370.0, 200.0],
            );
            let color = data.display_color(0);
            assert!(
                page.items.iter().any(|item| match item {
                    Item::Rect { fill, .. }
                    | Item::Path {
                        fill: Some(Fill::Solid(fill)),
                        ..
                    } => *fill == color,
                    _ => false,
                }),
                "{kind:?}"
            );
            if kind == ChartKind::Doughnut {
                data.series[0].values.fill(0.0);
                assert!(data.validate().is_err());
            }
        }
    }
}

#[cfg(test)]
mod chart_option_tests {
    use super::*;

    #[test]
    fn each_requested_label_is_drawn_or_reported() {
        use serde_json::json;
        let mut doc = Document::default();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        for kind in [
            "pie", "doughnut", "bar", "column", "line", "area", "scatter",
        ] {
            let circular = matches!(kind, "pie" | "doughnut");
            for stacking in ["none", "stacked", "percent"] {
                if stacking != "none" && !matches!(kind, "bar" | "column" | "area") {
                    continue;
                }
                for source in ["chart", "series", "point"] {
                    for value in [2.0, 0.0, 1e-9, -2.0] {
                        if value < 0.0 && (circular || stacking == "percent") {
                            continue;
                        }
                        // A hidden positive point keeps the total valid. Coincident zeros
                        // exercise both drawing the first label and counting every collision.
                        let requested = if circular && value == 0.0 { 4 } else { 1 };
                        let mut spec = json!({
                            "kind":kind,"stacking":stacking,"legend":"none",
                            "series":[{"name":"A","values":[value]}]
                        });
                        if circular {
                            let mut values = vec![value; requested];
                            values.push(1.0);
                            spec["series"][0]["values"] = json!(values);
                            spec["series"][0]["point_labels"][requested.to_string()] = json!(false);
                        } else {
                            spec["axes"] = json!({"x":{"visible":false},"y":{"visible":false,"gridlines":false}});
                            if stacking != "none" {
                                spec["series"].as_array_mut().unwrap().push(json!({
                                    "name":"B","values":[1.0],"data_labels":{"show":false}
                                }));
                            }
                        }
                        match source {
                            "chart" => spec["data_labels"] = json!({"show":true}),
                            "series" => spec["series"][0]["data_labels"] = json!({"show":true}),
                            _ => {
                                for index in 0..requested {
                                    spec["series"][0]["point_labels"][index.to_string()] =
                                        json!(true);
                                }
                            }
                        }
                        let data: ChartData = serde_json::from_value(spec).unwrap();
                        data.validate().unwrap();
                        let mut page = PageList {
                            width_pt: 400.,
                            height_pt: 220.,
                            items: vec![],
                        };
                        let mut issues = RenderIssueAccumulator::new();
                        let fit = draw(
                            &doc,
                            &mut fonts,
                            &mut page,
                            &mut issues,
                            &data,
                            false,
                            [0., 0., 400., 220.],
                        );
                        let drawn = page
                            .items
                            .iter()
                            .filter(|item| matches!(item, Item::Glyphs { .. }))
                            .count() as u64;
                        let reported = issues
                            .finish()
                            .issues
                            .iter()
                            .filter(|i| i.code == crate::issues::RenderIssueCode::ChartLabelFit)
                            .map(|i| i.count)
                            .sum::<u64>();
                        assert_eq!(
                            drawn + reported,
                            requested as u64,
                            "{kind}/{stacking}/{source}/{value}: {drawn} drawn, {reported} reported"
                        );
                        assert_eq!(fit, reported == 0);
                        if circular && value == 0.0 {
                            assert_eq!((drawn, reported), (1, 3));
                            assert_eq!(
                                page.items
                                    .iter()
                                    .filter(|item| matches!(item, Item::Path { .. }))
                                    .count(),
                                1,
                                "zero slices have no wedge"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn chart_font_load_names_the_file_and_recovery() {
        let files = [std::path::PathBuf::from(
            "missing-chart-font-dir/unavailable.ttf",
        )];
        let mut fonts = ChartFonts::new(Some(&files));
        let error = fonts
            .store(&Document::default())
            .err()
            .expect("missing file");
        assert!(
            error.starts_with("chart_font_load:")
                && error.contains("unavailable.ttf")
                && error.contains("격리 글꼴 목록")
                && error.contains("교체"),
            "{error}"
        );
    }

    #[test]
    fn undersized_chart_picture_explains_how_to_make_room() {
        let data: ChartData =
            serde_json::from_str(r#"{"kind":"bar","series":[{"name":"A","values":[1]}]}"#).unwrap();
        let error = render_chart_png(
            &Document::default(),
            &data,
            40,
            40,
            &mut ChartFonts::new(Some(&[])),
        )
        .unwrap_err();
        assert!(
            error.starts_with("chart picture has no room for the plot")
                && ["width_mm", "height_mm", "제목", "범례"]
                    .iter()
                    .all(|term| error.contains(term)),
            "{error}"
        );
    }

    #[test]
    fn missing_chart_font_names_the_family_and_isolated_remedy() {
        let mut doc = Document::default();
        let _fixture = crate::fonts::tests::isolated_layout_font(&mut doc);
        let data: ChartData =
            serde_json::from_str(r#"{"kind":"bar","series":[{"name":"A","values":[1]}]}"#).unwrap();
        let error =
            render_chart_png(&doc, &data, 360, 180, &mut ChartFonts::new(Some(&[]))).unwrap_err();
        assert!(
            error.starts_with("chart_font_missing")
                && error.contains("HWP Layout Fixture")
                && error.contains("격리 글꼴 목록"),
            "{error}"
        );
    }

    #[test]
    fn percent_stack_keeps_both_marks_but_suppresses_one_label() {
        let parsed = serde_json::from_str::<ChartData>(
            r##"{
            "kind":"bar","legend":"none","stacking":"percent",
            "data_labels":{"show":true,"position":"center","number_format":"0%"},
            "axes":{"x":{"visible":false},"y":{"visible":false,"gridlines":false}},
            "series":[{"name":"A","values":[1],"point_colors":["#FF0000"],"point_labels":{"0":false}},
                      {"name":"B","values":[3],"color":"#00FF00"}]
        }"##,
        );
        assert!(parsed.is_ok(), "percent stack must deserialize: {parsed:?}");
        let data = parsed.unwrap();
        let mut doc = Document::default();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        let mut page = PageList {
            width_pt: 449.0,
            height_pt: 139.0,
            items: vec![],
        };
        draw(
            &doc,
            &mut fonts,
            &mut page,
            &mut RenderIssueAccumulator::new(),
            &data,
            false,
            [0., 0., 449., 139.],
        );
        let bars: Vec<_> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Rect { x, y, w, fill, .. } if *fill != 0xffffff => Some((*x, *y, *w, *fill)),
                _ => None,
            })
            .collect();
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].3, 0xff);
        assert_eq!(bars[1].3, 0xff00);
        assert_eq!(bars[0].1, bars[1].1);
        assert_eq!(bars[0].0 + bars[0].2, bars[1].0);
        assert_eq!((bars[0].2, bars[1].2), (100., 300.));
        assert_eq!(
            page.items
                .iter()
                .filter(|item| matches!(item, Item::Glyphs { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn percent_axis_defaults_to_percent_unless_formatted() {
        let mut doc = Document::default();
        let mut fonts = crate::fonts::tests::isolated_layout_font(&mut doc);
        for kind in ["bar", "column", "area"] {
            for (format, mid) in [(None, "50%"), (Some("0.00"), "0.50")] {
                let mut spec = serde_json::json!({
                    "kind":kind, "stacking":"percent", "legend":"none",
                    "axes":{"x":{"visible":false}},
                    "series":[{"name":"A","values":[1,2]}]
                });
                if let Some(code) = format {
                    spec["axes"]["y"] = serde_json::json!({"number_format":code});
                }
                let data: ChartData = serde_json::from_value(spec).unwrap();
                let mut page = PageList {
                    width_pt: 500.,
                    height_pt: 200.,
                    items: vec![],
                };
                draw(
                    &doc,
                    &mut fonts,
                    &mut page,
                    &mut RenderIssueAccumulator::new(),
                    &data,
                    false,
                    [0., 0., 500., 200.],
                );
                let ticks: Vec<_> = page
                    .items
                    .iter()
                    .filter_map(|item| match item {
                        Item::Glyphs { run, .. } => Some(run.text.as_str()),
                        _ => None,
                    })
                    .collect();
                assert!(ticks.contains(&mid), "{kind} {ticks:?}");
                if format.is_none() {
                    assert_eq!(ticks, ["0%", "25%", "50%", "75%", "100%"]);
                }
            }
        }
    }
}
