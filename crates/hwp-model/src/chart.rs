//! Bounded semantic view of an HWPX DrawingML chart.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::GsoPlacement;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub placement: GsoPlacement,
    /// Original package path or manifest ID. Raw package bytes and wrapper are retained separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    /// Absent when an original chart has an unsupported or unreadable chart part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<std::sync::Arc<ChartData>>,
    /// The category axis of a horizontal bar chart has `c:orientation val="maxMin"`, so the first
    /// category is at the top. False for every other chart kind. Read from the chart part; not a
    /// DocumentSpec option, which is why it is not in [`ChartData`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed_categories: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Column,
    Bar,
    Line,
    Pie,
    Doughnut,
    Area,
    Scatter,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartLegend {
    None,
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartStacking {
    #[default]
    None,
    Stacked,
    Percent,
}

impl ChartStacking {
    fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartLabelPosition {
    #[default]
    OutsideEnd,
    InsideEnd,
    Center,
}

impl ChartLabelPosition {
    /// MS-OI29500 §2.1.1456 (dLblPos): use the supported series positions
    /// for chart defaults too, so inheriting a style never changes placement.
    fn resolved(self, kind: ChartKind, stacking: ChartStacking) -> Self {
        match kind {
            ChartKind::Area | ChartKind::Doughnut => Self::Center,
            ChartKind::Bar | ChartKind::Column
                if stacking != ChartStacking::None && self == Self::OutsideEnd =>
            {
                Self::Center
            }
            _ => self,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartLabels {
    pub show: bool,
    #[serde(default)]
    pub position: ChartLabelPosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartAxes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<ChartAxis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<ChartAxis>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartAxis {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gridlines: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
}

// Internally tagged blocks buffer JSON object keys as strings.
fn point_labels<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<usize, bool>, D::Error> {
    BTreeMap::<String, bool>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, show)| {
            let index = key.parse::<usize>().map_err(serde::de::Error::custom)?;
            if index.to_string() != key {
                return Err(serde::de::Error::custom(
                    "point_labels requires canonical decimal indexes",
                ));
            }
            Ok((index, show))
        })
        .collect()
}

fn validate_format(format: Option<&str>, path: &str) -> Result<(), String> {
    match format {
        None | Some("0" | "0.0" | "0.00" | "0%" | "0.0%" | "0.00%") => Ok(()),
        _ => Err(format!(
            "{path}.number_format must use 0, 0.0 or 0.00 with an optional %"
        )),
    }
}

fn colorref(value: &str) -> Option<u32> {
    let digits = value.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(digits, 16).ok()?;
    Some(((rgb & 0xff) << 16) | (rgb & 0xff00) | (rgb >> 16))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub x_values: Vec<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub point_colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_labels: Option<ChartLabels>,
    #[serde(
        default,
        deserialize_with = "point_labels",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub point_labels: BTreeMap<usize, bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChartData {
    pub kind: ChartKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub categories: Vec<String>,
    pub series: Vec<ChartSeries>,
    #[serde(default)]
    pub legend: ChartLegend,
    #[serde(default)]
    pub x_label: String,
    #[serde(default)]
    pub y_label: String,
    #[serde(default, skip_serializing_if = "ChartStacking::is_none")]
    pub stacking: ChartStacking,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_labels: Option<ChartLabels>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<ChartAxes>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_width_percent: Option<u16>,
}

impl ChartData {
    pub const MAX_SERIES: usize = 32;
    pub const MAX_POINTS: usize = 512;
    pub const MAX_LABEL_CHARS: usize = 256;

    /// Resolve an authored series or slice color to HWP COLORREF.
    pub fn display_color(&self, index: usize) -> u32 {
        const PALETTE: [u32; 8] = [
            0xb67128, 0x3984db, 0x759047, 0xa45c87, 0x7a8e16, 0xa66e45, 0x5a7cc5, 0x98744d,
        ];
        self.series
            .get(index)
            .and_then(|series| series.color.as_deref())
            .and_then(colorref)
            .unwrap_or(PALETTE[index % PALETTE.len()])
    }

    pub fn point_color(&self, series: usize, point: usize) -> u32 {
        self.series
            .get(series)
            .and_then(|s| s.point_colors.get(point))
            .and_then(|color| colorref(color))
            .unwrap_or_else(|| {
                self.display_color(
                    if matches!(self.kind, ChartKind::Pie | ChartKind::Doughnut) {
                        point
                    } else {
                        series
                    },
                )
            })
    }

    /// Point-only labels inherit the chart style or use an explicit placement.
    pub fn label_position(&self, style: Option<&ChartLabels>) -> ChartLabelPosition {
        style
            .map_or_else(ChartLabelPosition::default, |l| l.position)
            .resolved(self.kind, self.stacking)
    }

    /// Normalize label positions and defaults that share a DrawingML representation.
    pub fn canonicalize_options(&mut self) {
        for labels in self.data_labels.iter_mut().chain(
            self.series
                .iter_mut()
                .filter_map(|series| series.data_labels.as_mut()),
        ) {
            labels.position = labels.position.resolved(self.kind, self.stacking);
        }
        // A point override needs explicit series defaults in Hangul. Once written,
        // those defaults are indistinguishable from an identical authored style.
        let default_labels = ChartLabels {
            position: self.label_position(None),
            ..Default::default()
        };
        let effective = self.data_labels.as_ref().unwrap_or(&default_labels);
        for series in &mut self.series {
            if !series.point_labels.is_empty() && series.data_labels.as_ref() == Some(effective) {
                series.data_labels = None;
            }
        }
        if let Some(axes) = &mut self.axes {
            let horizontal = self.kind == ChartKind::Bar;
            for (axis, grid) in [(&mut axes.x, horizontal), (&mut axes.y, !horizontal)] {
                if let Some(options) = axis {
                    options.visible = options.visible.filter(|v| !v);
                    options.gridlines = options.gridlines.filter(|v| *v != grid);
                    if *options == ChartAxis::default() {
                        *axis = None;
                    }
                }
            }
            if *axes == ChartAxes::default() {
                self.axes = None;
            }
        }
        if matches!(self.kind, ChartKind::Pie | ChartKind::Doughnut) {
            for i in 0..self.series.len() {
                if self.series[i]
                    .point_colors
                    .iter()
                    .enumerate()
                    .all(|(point, color)| {
                        let bgr = self.display_color(point);
                        *color
                            == format!(
                                "#{:02X}{:02X}{:02X}",
                                bgr & 255,
                                (bgr >> 8) & 255,
                                bgr >> 16
                            )
                    })
                {
                    self.series[i].point_colors.clear();
                }
            }
        }
    }

    fn validate_options(&self) -> Result<(), String> {
        let bars = matches!(self.kind, ChartKind::Column | ChartKind::Bar);
        if !self.stacking.is_none() && !bars && self.kind != ChartKind::Area {
            return Err("stacking requires a column, bar or area chart".into());
        }
        if self.gap_width_percent.is_some_and(|v| !bars || v > 500) {
            return Err(
                "gap_width_percent requires a column or bar chart and a value in 0..=500".into(),
            );
        }
        if let Some(labels) = &self.data_labels {
            validate_format(labels.number_format.as_deref(), "data_labels")?;
        }
        if let Some(axes) = &self.axes {
            if matches!(self.kind, ChartKind::Pie | ChartKind::Doughnut) {
                return Err("pie and doughnut charts have no axes".into());
            }
            if axes
                .x
                .as_ref()
                .is_some_and(|x| x.min.is_some() || x.max.is_some() || x.number_format.is_some())
            {
                return Err("axes.x supports only visible and gridlines".into());
            }
            if let Some(y) = &axes.y {
                validate_format(y.number_format.as_deref(), "axes.y")?;
                if [y.min, y.max]
                    .into_iter()
                    .flatten()
                    .any(|v| !v.is_finite() || v.abs() > 1e100)
                    || y.min.zip(y.max).is_some_and(|(min, max)| min >= max)
                {
                    return Err("axes.y requires finite bounds within ±1e100 and min < max".into());
                }
            }
        }
        Ok(())
    }

    fn validate_series_style(series: &ChartSeries, index: usize) -> Result<(), String> {
        if series
            .color
            .as_ref()
            .is_some_and(|color| colorref(color).is_none())
        {
            return Err(format!("series[{index}].color must use #RRGGBB"));
        }
        if !series.point_colors.is_empty() && series.point_colors.len() != series.values.len() {
            return Err(format!("series[{index}].point_colors must match values"));
        }
        if let Some(point) = series
            .point_colors
            .iter()
            .position(|c| colorref(c).is_none())
        {
            return Err(format!(
                "series[{index}].point_colors[{point}] must use #RRGGBB"
            ));
        }
        if let Some(labels) = &series.data_labels {
            validate_format(
                labels.number_format.as_deref(),
                &format!("series[{index}].data_labels"),
            )?;
        }
        if let Some(point) = series
            .point_labels
            .keys()
            .find(|&&p| p >= series.values.len())
        {
            return Err(format!(
                "series[{index}].point_labels[{point}] is outside values"
            ));
        }
        Ok(())
    }

    fn validate_stacking(&self) -> Result<(), String> {
        if self.stacking.is_none() {
            return Ok(());
        }
        for (index, series) in self.series.iter().enumerate() {
            if series.values.len() != self.series[0].values.len() {
                return Err(format!(
                    "series[{index}].values must match the first series length for stacking"
                ));
            }
            if self.stacking == ChartStacking::Percent && series.values.iter().any(|&v| v < 0.0) {
                return Err(format!(
                    "series[{index}].values must be nonnegative for percent stacking"
                ));
            }
        }
        if self.stacking == ChartStacking::Percent {
            for point in 0..self.series[0].values.len() {
                if self.series.iter().all(|s| s.values[point] == 0.0) {
                    return Err(format!(
                        "percent stacking requires a positive total for category {point}"
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.series.is_empty() || self.series.len() > Self::MAX_SERIES {
            return Err("chart requires 1 to 32 series".into());
        }
        self.validate_options()?;
        if self.kind == ChartKind::Scatter && !self.categories.is_empty() {
            return Err("scatter charts use numeric x_values instead of category labels".into());
        }
        let circular = matches!(self.kind, ChartKind::Pie | ChartKind::Doughnut);
        if circular && (!self.x_label.is_empty() || !self.y_label.is_empty()) {
            return Err("pie and doughnut charts have no axes".into());
        }
        if circular && self.series.len() != 1 {
            return Err("pie and doughnut charts require exactly one series".into());
        }
        if self.categories.len() > Self::MAX_POINTS {
            return Err(format!(
                "categories exceeds the {}-label limit",
                Self::MAX_POINTS
            ));
        }
        for (field, value) in [
            ("title", &self.title),
            ("x_label", &self.x_label),
            ("y_label", &self.y_label),
        ] {
            if value.chars().count() > Self::MAX_LABEL_CHARS {
                return Err(format!(
                    "{field} exceeds the {}-character limit",
                    Self::MAX_LABEL_CHARS
                ));
            }
        }
        for (index, label) in self.categories.iter().enumerate() {
            if label.chars().count() > Self::MAX_LABEL_CHARS {
                return Err(format!(
                    "categories[{index}] exceeds the {}-character limit",
                    Self::MAX_LABEL_CHARS
                ));
            }
        }
        for (index, series) in self.series.iter().enumerate() {
            if series.name.chars().count() > Self::MAX_LABEL_CHARS {
                return Err(format!(
                    "series[{index}].name exceeds the {}-character limit",
                    Self::MAX_LABEL_CHARS
                ));
            }
            if series.values.is_empty() || series.values.len() > Self::MAX_POINTS {
                return Err(format!(
                    "series[{index}].values requires 1 to {} points",
                    Self::MAX_POINTS
                ));
            }
            if !self.categories.is_empty() && series.values.len() != self.categories.len() {
                return Err(format!(
                    "series[{index}].values has {} points but categories has {} labels",
                    series.values.len(),
                    self.categories.len()
                ));
            }
            if !series.x_values.is_empty()
                && (self.kind != ChartKind::Scatter || series.x_values.len() != series.values.len())
            {
                return Err(format!(
                    "series[{index}].x_values must match the values of a scatter series"
                ));
            }
            if series
                .values
                .iter()
                .chain(&series.x_values)
                .any(|v| !v.is_finite() || v.abs() > 1e100)
            {
                return Err(format!(
                    "series[{index}] values must be finite and within ±1e100"
                ));
            }
            if circular
                && (series.values.iter().any(|v| *v < 0.0)
                    || !series.values.iter().any(|v| *v > 0.0))
            {
                return Err(format!(
                    "series[{index}] requires nonnegative values and a positive total"
                ));
            }
            if self.kind == ChartKind::Area && !series.point_colors.is_empty() {
                return Err(format!(
                    "series[{index}].point_colors cannot color a continuous area fill"
                ));
            }
            Self::validate_series_style(series, index)?;
        }
        self.validate_stacking()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_values_identify_the_series_and_constraint() {
        let mut data = ChartData {
            kind: ChartKind::Column,
            title: String::new(),
            categories: vec!["A".into(), "B".into()],
            series: vec![ChartSeries {
                name: "Series".into(),
                values: vec![1.0, 2.0],
                x_values: Vec::new(),
                point_colors: Vec::new(),
                point_labels: Default::default(),
                data_labels: None,
                color: None,
            }],
            legend: ChartLegend::None,
            x_label: String::new(),
            stacking: Default::default(),
            data_labels: None,
            axes: None,
            gap_width_percent: None,
            y_label: String::new(),
        };
        for (size, expected) in [
            (513, "series[0].values requires 1 to 512 points"),
            (
                1,
                "series[0].values has 1 points but categories has 2 labels",
            ),
        ] {
            data.series[0].values = vec![1.0; size];
            assert_eq!(data.validate().unwrap_err(), expected);
        }
    }
}
