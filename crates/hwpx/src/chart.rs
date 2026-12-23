//! DrawingML chart parts (ECMA-376 Part 1, §21.2).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use hwp_model::{
    ChartAxes, ChartAxis, ChartData, ChartKind, ChartLabelPosition, ChartLabels, ChartLegend,
    ChartSeries, ChartStacking,
};
use quick_xml::{Reader, events::Event};

pub(crate) const MIME: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
pub(crate) const MAX_PART: usize = 2 * 1024 * 1024;

#[derive(Default)]
struct Element {
    name: String,
    attrs: BTreeMap<String, String>,
    text: String,
    children: Vec<Element>,
}

impl Element {
    fn get(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    fn val(&self, tag: &str) -> Option<&str> {
        self.get(tag)?.value("val")
    }

    fn flag(&self, tag: &str) -> Option<bool> {
        self.get(tag)
            .map(|v| !matches!(v.value("val"), Some("0" | "false" | "off")))
    }

    fn number_format(&self) -> Option<String> {
        // Keep imported charts renderable when a custom format is outside the supported subset.
        match self.get("numFmt")?.value("formatCode")? {
            code @ ("0" | "0.0" | "0.00" | "0%" | "0.0%" | "0.00%") => Some(code.to_owned()),
            _ => None,
        }
    }

    fn text_runs(&self, out: &mut String) {
        if self.name == "t" {
            out.push_str(&self.text);
        }
        for child in &self.children {
            child.text_runs(out);
        }
    }
}

fn tree(xml: &[u8]) -> Option<Element> {
    if xml.len() > MAX_PART {
        return None;
    }
    let mut reader = Reader::from_reader(xml);
    let mut stack = vec![Element::default()];
    loop {
        match reader.read_event().ok()? {
            event @ (Event::Start(_) | Event::Empty(_)) => {
                let (tag, empty) = match event {
                    Event::Start(tag) => (tag, false),
                    Event::Empty(tag) => (tag, true),
                    _ => unreachable!(),
                };
                if stack.len() >= 48 {
                    return None;
                }
                let name = tag.local_name();
                let node = Element {
                    name: name.as_ref().to_owned(),
                    attrs: tag
                        .attributes()
                        .map(|entry| {
                            let entry = entry.ok()?;
                            Some((
                                entry.key.local_name().as_ref().to_owned(),
                                quick_xml::escape::unescape(&entry.value).ok()?.into_owned(),
                            ))
                        })
                        .collect::<Option<_>>()?,
                    ..Element::default()
                };
                if empty {
                    stack.last_mut()?.children.push(node);
                } else {
                    stack.push(node);
                }
            }
            Event::End(_) => {
                let child = stack.pop()?;
                stack.last_mut()?.children.push(child);
            }
            Event::Text(text) => stack.last_mut()?.text.push_str(text.as_ref()),
            Event::CData(text) => stack.last_mut()?.text.push_str(text.as_ref()),
            Event::GeneralRef(reference) => {
                stack
                    .last_mut()?
                    .text
                    .push(crate::read::xml::resolve_entity(&reference)?);
            }
            Event::DocType(_) => return None,
            Event::Eof => {
                return (stack.len() == 1 && stack[0].children.len() == 1)
                    .then(|| stack[0].children.pop())
                    .flatten();
            }
            _ => (),
        }
    }
}

fn label(parent: &Element, key: &str) -> String {
    let mut out = String::new();
    if let Some(node) = parent.get(key) {
        node.text_runs(&mut out);
    }
    out
}

fn cache(node: &Element) -> Option<&Element> {
    for key in ["strLit", "numLit", "strCache", "numCache"] {
        if let Some(data) = node.get(key) {
            return Some(data);
        }
    }
    let reference = node.get("strRef").or_else(|| node.get("numRef"))?;
    reference
        .get("strCache")
        .or_else(|| reference.get("numCache"))
}

fn points(node: &Element) -> Option<Vec<String>> {
    let mut values = BTreeMap::new();
    for pt in &cache(node)?.children {
        if pt.name == "pt" {
            let i = pt.value("idx")?.parse::<usize>().ok()?;
            if i >= ChartData::MAX_POINTS || values.insert(i, pt.get("v")?.text.clone()).is_some() {
                return None;
            }
        }
    }
    if !values.keys().copied().eq(0..values.len()) {
        return None;
    }
    Some(values.into_values().collect())
}

fn numbers(node: &Element) -> Option<Vec<f64>> {
    points(node)?
        .iter()
        .map(|value| value.trim().parse().ok())
        .collect()
}

fn label_position(node: &Element) -> ChartLabelPosition {
    match node.val("dLblPos") {
        Some("inEnd" | "b") => ChartLabelPosition::InsideEnd,
        Some("ctr") => ChartLabelPosition::Center,
        _ => ChartLabelPosition::OutsideEnd,
    }
}

// Hangul saves a hidden point with delete=0 and showVal=0. Only an
// affirmative deletion overrides showVal. An absent value flag stays unset.
fn label_visibility(label: &Element) -> Option<bool> {
    if label.flag("delete") == Some(true) {
        Some(false)
    } else {
        label.flag("showVal")
    }
}

// Measured on clustered bars in Hangul 12.30.0 build 6589 (#934, comment
// 7975623952). A series dLbls replaces the chart style, even when empty.
// showVal must be explicit. A shown point takes the series format but not
// its position. Keep the shared style when mixed placements cannot be
// represented by the model's one style per series.
fn read_labels<'a>(
    node: &Element,
    points: impl Iterator<Item = &'a Element>,
) -> Option<ChartLabels> {
    let labels = node.get("dLbls")?;
    let mut style = ChartLabels {
        show: label_visibility(labels).unwrap_or(false),
        position: label_position(labels),
        number_format: labels.number_format(),
    };
    if !style.show && node.name == "ser" {
        let mut shown = points
            .filter(|child| label_visibility(child) == Some(true))
            .map(|point| {
                let format = if point.get("numFmt").is_some() {
                    point.number_format()
                } else {
                    style.number_format.clone()
                };
                (label_position(point), format)
            });
        if let Some(first) = shown.next()
            && shown.all(|point| point == first)
        {
            (style.position, style.number_format) = first;
        }
    }
    Some(style)
}

fn read_axis(axis: &Element, value_axis: bool) -> Option<ChartAxis> {
    let gridlines = axis.get("majorGridlines").is_some();
    let bound = |key| axis.get("scaling")?.val(key)?.parse::<f64>().ok();
    let options = ChartAxis {
        visible: axis.flag("delete").filter(|v| *v).map(|_| false),
        gridlines: (gridlines != (axis.val("axPos") == Some("l"))).then_some(gridlines),
        min: if value_axis { bound("min") } else { None },
        max: if value_axis { bound("max") } else { None },
        number_format: if value_axis {
            axis.number_format()
        } else {
            None
        },
    };
    (options != ChartAxis::default()).then_some(options)
}

fn read_colors(node: &Element, len: usize) -> Option<BTreeMap<usize, String>> {
    let mut colors = BTreeMap::new();
    for pt in node.children.iter().filter(|pt| pt.name == "dPt") {
        let index = pt.val("idx")?.parse::<usize>().ok()?;
        let Some(rgb) = pt
            .get("spPr")
            .and_then(|p| p.get("solidFill"))
            .and_then(|f| f.val("srgbClr"))
        else {
            continue;
        };
        if rgb.len() != 6 || !rgb.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if index >= len || colors.insert(index, format!("#{rgb}")).is_some() {
            return None;
        }
    }
    (!colors.is_empty()).then_some(colors)
}

/// Axis definitions may appear in either order. The group's axId references
/// select the pair. Category charts keep the category as logical X even for
/// horizontal bars. Scatter uses two value axes, so axPos determines direction.
/// Leave missing or ambiguous roles unset instead of guessing from XML order.
fn plot_axes<'a>(
    plot: &'a Element,
    group: &Element,
    kind: ChartKind,
) -> (Option<&'a Element>, Option<&'a Element>) {
    if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
        return (None, None);
    }
    let mut ids = group
        .children
        .iter()
        .filter(|e| e.name == "axId")
        .filter_map(|e| e.value("val"));
    let pair = [ids.next(), ids.next()];
    let mut x = None;
    let mut y = None;
    for axis in &plot.children {
        let slot = match (kind, axis.name.as_str()) {
            (ChartKind::Scatter, "valAx") => match axis.val("axPos") {
                Some("b" | "t") => &mut x,
                Some("l" | "r") => &mut y,
                _ => continue,
            },
            (ChartKind::Scatter, _) => continue,
            (_, "catAx") => &mut x,
            (_, "valAx") => &mut y,
            _ => continue,
        };
        if pair[0].is_some() && !axis.val("axId").is_some_and(|id| pair.contains(&Some(id))) {
            continue;
        }
        if slot.replace(axis).is_some() {
            return (None, None);
        }
    }
    (x, y)
}

/// Optional DrawingML styles have a wider domain than DocumentSpec. Try one
/// group against the same authoring rules and roll back only that group.
fn try_style<T>(data: &mut ChartData, field: impl Fn(&mut ChartData) -> &mut T, value: T) {
    let previous = std::mem::replace(field(data), value);
    if data.validate().is_err() {
        *field(data) = previous;
    }
}

// Retain only uniquely addressed points, including when inferring shared
// placement. A third occurrence cannot restore a duplicate.
fn indexed_labels(node: &Element, len: usize) -> BTreeMap<usize, &Element> {
    let mut unique = BTreeMap::new();
    if let Some(labels) = node.get("dLbls") {
        for point in labels.children.iter().filter(|child| child.name == "dLbl") {
            if let Some(index) = point.val("idx").and_then(|v| v.parse::<usize>().ok())
                && index < len
            {
                unique
                    .entry(index)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(point));
            }
        }
    }
    unique
        .into_iter()
        .filter_map(|(i, point)| Some((i, point?)))
        .collect()
}

fn import_series_style(data: &mut ChartData, index: usize, node: &Element) {
    let len = data.series[index].values.len();
    // The complete series palette must be known before filling sparse colors.
    if let Some(mut colors) = read_colors(node, len) {
        let values = (0..len)
            .map(|point| {
                colors
                    .remove(&point)
                    .unwrap_or_else(|| format!("#{}", rgb_hex(data.point_color(index, point))))
            })
            .collect();
        try_style(data, |d| &mut d.series[index].point_colors, values);
    }
    let points = indexed_labels(node, len);
    if let Some(labels) = read_labels(node, points.values().copied()) {
        try_style(data, |d| &mut d.series[index].data_labels, Some(labels));
    }
    if !points.is_empty() {
        let overrides = points
            .into_iter()
            .filter_map(|(i, p)| label_visibility(p).map(|v| (i, v)))
            .collect();
        try_style(data, |d| &mut d.series[index].point_labels, overrides);
    }
}

/// Read the core chart or return None if its data cannot be represented.
/// Ignore plot axes on pie and doughnut charts. Omit each chart or axis title
/// exceeding ChartData::MAX_LABEL_CHARS and each invalid series color independently.
/// Unsupported styling is omitted independently. In particular, unsupported
/// groupings render as unstacked series. The original XML is retained separately.
/// The flag is `hwp_model::Chart::reversed_categories`.
pub(crate) fn parse(xml: &[u8]) -> Option<(ChartData, bool)> {
    let root = tree(xml)?;
    if root.name != "chartSpace" {
        return None;
    }
    let chart = root.get("chart")?;
    let plot = chart.get("plotArea")?;
    let mut plots = plot
        .children
        .iter()
        .filter(|node| node.name.ends_with("Chart"));
    let series_root = plots.next()?;
    if plots.next().is_some() {
        return None;
    }
    let kind = match series_root.name.as_str() {
        "barChart" => match series_root.get("barDir")?.value("val")? {
            "bar" => ChartKind::Bar,
            "col" => ChartKind::Column,
            _ => return None,
        },
        "lineChart" => ChartKind::Line,
        "pieChart" => ChartKind::Pie,
        "doughnutChart" => ChartKind::Doughnut,
        "areaChart" => ChartKind::Area,
        "scatterChart" => ChartKind::Scatter,
        _ => return None,
    };
    let mut categories = Vec::new();
    let mut series_nodes = Vec::new();
    let mut series = Vec::new();
    for node in series_root
        .children
        .iter()
        .filter(|node| node.name == "ser")
    {
        if series.len() == ChartData::MAX_SERIES {
            return None;
        }
        let (values, x_values) = if kind == ChartKind::Scatter {
            (numbers(node.get("yVal")?)?, numbers(node.get("xVal")?)?)
        } else {
            if let Some(cat) = node.get("cat") {
                let labels = points(cat)?;
                if !categories.is_empty() && categories != labels {
                    return None;
                }
                categories = labels;
            }
            (numbers(node.get("val")?)?, Vec::new())
        };
        let name = node
            .get("tx")
            .and_then(|tx| {
                tx.get("v")
                    .map(|v| v.text.clone())
                    .or_else(|| points(tx)?.into_iter().next())
            })
            .unwrap_or_default();
        series_nodes.push(node);
        series.push(ChartSeries {
            point_colors: Vec::new(),
            data_labels: None,
            point_labels: BTreeMap::new(),
            name,
            values,
            x_values,
            color: None,
        });
    }
    let legend = match chart
        .get("legend")
        .and_then(|legend| legend.get("legendPos"))
        .and_then(|position| position.value("val"))
    {
        Some("t") => ChartLegend::Top,
        Some("l") => ChartLegend::Left,
        Some("r" | "tr") => ChartLegend::Right,
        Some(_) => ChartLegend::Bottom,
        None if chart.get("legend").is_some() => ChartLegend::Right,
        None => ChartLegend::None,
    };
    let (x_axis, y_axis) = plot_axes(plot, series_root, kind);
    let reversed = kind == ChartKind::Bar
        && x_axis
            .and_then(|axis| axis.get("scaling")?.val("orientation"))
            .is_some_and(|orientation| orientation == "maxMin");
    let mut result = ChartData {
        stacking: ChartStacking::None,
        gap_width_percent: None,
        data_labels: None,
        axes: None,
        kind,
        title: String::new(),
        categories,
        series,
        legend,
        x_label: String::new(),
        y_label: String::new(),
    };
    result.validate().ok()?;

    try_style(&mut result, |d| &mut d.title, label(chart, "title"));
    if let Some(axis) = x_axis {
        try_style(&mut result, |d| &mut d.x_label, label(axis, "title"));
    }
    if let Some(axis) = y_axis {
        try_style(&mut result, |d| &mut d.y_label, label(axis, "title"));
    }
    // Resolve the entire palette before importing sparse point colors.
    for (index, node) in series_nodes.iter().enumerate() {
        if let Some(color) = node.get("spPr").and_then(|style| {
            let fill = style
                .get("solidFill")
                .or_else(|| style.get("ln")?.get("solidFill"))?;
            Some(format!("#{}", fill.get("srgbClr")?.value("val")?))
        }) {
            try_style(&mut result, |d| &mut d.series[index].color, Some(color));
        }
    }
    let stacking = match series_root.val("grouping") {
        Some("stacked") => ChartStacking::Stacked,
        Some("percentStacked") => ChartStacking::Percent,
        _ => ChartStacking::None,
    };
    if stacking != ChartStacking::None {
        try_style(&mut result, |d| &mut d.stacking, stacking);
    }
    if let Some(width) = series_root
        .val("gapWidth")
        .and_then(|v| v.trim_end_matches('%').parse().ok())
    {
        try_style(&mut result, |d| &mut d.gap_width_percent, Some(width));
    }
    if let Some(labels) = read_labels(series_root, std::iter::empty()) {
        try_style(&mut result, |d| &mut d.data_labels, Some(labels));
    }
    if let Some(x) = x_axis.and_then(|axis| read_axis(axis, false)) {
        try_style(
            &mut result,
            |d| &mut d.axes,
            Some(ChartAxes {
                x: Some(x),
                y: None,
            }),
        );
    }
    if let Some(y) = y_axis.and_then(|axis| read_axis(axis, true)) {
        let mut axes = result.axes.clone().unwrap_or_default();
        axes.y = Some(y);
        try_style(&mut result, |d| &mut d.axes, Some(axes));
    }
    for (index, node) in series_nodes.into_iter().enumerate() {
        import_series_style(&mut result, index, node);
    }
    result.canonicalize_options();
    Some((result, reversed))
}

fn title(out: &mut String, text: &str) {
    if !text.is_empty() {
        let text = crate::write::templates::esc(text);
        let _ = write!(
            out,
            "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>"
        );
    }
}

fn write_points(out: &mut String, tag: &str, numeric: bool, values: &[String]) {
    let lit = if numeric { "numLit" } else { "strLit" };
    let _ = write!(out, "<c:{tag}><c:{lit}>");
    if numeric {
        out.push_str("<c:formatCode>General</c:formatCode>");
    }
    let _ = write!(out, "<c:ptCount val=\"{}\"/>", values.len());
    for (i, value) in values.iter().enumerate() {
        let _ = write!(
            out,
            "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
            crate::write::templates::esc(value)
        );
    }
    let _ = write!(out, "</c:{lit}></c:{tag}>");
}

fn rgb_hex(c: u32) -> String {
    format!(
        "{:02X}{:02X}{:02X}",
        c & 255,
        (c >> 8) & 255,
        (c >> 16) & 255
    )
}

fn number_format(out: &mut String, code: Option<&str>) {
    if let Some(code) = code {
        let code = crate::write::templates::esc(code);
        let _ = write!(out, r#"<c:numFmt formatCode="{code}" sourceLinked="0"/>"#);
    }
}

fn write_label_style(out: &mut String, data: &ChartData, style: Option<&ChartLabels>, point: bool) {
    let format = style.and_then(|l| l.number_format.as_deref());
    number_format(out, format.or(point.then_some("General")));
    // MS-OI29500 §2.1.1456: area and doughnut use automatic center.
    // Give point-only overrides the same placement as the preview.
    if !matches!(data.kind, ChartKind::Area | ChartKind::Doughnut) {
        let position = data.label_position(style);
        let marker = matches!(data.kind, ChartKind::Line | ChartKind::Scatter);
        let value = match position {
            ChartLabelPosition::OutsideEnd if marker => "t",
            ChartLabelPosition::InsideEnd if marker => "b",
            ChartLabelPosition::OutsideEnd => "outEnd",
            ChartLabelPosition::InsideEnd => "inEnd",
            ChartLabelPosition::Center => "ctr",
        };
        let _ = write!(out, r#"<c:dLblPos val="{value}"/>"#);
    }
}

// DrawingML CT_DLbls orders individual overrides before the shared defaults.
fn write_labels(
    out: &mut String,
    data: &ChartData,
    labels: Option<&ChartLabels>,
    points: &BTreeMap<usize, bool>,
) {
    if labels.is_none() && points.is_empty() {
        return;
    }
    // Hangul needs the effective visibility on the series and explicit
    // formatting and placement on shown points (#934, comment 7975623952).
    let style = labels.or(data.data_labels.as_ref());
    out.push_str("<c:dLbls>");
    for (index, show) in points {
        let _ = write!(out, r#"<c:dLbl><c:idx val="{index}"/>"#);
        if *show {
            write_label_style(out, data, style, true);
            out.push_str(r#"<c:showVal val="1"/>"#);
        } else {
            out.push_str(r#"<c:delete val="1"/>"#);
        }
        out.push_str("</c:dLbl>");
    }
    write_label_style(out, data, style, false);
    let show = u8::from(style.is_some_and(|l| l.show));
    let _ = write!(out, r#"<c:showVal val="{show}"/>"#);
    out.push_str("</c:dLbls>");
}

fn axis(
    out: &mut String,
    tag: &str,
    [id, cross]: [u32; 2],
    pos: &str,
    text: &str,
    options: Option<&ChartAxis>,
    reversed: bool,
) {
    let orientation = if reversed { "maxMin" } else { "minMax" };
    let _ = write!(
        out,
        r#"<c:{tag}><c:axId val="{id}"/><c:scaling><c:orientation val="{orientation}"/>"#
    );
    if let Some(max) = options.and_then(|v| v.max) {
        let _ = write!(out, r#"<c:max val="{max}"/>"#);
    }
    if let Some(min) = options.and_then(|v| v.min) {
        let _ = write!(out, r#"<c:min val="{min}"/>"#);
    }
    let delete = u8::from(options.and_then(|v| v.visible) == Some(false));
    let _ = write!(
        out,
        r#"</c:scaling><c:delete val="{delete}"/><c:axPos val="{pos}"/>"#
    );
    if options.and_then(|v| v.gridlines).unwrap_or(pos == "l") {
        out.push_str("<c:majorGridlines/>");
    }
    title(out, text);
    number_format(out, options.and_then(|v| v.number_format.as_deref()));
    let _ = write!(
        out,
        "<c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{cross}\"/><c:crosses val=\"autoZero\"/>"
    );
    if tag == "catAx" {
        out.push_str("<c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/>");
    } else {
        out.push_str("<c:crossBetween val=\"between\"/>");
    }
    let _ = write!(out, "</c:{tag}>");
}

/// `reversed` is `hwp_model::Chart::reversed_categories`; only a bar chart uses it.
pub(crate) fn write(data: &ChartData, reversed: bool) -> Vec<u8> {
    use ChartKind::*;
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart>"#,
    );
    title(&mut out, &data.title);
    out.push_str("<c:plotArea><c:layout/>");
    let (tag, prelude) = match data.kind {
        Column => ("barChart", r#"<c:barDir val="col"/>"#),
        Bar => ("barChart", r#"<c:barDir val="bar"/>"#),
        Line => ("lineChart", ""),
        Area => ("areaChart", ""),
        Pie => ("pieChart", r#"<c:varyColors val="1"/>"#),
        Doughnut => ("doughnutChart", r#"<c:varyColors val="1"/>"#),
        Scatter => ("scatterChart", r#"<c:scatterStyle val="marker"/>"#),
    };
    let _ = write!(out, "<c:{tag}>{prelude}");
    if matches!(data.kind, Bar | Column | Area | Line) {
        let group = match data.stacking {
            ChartStacking::Percent => "percentStacked",
            ChartStacking::Stacked => "stacked",
            ChartStacking::None if matches!(data.kind, Bar | Column) => "clustered",
            ChartStacking::None => "standard",
        };
        let _ = write!(out, r#"<c:grouping val="{group}"/>"#);
    }
    for (index, series) in data.series.iter().enumerate() {
        let name = crate::write::templates::esc(&series.name);
        let _ = write!(
            out,
            "<c:ser><c:idx val=\"{index}\"/><c:order val=\"{index}\"/><c:tx><c:v>{name}</c:v></c:tx>"
        );
        if let Some(color) = series
            .color
            .as_deref()
            .and_then(|color| color.strip_prefix('#'))
        {
            let fill = format!(r#"<a:solidFill><a:srgbClr val="{color}"/></a:solidFill>"#);
            match data.kind {
                // Measured on Hancom Office macOS at 59f1ee13: this pen colors a
                // line and a scatter stroke, and this point style colors the
                // markers; each kind was missing the other half. Unverified there:
                // whether the exact width, dash and symbol values are required.
                Line | Scatter => {
                    let _ = write!(
                        out,
                        r#"<c:spPr><a:ln w="28575" cap="flat" cmpd="sng" algn="ctr">{fill}<a:prstDash val="solid"/><a:round/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="7"/><c:spPr>{fill}<a:ln w="28575">{fill}</a:ln></c:spPr></c:marker>"#
                    );
                }
                _ => {
                    let _ = write!(out, "<c:spPr>{fill}</c:spPr>");
                }
            }
        }
        if !series.point_colors.is_empty() || matches!(data.kind, Pie | Doughnut) {
            for i in 0..series.values.len() {
                let rgb = series
                    .point_colors
                    .get(i)
                    .and_then(|c| c.strip_prefix('#'))
                    .map_or_else(|| rgb_hex(data.display_color(i)), str::to_owned);
                let _ = write!(
                    out,
                    r#"<c:dPt><c:idx val="{i}"/><c:spPr><a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill></c:spPr></c:dPt>"#
                );
            }
        }
        write_labels(
            &mut out,
            data,
            series.data_labels.as_ref(),
            &series.point_labels,
        );
        let values = series
            .values
            .iter()
            .map(|value| format!("{value:e}"))
            .collect::<Vec<_>>();
        if data.kind == Scatter {
            let xs = if series.x_values.is_empty() {
                (1..=series.values.len())
                    .map(|value| format!("{:e}", value as f64))
                    .collect()
            } else {
                series
                    .x_values
                    .iter()
                    .map(|value| format!("{value:e}"))
                    .collect::<Vec<_>>()
            };
            write_points(&mut out, "xVal", true, &xs);
            write_points(&mut out, "yVal", true, &values);
        } else {
            if !data.categories.is_empty() {
                write_points(&mut out, "cat", false, &data.categories);
            }
            write_points(&mut out, "val", true, &values);
        }
        out.push_str("</c:ser>");
    }
    write_labels(&mut out, data, data.data_labels.as_ref(), &BTreeMap::new());
    if let Some(width) = data.gap_width_percent {
        let _ = write!(out, r#"<c:gapWidth val="{width}"/>"#);
    }
    if matches!(data.kind, Bar | Column) && data.stacking != ChartStacking::None {
        out.push_str(r#"<c:overlap val="100"/>"#);
    }
    if !matches!(data.kind, Pie | Doughnut) {
        out.push_str(r#"<c:axId val="1"/><c:axId val="2"/>"#);
    } else if data.kind == Doughnut {
        out.push_str(r#"<c:holeSize val="55"/>"#);
    }
    let _ = write!(out, "</c:{tag}>");
    if !matches!(data.kind, Pie | Doughnut) {
        let (x, y) = if data.kind == Bar {
            ("l", "b")
        } else {
            ("b", "l")
        };
        let x_tag = if data.kind == Scatter {
            "valAx"
        } else {
            "catAx"
        };
        axis(
            &mut out,
            x_tag,
            [1, 2],
            x,
            &data.x_label,
            data.axes.as_ref().and_then(|axes| axes.x.as_ref()),
            reversed && data.kind == Bar,
        );
        axis(
            &mut out,
            "valAx",
            [2, 1],
            y,
            &data.y_label,
            data.axes.as_ref().and_then(|axes| axes.y.as_ref()),
            false,
        );
    }
    out.push_str("</c:plotArea>");
    let pos = match data.legend {
        ChartLegend::Top => "t",
        ChartLegend::Bottom => "b",
        ChartLegend::Left => "l",
        ChartLegend::Right => "r",
        ChartLegend::None => "",
    };
    if !pos.is_empty() {
        let _ = write!(
            out,
            "<c:legend><c:legendPos val=\"{pos}\"/><c:overlay val=\"0\"/></c:legend>"
        );
    }
    out.push_str(
        "<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>",
    );
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(xml: &[u8]) -> Option<ChartData> {
        super::parse(xml).map(|(data, _)| data)
    }

    fn write(data: &ChartData) -> Vec<u8> {
        super::write(data, false)
    }

    /// #938: a rewritten bar chart keeps its category order, and only a bar chart has one.
    #[test]
    fn reversed_categories_survive_a_rewrite_for_bar_charts_only() {
        for kind in [
            ChartKind::Bar,
            ChartKind::Column,
            ChartKind::Line,
            ChartKind::Area,
        ] {
            let source = br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="bar"/><c:ser><c:cat><c:strLit><c:pt idx="0"><c:v>A</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
            let mut data = parse(source).unwrap();
            data.kind = kind;
            data = parse(&write(&data)).unwrap();
            let xml = super::write(&data, true);
            let bar = kind == ChartKind::Bar;
            assert_eq!(super::parse(&xml), Some((data.clone(), bar)), "{kind:?}");
            assert_eq!(xml == write(&data), !bar, "{kind:?}");
            let text = String::from_utf8(xml).unwrap();
            assert_eq!(text.matches("maxMin").count(), usize::from(bar));
            // Swap the two axes of the bar chart, reverse both axes of the others.
            let other = text
                .replace("maxMin", "first")
                .replace("minMax", "maxMin")
                .replace("first", "minMax");
            assert!(!super::parse(other.as_bytes()).unwrap().1, "{kind:?}");
        }
    }

    #[test]
    fn sparse_point_colors_preserve_indexes_and_default_fills() {
        for kind in ["pieChart", "barChart"] {
            let direction = if kind == "barChart" {
                r#"<c:barDir val="bar"/>"#
            } else {
                ""
            };
            let xml = format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:{kind}>{direction}<c:ser>
            <c:spPr><a:solidFill><a:srgbClr val="123456"/></a:solidFill></c:spPr>
            <c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></c:spPr></c:dPt>
            <c:val><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt><c:pt idx="1"><c:v>2</c:v></c:pt><c:pt idx="2"><c:v>3</c:v></c:pt></c:numLit></c:val>
            </c:ser></c:{kind}></c:plotArea></c:chart></c:chartSpace>"#
            );
            let data = parse(xml.as_bytes()).unwrap();
            assert_eq!(data.point_color(0, 1), 0xefcdab, "{kind} override");
            assert_eq!(data.point_color(0, 0), 0x563412);
            assert_eq!(
                data.point_color(0, 2),
                data.display_color(if kind == "pieChart" { 2 } else { 0 })
            );
            assert_eq!(parse(&write(&data)), Some(data));
        }
    }

    #[test]
    fn malformed_caches_and_excess_depth_are_unrepresentable() {
        let series = r#"<c:ser><c:val><c:numLit><c:pt idx="0"><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser>"#;
        let make = |serial: &str| {
            format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:lineChart>{serial}</c:lineChart></c:plotArea></c:chart></c:chartSpace>"#
            )
        };
        assert!(parse(make(series).as_bytes()).is_some());
        assert!(parse(make(&series.repeat(33)).as_bytes()).is_none());
        assert!(parse(make(&series.replace("idx=\"0\"", "idx=\"1\"")).as_bytes()).is_none());
        assert!(
            parse(
                make(&series.replace(
                    "</c:numLit>",
                    r#"<c:pt idx="0"><c:v>2</c:v></c:pt></c:numLit>"#
                ))
                .as_bytes()
            )
            .is_none()
        );
        assert!(parse(make(&series.replace(">1<", ">NaN<")).as_bytes()).is_none());
        let extension = |depth: usize| {
            make(series).replace(
                "</c:chartSpace>",
                &format!(
                    "<c:extLst>{}{}</c:extLst></c:chartSpace>",
                    "<e>".repeat(depth),
                    "</e>".repeat(depth)
                ),
            )
        };
        assert!(parse(extension(2).as_bytes()).is_some());
        assert!(parse(extension(48).as_bytes()).is_none());
    }

    #[test]
    fn all_supported_parts_reparse() {
        for kind in [
            ChartKind::Bar,
            ChartKind::Column,
            ChartKind::Line,
            ChartKind::Pie,
            ChartKind::Doughnut,
            ChartKind::Area,
            ChartKind::Scatter,
        ] {
            let scatter = kind == ChartKind::Scatter;
            let data = ChartData {
                stacking: ChartStacking::None,
                axes: None,
                data_labels: None,
                gap_width_percent: None,
                kind,
                title: "A & B".into(),
                categories: if scatter {
                    Vec::new()
                } else {
                    vec!["One".into(), "Two".into()]
                },
                series: vec![ChartSeries {
                    point_colors: Vec::new(),
                    point_labels: BTreeMap::new(),
                    data_labels: None,
                    name: "Series".into(),
                    values: vec![2.0, 3.5],
                    x_values: if scatter { vec![-1.0, 2.0] } else { Vec::new() },
                    color: Some("#123456".into()),
                }],
                legend: ChartLegend::Right,
                x_label: String::new(),
                y_label: String::new(),
            };
            assert_eq!(parse(&write(&data)), Some(data));
        }
    }

    #[test]
    fn line_and_scatter_series_colors_use_line_fill() {
        let chart = |kind| ChartData {
            stacking: ChartStacking::None,
            axes: None,
            data_labels: None,
            gap_width_percent: None,
            kind,
            title: String::new(),
            categories: Vec::new(),
            series: vec![ChartSeries {
                point_colors: Vec::new(),
                point_labels: BTreeMap::new(),
                data_labels: None,
                name: "S".into(),
                values: vec![1.0, 2.0],
                x_values: if kind == ChartKind::Scatter {
                    vec![1.0, 2.0]
                } else {
                    Vec::new()
                },
                color: Some("#173F73".into()),
            }],
            legend: ChartLegend::None,
            x_label: String::new(),
            y_label: String::new(),
        };
        let fill = r#"<a:solidFill><a:srgbClr val="173F73"/></a:solidFill>"#;
        let block = format!(
            r#"<c:spPr><a:ln w="28575" cap="flat" cmpd="sng" algn="ctr">{fill}<a:prstDash val="solid"/><a:round/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="7"/><c:spPr>{fill}<a:ln w="28575">{fill}</a:ln></c:spPr></c:marker>"#
        );
        for kind in [ChartKind::Line, ChartKind::Scatter] {
            let xml = String::from_utf8(write(&chart(kind))).unwrap();
            assert!(xml.contains(&block), "{xml}");
        }
        let area = String::from_utf8(write(&chart(ChartKind::Area))).unwrap();
        assert!(area.contains(&format!("<c:spPr>{fill}</c:spPr>")), "{area}");
        assert!(!area.contains("<a:ln"), "{area}");
    }

    fn measured_bar(shared: &str, chart: &str) -> ChartData {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart">
            <c:chart><c:plotArea><c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/>
            <c:ser><c:idx val="0"/><c:order val="0"/>{shared}
            <c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>20.5</c:v></c:pt>
            <c:pt idx="1"><c:v>40.5</c:v></c:pt></c:numLit></c:val>
            </c:ser>{chart}</c:barChart></c:plotArea></c:chart></c:chartSpace>"#
        );
        parse(xml.as_bytes()).unwrap()
    }

    fn check_reversed_axes(kind: ChartKind) {
        let mut data = measured_bar("", "");
        data.kind = kind;
        if kind == ChartKind::Scatter {
            data.categories.clear();
            data.series[0].x_values = vec![1., 2.];
        }
        data.x_label = "Sample".into();
        data.y_label = "Rate".into();
        data.axes = Some(ChartAxes {
            x: Some(ChartAxis {
                visible: Some(false),
                ..Default::default()
            }),
            y: Some(ChartAxis {
                min: Some(-5.),
                max: Some(55.),
                number_format: Some("0.00".into()),
                ..Default::default()
            }),
        });
        let original = String::from_utf8(write(&data)).unwrap();
        let (prefix, axes) = original.rsplit_once("Chart>").unwrap();
        let (axes, suffix) = axes.split_once("</c:plotArea>").unwrap();
        let second = axes.rfind("<c:valAx>").unwrap();
        let (x, y) = axes.split_at(second);
        let check = |elements: &str| {
            let xml = format!("{prefix}Chart>{elements}</c:plotArea>{suffix}");
            let parsed = parse(xml.as_bytes()).unwrap();
            assert_eq!(
                (&parsed.axes, &parsed.x_label, &parsed.y_label),
                (&data.axes, &data.x_label, &data.y_label)
            );
            assert_eq!(write(&parsed), original.as_bytes());
        };
        check(&format!("{y}{x}"));
        if kind == ChartKind::Scatter {
            let unused = x
                .replace(r#"val="1""#, r#"val="99""#)
                .replace("Sample", "Unused");
            check(&format!("{unused}{y}{x}"));
        }
    }

    #[test]
    fn reversed_bar_axes_keep_titles_and_options() {
        check_reversed_axes(ChartKind::Bar);
    }

    #[test]
    fn reversed_scatter_axes_keep_titles_and_options() {
        check_reversed_axes(ChartKind::Scatter);
    }

    #[test]
    fn unsupported_styles_do_not_hide_chart_data() {
        let duplicate = r#"<c:dLbl><c:idx val="0"/><c:delete val="1"/></c:dLbl><c:dLbl><c:idx val="0"/><c:showVal val="1"/></c:dLbl>"#;
        let outside = r#"<c:dLbl><c:idx val="2"/><c:showVal val="1"/></c:dLbl>"#;
        let missing = r#"<c:dLbl><c:delete val="1"/></c:dLbl>"#;
        let fill = r#"<c:dPt><c:idx val="0"/><c:spPr><a:solidFill><a:srgbClr val="AABBCC"/></a:solidFill></c:spPr></c:dPt>"#;
        let mut opaque = Vec::new();
        for (case, tag, grouping, first, point, gap, bad_axis) in [
            ("line", "lineChart", "stacked", 3, "", None, false),
            (
                "percent line",
                "lineChart",
                "percentStacked",
                3,
                "",
                None,
                false,
            ),
            (
                "negative",
                "barChart",
                "percentStacked",
                -1,
                "",
                Some(80),
                false,
            ),
            ("zero", "barChart", "percentStacked", 0, "", Some(80), false),
            ("area fill", "areaChart", "standard", 3, "", None, false),
            (
                "duplicate",
                "barChart",
                "stacked",
                3,
                duplicate,
                Some(80),
                false,
            ),
            (
                "outside",
                "barChart",
                "stacked",
                3,
                outside,
                Some(80),
                false,
            ),
            (
                "missing",
                "barChart",
                "stacked",
                3,
                missing,
                Some(80),
                false,
            ),
            ("bounds", "barChart", "stacked", 3, "", Some(80), true),
            ("gap", "barChart", "stacked", 3, "", Some(600), false),
            ("pie axis", "pieChart", "", 3, "", None, false),
            (
                "combined",
                "barChart",
                "percentStacked",
                -1,
                duplicate,
                Some(600),
                true,
            ),
        ] {
            let mut options = String::new();
            if tag == "barChart" {
                options.push_str(r#"<c:barDir val="col"/>"#);
            }
            if !grouping.is_empty() {
                write!(options, r#"<c:grouping val="{grouping}"/>"#).unwrap();
            }
            let width = gap.map_or_else(String::new, |v| format!(r#"<c:gapWidth val="{v}"/>"#));
            let axes = if tag == "pieChart" {
                r#"<c:valAx><c:delete val="1"/></c:valAx>"#.to_owned()
            } else {
                let min = if bad_axis { 50 } else { -5 };
                format!(
                    r#"<c:catAx><c:delete val="1"/></c:catAx><c:valAx><c:scaling><c:min val="{min}"/><c:max val="50"/></c:scaling><c:title><a:t>Rate</a:t></c:title></c:valAx>"#
                )
            };
            let xml = format!(
                r#"<c:chartSpace><c:chart><c:plotArea><c:{tag}>{options}
                <c:ser><c:tx><c:v>Count</c:v></c:tx>{fill}
                <c:dLbls>{point}<c:dLbl><c:idx val="1"/><c:delete val="1"/></c:dLbl><c:showVal val="1"/></c:dLbls>
                <c:val><c:numLit><c:pt idx="0"><c:v>{first}</c:v></c:pt><c:pt idx="1"><c:v>7</c:v></c:pt></c:numLit></c:val>
                </c:ser><c:dLbls><c:showVal val="0"/></c:dLbls>{width}</c:{tag}>{axes}</c:plotArea>
                <c:legend><c:legendPos val="t"/></c:legend></c:chart></c:chartSpace>"#
            );
            let Some(data) = parse(xml.as_bytes()) else {
                opaque.push(case);
                continue;
            };
            let series = &data.series[0];
            assert_eq!(series.name, "Count", "{case}");
            assert_eq!(series.values, [f64::from(first), 7.], "{case}");
            assert_eq!(data.legend, ChartLegend::Top, "{case}");
            assert_eq!(
                data.stacking == ChartStacking::Stacked,
                tag == "barChart" && grouping == "stacked",
                "{case}"
            );
            assert_ne!(data.stacking, ChartStacking::Percent, "{case}");
            assert_eq!(data.gap_width_percent, gap.filter(|&v| v <= 500), "{case}");
            assert!(!data.data_labels.unwrap().show, "{case}");
            assert!(series.data_labels.as_ref().unwrap().show, "{case}");
            assert_eq!(series.point_labels, BTreeMap::from([(1, false)]), "{case}");
            if tag == "areaChart" {
                assert!(series.point_colors.is_empty(), "{case}");
            } else {
                assert_eq!(series.point_colors[0], "#AABBCC", "{case}");
            }
            if tag == "pieChart" {
                assert!(data.axes.is_none(), "{case}");
            } else {
                assert_eq!(data.y_label, "Rate", "{case}");
                let axes = data.axes.unwrap();
                assert_eq!(axes.x.unwrap().visible, Some(false), "{case}");
                assert_eq!(
                    axes.y.and_then(|y| y.max),
                    (!bad_axis).then_some(50.),
                    "{case}"
                );
            }
        }
        assert!(opaque.is_empty(), "lost readable charts: {opaque:?}");
    }

    #[test]
    fn point_deletion_and_value_visibility_after_hangul_save() {
        for (flags, expected) in [
            (r#"<c:delete val="0"/><c:showVal val="0"/>"#, Some(false)),
            (r#"<c:delete val="0"/><c:showVal val="1"/>"#, Some(true)),
            (r#"<c:delete val="1"/>"#, Some(false)),
            (r#"<c:delete val="1"/><c:showVal val="1"/>"#, Some(false)),
            (r#"<c:delete val="0"/>"#, None),
        ] {
            let labels = format!(
                r#"<c:dLbls><c:dLbl><c:idx val="0"/>{flags}</c:dLbl><c:showVal val="1"/></c:dLbls>"#
            );
            let data = measured_bar(&labels, "");
            assert_eq!(
                data.series[0].point_labels.get(&0).copied(),
                expected,
                "{flags}"
            );
            let saved = parse(&write(&data)).unwrap();
            assert!(saved.series[0].data_labels.as_ref().unwrap().show);
            assert_eq!(
                saved.series[0].point_labels.get(&0).copied(),
                expected,
                "{flags}"
            );
        }
    }

    #[test]
    fn measured_series_label_visibility_is_independent_of_chart_style() {
        let chart = r#"<c:dLbls><c:numFmt formatCode="0.00"/><c:dLblPos val="ctr"/><c:showVal val="1"/></c:dLbls>"#;
        for (content, show, position, format) in [
            (
                r#"<c:showVal val="1"/>"#,
                true,
                ChartLabelPosition::OutsideEnd,
                None,
            ),
            (
                r#"<c:dLblPos val="inEnd"/>"#,
                false,
                ChartLabelPosition::InsideEnd,
                None,
            ),
            (
                r#"<c:numFmt formatCode="0.00"/>"#,
                false,
                ChartLabelPosition::OutsideEnd,
                Some("0.00"),
            ),
            ("", false, ChartLabelPosition::OutsideEnd, None),
        ] {
            let data = measured_bar(&format!("<c:dLbls>{content}</c:dLbls>"), chart);
            assert_eq!(
                data.series[0].data_labels,
                Some(ChartLabels {
                    show,
                    position,
                    number_format: format.map(str::to_owned),
                }),
                "{content}"
            );
            assert_eq!(parse(&write(&data)), Some(data));
        }
        assert_eq!(measured_bar("", chart).series[0].data_labels, None);
    }

    #[test]
    fn measured_point_uses_series_format_but_not_series_position() {
        let point = r#"<c:dLbl><c:idx val="0"/><c:showVal val="1"/></c:dLbl>"#;
        for (shared, chart, format) in [
            (
                r#"<c:dLblPos val="inEnd"/>"#,
                r#"<c:dLbls><c:numFmt formatCode="0.00"/><c:dLblPos val="ctr"/><c:showVal val="1"/></c:dLbls>"#,
                None,
            ),
            (
                r#"<c:numFmt formatCode="0.00"/><c:dLblPos val="ctr"/>"#,
                "",
                Some("0.00"),
            ),
        ] {
            let data = measured_bar(&format!("<c:dLbls>{point}{shared}</c:dLbls>"), chart);
            let series = &data.series[0];
            assert_eq!(series.point_labels, BTreeMap::from([(0, true)]));
            let effective = series
                .data_labels
                .as_ref()
                .or(data.data_labels.as_ref())
                .cloned()
                .unwrap_or_default();
            assert_eq!(
                effective,
                ChartLabels {
                    show: false,
                    position: ChartLabelPosition::OutsideEnd,
                    number_format: format.map(str::to_owned),
                }
            );
            assert_eq!(parse(&write(&data)), Some(data));
        }
    }

    #[test]
    fn point_overrides_write_effective_visibility_and_local_style() {
        for (show, point) in [(true, false), (false, true), (true, true)] {
            let chart = format!(
                r#"<c:dLbls><c:numFmt formatCode="0.00"/><c:dLblPos val="ctr"/><c:showVal val="{}"/></c:dLbls>"#,
                u8::from(show)
            );
            let mut data = measured_bar("", &chart);
            data.series[0].point_labels.insert(0, point);
            let bytes = write(&data);
            let xml = String::from_utf8(bytes.clone()).unwrap();
            let series = xml.split_once("</c:ser>").unwrap().0;
            let style = r#"<c:numFmt formatCode="0.00" sourceLinked="0"/><c:dLblPos val="ctr"/>"#;
            assert!(
                series.contains(&format!(
                    r#"</c:dLbl>{style}<c:showVal val="{}"/></c:dLbls>"#,
                    u8::from(show)
                )),
                "{series}"
            );
            if point {
                assert!(
                    series.contains(&format!(
                        r#"<c:dLbl><c:idx val="0"/>{style}<c:showVal val="1"/></c:dLbl>"#
                    )),
                    "{series}"
                );
            } else {
                assert!(series.contains(r#"<c:dLbl><c:idx val="0"/><c:delete val="1"/></c:dLbl>"#));
            }
            assert_eq!(parse(&bytes), Some(data));
        }
    }

    #[test]
    fn sparse_label_styles_respect_local_visibility_and_position() {
        let sample = |shared: &str, chart: &str, point: &str| {
            let xml = format!(
                r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
                <c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>
                <c:ser><c:idx val="0"/><c:order val="0"/>
                <c:dPt><c:idx val="1"/><c:spPr><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></c:spPr></c:dPt>
                <c:dLbls><c:dLbl><c:idx val="0"/><c:delete val="1"/></c:dLbl>
                <c:dLbl><c:idx val="2"/>{point}<c:showVal val="1"/></c:dLbl>{shared}</c:dLbls>
                <c:val><c:numLit><c:ptCount val="3"/><c:pt idx="0"><c:v>1</c:v></c:pt>
                <c:pt idx="1"><c:v>2</c:v></c:pt><c:pt idx="2"><c:v>3</c:v></c:pt></c:numLit></c:val>
                </c:ser>{chart}</c:barChart></c:plotArea></c:chart></c:chartSpace>"#
            );
            let data = parse(xml.as_bytes()).unwrap();
            let series = &data.series[0];
            assert_eq!(series.point_labels, BTreeMap::from([(0, false), (2, true)]));
            assert_eq!(series.point_colors[1], "#ABCDEF");
            assert_eq!(series.point_colors[0], series.point_colors[2]);
            assert_eq!(parse(&write(&data)), Some(data.clone()));
            data
        };
        let center = r#"<c:dLblPos val="ctr"/>"#;
        let format = r#"<c:numFmt formatCode="0.00%" sourceLinked="0"/>"#;
        let on = r#"<c:dLbls><c:showVal val="1"/></c:dLbls>"#;
        for chart in ["", on] {
            for (style, position, number_format) in [
                (center, ChartLabelPosition::Center, None),
                (format, ChartLabelPosition::OutsideEnd, Some("0.00%")),
                (
                    &format!("{format}{center}"),
                    ChartLabelPosition::Center,
                    Some("0.00%"),
                ),
            ] {
                let data = sample(
                    style,
                    chart,
                    if position == ChartLabelPosition::Center {
                        center
                    } else {
                        ""
                    },
                );
                assert_eq!(
                    data.series[0].data_labels,
                    Some(ChartLabels {
                        show: false,
                        position,
                        number_format: number_format.map(str::to_owned)
                    }),
                    "series style {style}, chart {chart}"
                );
            }
        }
        let hidden = sample(r#"<c:delete val="1"/>"#, on, "");
        assert!(!hidden.series[0].data_labels.as_ref().unwrap().show);
        let chart = sample("", &format!("<c:dLbls>{format}{center}</c:dLbls>"), "");
        assert_eq!(
            chart.data_labels,
            Some(ChartLabels {
                show: false,
                position: ChartLabelPosition::Center,
                number_format: Some("0.00%".into()),
            })
        );
        assert_eq!(chart.series[0].data_labels, Some(ChartLabels::default()));
        let local = sample(
            format,
            r#"<c:dLbls><c:dLblPos val="inEnd"/><c:showVal val="1"/></c:dLbls>"#,
            r#"<c:numFmt formatCode="0.0"/><c:dLblPos val="ctr"/>"#,
        );
        assert_eq!(
            local.series[0].data_labels,
            Some(ChartLabels {
                show: false,
                position: ChartLabelPosition::Center,
                number_format: Some("0.0".into())
            })
        );
    }

    #[test]
    fn chart_options_round_trip_alone_and_in_pairs() {
        // Each mutation sets one field. Repeat the same mutation for singleton cases.
        #[derive(Clone, Copy, Debug)]
        enum Setting {
            Show(bool, bool),
            Position(bool, ChartLabelPosition),
            Format(bool, &'static str),
            Point(usize, bool),
            Color,
            Colors,
            Visible(bool, bool),
            Grid(bool, bool),
            Min,
            Max,
            AxisFormat(&'static str),
            Gap(u16),
        }
        use Setting::*;
        impl Setting {
            fn apply(self, data: &mut ChartData) {
                fn label(data: &mut ChartData, series: bool) -> &mut ChartLabels {
                    let style = if series {
                        &mut data.series[0].data_labels
                    } else {
                        &mut data.data_labels
                    };
                    style.get_or_insert_default()
                }
                fn axis(data: &mut ChartData, y: bool) -> &mut ChartAxis {
                    let axes = data.axes.get_or_insert_default();
                    let options = if y { &mut axes.y } else { &mut axes.x };
                    options.get_or_insert_default()
                }
                match self {
                    Show(series, v) => label(data, series).show = v,
                    Position(series, v) => label(data, series).position = v,
                    Format(series, v) => label(data, series).number_format = Some(v.into()),
                    Point(i, v) => {
                        data.series[0].point_labels.insert(i, v);
                    }
                    Color => data.series[0].color = Some("#aa1122".into()),
                    Colors => {
                        data.series[0].point_colors = vec!["#Aa11cc".into(), "#446688".into()]
                    }
                    Visible(y, v) => axis(data, y).visible = Some(v),
                    Grid(y, v) => axis(data, y).gridlines = Some(v),
                    Min => axis(data, true).min = Some(-1.5),
                    Max => axis(data, true).max = Some(4.5),
                    AxisFormat(v) => axis(data, true).number_format = Some(v.into()),
                    Gap(v) => data.gap_width_percent = Some(v),
                }
            }
        }
        use ChartKind::*;
        for kind in [Column, Bar, Area, Line, Scatter, Pie, Doughnut] {
            let axes = !matches!(kind, Pie | Doughnut);
            let mut settings = vec![Color];
            if kind != Area {
                settings.push(Colors);
            }
            if axes {
                settings.extend([Min, Max]);
            }
            if matches!(kind, Bar | Column) {
                settings.extend([Gap(0), Gap(500)]);
            }
            for level in [false, true] {
                for value in [false, true] {
                    settings.extend([Show(level, value), Point(usize::from(level), value)]);
                    if axes {
                        settings.extend([Visible(level, value), Grid(level, value)]);
                    }
                }
                for pos in [
                    ChartLabelPosition::OutsideEnd,
                    ChartLabelPosition::InsideEnd,
                    ChartLabelPosition::Center,
                ] {
                    settings.push(Position(level, pos));
                }
                for fmt in ["0", "0.0", "0.00", "0%", "0.0%", "0.00%"] {
                    settings.push(Format(level, fmt));
                    if axes && level {
                        settings.push(AxisFormat(fmt));
                    }
                }
            }
            for stacking in [
                ChartStacking::None,
                ChartStacking::Stacked,
                ChartStacking::Percent,
            ] {
                if stacking != ChartStacking::None && !matches!(kind, Bar | Column | Area) {
                    continue;
                }
                for (i, first) in settings.iter().enumerate() {
                    for (pair_index, second) in settings[i..].iter().enumerate() {
                        let mut data = ChartData {
                            kind,
                            stacking,
                            axes: None,
                            gap_width_percent: None,
                            data_labels: None,
                            title: String::new(),
                            categories: Vec::new(),
                            legend: ChartLegend::None,
                            x_label: String::new(),
                            y_label: String::new(),
                            series: vec![ChartSeries {
                                name: "S".into(),
                                values: vec![1.0, 2.0],
                                x_values: if kind == Scatter {
                                    vec![1.0, 2.0]
                                } else {
                                    Vec::new()
                                },
                                point_colors: Vec::new(),
                                point_labels: BTreeMap::new(),
                                data_labels: None,
                                color: None,
                            }],
                        };
                        first.apply(&mut data);
                        second.apply(&mut data);
                        data.validate().unwrap();
                        let xml = write(&data);
                        // Check the native token independently of the reader for each
                        // position at chart and series level before comparing the model.
                        if pair_index == 0
                            && let Position(series, requested) = *first
                        {
                            use ChartLabelPosition::*;
                            let expected = match (kind, requested) {
                                (Area | Doughnut, _) => None,
                                (Line | Scatter, OutsideEnd) => Some("t"),
                                (Line | Scatter, InsideEnd) => Some("b"),
                                (Bar | Column, OutsideEnd) if stacking != ChartStacking::None => {
                                    Some("ctr")
                                }
                                (_, Center) => Some("ctr"),
                                (_, OutsideEnd) => Some("outEnd"),
                                (_, InsideEnd) => Some("inEnd"),
                            };
                            let (before, after) = std::str::from_utf8(&xml)
                                .unwrap()
                                .split_once("</c:ser>")
                                .unwrap();
                            let labels = if series { before } else { after };
                            assert!(labels.contains("<c:dLbls>"));
                            let token = labels
                                .split_once(r#"<c:dLblPos val=""#)
                                .map(|(_, tail)| tail.split('"').next().unwrap());
                            assert_eq!(token, expected, "{kind:?} {stacking:?} {first:?}");
                        }
                        data.canonicalize_options();
                        let parsed = parse(&xml);
                        assert_eq!(
                            parsed.as_ref(),
                            Some(&data),
                            "{kind:?} {stacking:?} {first:?} {second:?}"
                        );
                        assert_eq!(
                            write(&parsed.unwrap()),
                            xml,
                            "{kind:?} {stacking:?} {first:?} {second:?}"
                        );
                    }
                }
            }
        }
    }
}
