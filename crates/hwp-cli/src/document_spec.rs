//! Versioned native structured-authoring contract for `hwp compose`.
//!
//! The normative machine-readable schema is `schemas/document-spec-v1.schema.json`;
//! this module is its serde implementation. All structs reject unknown fields so a
//! misspelled or future request cannot silently degrade into a different document.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use sha2::{Digest as _, Sha256};

pub const MAX_SPEC_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SECTIONS: usize = 64;
pub const MAX_BLOCKS: usize = 20_000;
pub const MAX_RUNS: usize = 100_000;
pub const MAX_TABLE_CELLS: usize = 100_000;
pub const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_TOTAL_ASSET_BYTES: u64 = 128 * 1024 * 1024;
const MAX_NESTING: usize = 16;

const MAX_TEXT_CHARS: usize = 2_000_000;
const MAX_NAME_CHARS: usize = 128;
const MAX_SHORT_TEXT_CHARS: usize = 4096;
const MAX_DESCRIPTION_CHARS: usize = 32_768;
const MAX_EQUATION_CHARS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpecVersion {
    #[serde(rename = "1.0")]
    V1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSpec {
    pub version: SpecVersion,
    #[serde(default)]
    pub metadata: MetadataSpec,
    #[serde(default)]
    pub page: PageSpec,
    #[serde(default)]
    pub styles: BTreeMap<String, StyleSpec>,
    #[serde(default)]
    pub lists: BTreeMap<String, ListSpec>,
    pub sections: Vec<SectionSpec>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetadataSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keywords: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageSpec {
    #[serde(default = "default_page_width")]
    pub width_mm: f32,
    #[serde(default = "default_page_height")]
    pub height_mm: f32,
    #[serde(default)]
    pub orientation: PageOrientation,
    #[serde(default = "default_margin")]
    pub margin_left_mm: f32,
    #[serde(default = "default_margin")]
    pub margin_right_mm: f32,
    #[serde(default = "default_margin")]
    pub margin_top_mm: f32,
    #[serde(default = "default_margin")]
    pub margin_bottom_mm: f32,
    #[serde(default = "default_header_footer_margin")]
    pub margin_header_mm: f32,
    #[serde(default = "default_header_footer_margin")]
    pub margin_footer_mm: f32,
    #[serde(default)]
    pub gutter_mm: f32,
}

const fn default_page_width() -> f32 {
    210.0
}

const fn default_page_height() -> f32 {
    297.0
}

const fn default_margin() -> f32 {
    20.0
}

const fn default_header_footer_margin() -> f32 {
    10.0
}

impl Default for PageSpec {
    fn default() -> Self {
        Self {
            width_mm: default_page_width(),
            height_mm: default_page_height(),
            orientation: PageOrientation::Portrait,
            margin_left_mm: default_margin(),
            margin_right_mm: default_margin(),
            margin_top_mm: default_margin(),
            margin_bottom_mm: default_margin(),
            margin_header_mm: default_header_footer_margin(),
            margin_footer_mm: default_header_footer_margin(),
            gutter_mm: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageOrientation {
    #[default]
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub based_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_pt: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Alignment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_left_mm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_right_mm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_before_pt: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_after_pt: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height_percent: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_with_next: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_lines: Option<bool>,
    #[serde(
        default,
        deserialize_with = "percentage",
        skip_serializing_if = "Option::is_none"
    )]
    pub char_width_percent: Option<i64>,
    #[serde(
        default,
        deserialize_with = "percentage",
        skip_serializing_if = "Option::is_none"
    )]
    pub letter_spacing_percent: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indent_first_line_mm: Option<f32>,
    /// An empty array clears the stops inherited through `based_on`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_stops: Option<Vec<TabStopSpec>>,
}

/// One tab stop of a style, measured from the paragraph's text box.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabStopSpec {
    pub position_mm: f32,
    #[serde(default)]
    pub align: TabAlign,
    #[serde(default)]
    pub leader: TabLeader,
}

/// TAB_DEF tab kind: 0 left, 1 right, 2 center, 3 decimal (§4.2.7).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabAlign {
    #[default]
    Left,
    Center,
    Right,
    Decimal,
}

/// TAB_DEF fill, shared with the border-line family: 0 none, 1 solid, 2 dash, 3 dot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabLeader {
    #[default]
    None,
    Dot,
    Dash,
    Solid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alignment {
    Justify,
    Left,
    Right,
    Center,
    Distribute,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListSpec {
    pub kind: ListKind,
    pub levels: Vec<ListLevelSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Ordered,
    Bullet,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListLevelSpec {
    pub marker: String,
    #[serde(default = "default_list_start")]
    pub start: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
}

const fn default_list_start() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<PageSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<ColumnsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<HeaderFooterSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<HeaderFooterSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_number: Option<PageNumberSpec>,
    pub blocks: Vec<BlockSpec>,
}

impl SectionSpec {
    /// Any region counts: the layout and the line cache place kept groups for the section.
    pub(crate) fn multi_column(&self) -> bool {
        self.columns.as_ref().is_some_and(|cols| cols.count > 1)
            || self
                .blocks
                .iter()
                .any(|block| matches!(block, BlockSpec::Columns(cols) if cols.count > 1))
    }
}

/// An equal-width newspaper region. A block replaces the whole setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnsSpec {
    count: u16,
    #[serde(default)]
    gap_mm: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    divider: Option<TableEdgeSpec>,
}

impl ColumnsSpec {
    fn column_width_mm(&self, body_width_mm: f32) -> f32 {
        let count = f32::from(self.count.max(1));
        (body_width_mm - self.gap_mm * (count - 1.0)) / count
    }

    /// The width in HWPUNIT that line synthesis gives a line in each column of a stored body: the
    /// gaps as stored, and the column rounded down to 4 (`lineseg.rs`, #881).
    fn stored_line_width(&self, stored_body_width: i32) -> i32 {
        let count = i32::from(self.count.max(1));
        let gaps = mm_to_hwp(self.gap_mm).saturating_mul(count - 1);
        (stored_body_width.saturating_sub(gaps) / count).div_euclid(4) * 4
    }

    fn control(&self) -> hwp_model::Control {
        let mut control = generic_control(*b"cold", Vec::new());
        if let hwp_model::Control::Generic(generic) = &mut control {
            generic.column_def = Some(hwp_model::ColumnDef {
                count: self.count,
                kind: 0,
                direction: 0,
                same_width: true,
                gap: mm_to_hwp(self.gap_mm),
                widths: Vec::new(),
                gaps: Vec::new(),
                divider: self.divider.as_ref().map(TableEdgeSpec::line),
            });
        }
        control
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeaderFooterSpec {
    #[serde(default)]
    pub default: Vec<BlockSpec>,
    #[serde(default)]
    pub first: Vec<BlockSpec>,
    #[serde(default)]
    pub odd: Vec<BlockSpec>,
    #[serde(default)]
    pub even: Vec<BlockSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageNumberSpec {
    pub position: PageNumberPosition,
    #[serde(default)]
    pub format: PageNumberFormat,
    #[serde(default = "default_list_start")]
    pub start: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumberPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    Inside,
    Outside,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageNumberFormat {
    #[default]
    Decimal,
    RomanUpper,
    RomanLower,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TablePlacementSpec {
    Inline,
    Floating,
}

impl TablePlacementSpec {
    fn canonical(self) -> hwp_convert::TablePlacement {
        match self {
            Self::Inline => hwp_convert::TablePlacement::Inline,
            Self::Floating => hwp_convert::TablePlacement::Floating,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BlockSpec {
    Columns(ColumnsSpec),
    Paragraph {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        list: Option<ListRefSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_with_next: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_lines: Option<bool>,
        runs: Vec<RunSpec>,
    },
    Table {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_mm: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<CaptionSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cell_defaults: Option<Box<CellFormatSpec>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        align: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outer_margin_mm: Option<TableMargins>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement: Option<TablePlacementSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_with_next: Option<bool>,
        columns: Vec<TableColumnSpec>,
        rows: Vec<TableRowSpec>,
    },
    Image {
        path: PathBuf,
        width_mm: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_mm: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        #[serde(default)]
        placement: ImagePlacement,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<CaptionSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    Chart {
        width_mm: f32,
        height_mm: f32,
        data: hwp_model::ChartData,
    },
    Equation {
        script: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_mm: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_mm: Option<f32>,
    },
    Field {
        name: String,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
    },
    Break {
        kind: BreakKind,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptionSpec {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption_en: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListRefSpec {
    pub name: String,
    #[serde(default)]
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunSpec {
    Hyperlink {
        text: String,
        url: String,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
        #[serde(default, flatten)]
        format: RunFormatSpec,
    },
    Field {
        name: String,
        #[serde(default)]
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<String>,
    },
    Equation {
        script: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_mm: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_mm: Option<f32>,
    },
    Image {
        path: PathBuf,
        width_mm: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_mm: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
    LineBreak,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunFormatSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size_pt: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(
        default,
        deserialize_with = "percentage",
        skip_serializing_if = "Option::is_none"
    )]
    pub char_width_percent: Option<i64>,
    #[serde(
        default,
        deserialize_with = "percentage",
        skip_serializing_if = "Option::is_none"
    )]
    pub letter_spacing_percent: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImagePlacement {
    #[default]
    Inline,
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakKind {
    Page,
    Column,
    Section,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableColumnSpec {
    pub width_mm: f32,
}

/// A scalar applies to every side. The array follows native left/right/top/bottom order.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TableMargins {
    All(f32),
    Sides([f32; 4]),
}

impl TableMargins {
    fn sides(self) -> [f32; 4] {
        match self {
            Self::All(value) => [value; 4],
            Self::Sides(values) => values,
        }
    }

    // Reserve 0xffff for the native inherited-margin sentinel.
    fn invalid_side(self) -> Option<usize> {
        self.sides()
            .into_iter()
            .position(|mm| !(0.0..=231.19).contains(&mm))
    }

    fn units(self) -> [u16; 4] {
        // Validation reports the original value at its definition. While
        // collecting other issues, never wrap it into a spurious width error.
        if self.invalid_side().is_some() {
            return [0; 4];
        }
        self.sides().map(|value| mm_to_hwp(value) as u16)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableEdgeSpec {
    pub style: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl TableEdgeSpec {
    // Model and HWP5 BORDER_FILL codes. The HWPX writer spells edge
    // names with edge_and_leader_name (2 is DOT and 3 is DASH).
    fn line_type(&self) -> Option<u8> {
        match self.style.as_str() {
            "none" => Some(0),
            "solid" => Some(1),
            "dashed" => Some(2),
            "dotted" => Some(3),
            "double" => Some(8),
            _ => None,
        }
    }

    fn width(&self) -> Option<u8> {
        let width_mm = self.width_mm.unwrap_or(0.12);
        (0..16).find(|&width| {
            hwp_model::BorderLine {
                width,
                ..Default::default()
            }
            .width_mm()
                == width_mm
        })
    }

    fn line(&self) -> hwp_model::BorderLine {
        if self.style == "none" {
            return hwp_model::BorderLine::default();
        }
        hwp_model::BorderLine {
            line_type: self.line_type().expect("validated edge style"),
            width: self.width().expect("validated edge width"),
            color: self.color.as_deref().and_then(parse_color).unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableBordersSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left: Option<TableEdgeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right: Option<TableEdgeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<TableEdgeSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<TableEdgeSpec>,
}

impl TableBordersSpec {
    fn sides(&self) -> [Option<&TableEdgeSpec>; 4] {
        [
            self.left.as_ref(),
            self.right.as_ref(),
            self.top.as_ref(),
            self.bottom.as_ref(),
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CellFormatSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub borders: Option<Box<TableBordersSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding_mm: Option<TableMargins>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableRowSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_mm: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell_defaults: Option<CellFormatSpec>,
    pub cells: Vec<TableCellSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableCellSpec {
    #[serde(default = "default_span")]
    pub col_span: u16,
    #[serde(default = "default_span")]
    pub row_span: u16,
    #[serde(default)]
    pub blocks: Vec<BlockSpec>,
    #[serde(flatten)]
    pub format: CellFormatSpec,
}

impl TableCellSpec {
    fn margins(&self, row: &TableRowSpec, defaults: Option<&CellFormatSpec>) -> [u16; 4] {
        self.format
            .padding_mm
            .or_else(|| row.cell_defaults.as_ref()?.padding_mm)
            .or_else(|| defaults?.padding_mm)
            .map_or(
                hwp_model::control::DEFAULT_CELL_MARGINS,
                TableMargins::units,
            )
    }

    fn list_attr(&self, row: &TableRowSpec, defaults: Option<&CellFormatSpec>) -> u32 {
        let align = self
            .format
            .vertical_align
            .as_deref()
            .or_else(|| row.cell_defaults.as_ref()?.vertical_align.as_deref())
            .or_else(|| defaults?.vertical_align.as_deref());
        let vertical = match align {
            Some("top") => 0,
            Some("bottom") => 2,
            _ => 1,
        };
        // Inverse of Cell::vert_align and Cell::is_header, also used by both readers.
        (vertical << 5) | (u32::from(row.header == Some(true)) << 18)
    }
}

const fn default_span() -> u16 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecInputFormat {
    Json,
    Yaml,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SpecIssue {
    pub code: String,
    pub path: String,
    pub message: String,
    /// #531: for `layout_overflow`, the measured width in mm (image or table width, or the
    /// column sum) that exceeded the container, in tenths of a mm (an integer keeps `Eq`).
    /// `None` for a non-finite sum. Not part of the compose report.
    #[serde(skip)]
    pub measured_tenths_mm: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeReport {
    pub schema_version: SpecVersion,
    pub output: String,
    pub dry_run: bool,
    pub deterministic: bool,
    pub native: bool,
    pub visual_fallback_allowed: bool,
    pub visual_fallback_used: Vec<String>,
    pub sections: usize,
    pub paragraphs: usize,
    pub tables: usize,
    pub images: usize,
    pub equations: usize,
    pub fields: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub enum ComposeError {
    Parse {
        format: SpecInputFormat,
        message: String,
    },
    Validation {
        issues: Vec<SpecIssue>,
    },
    Asset {
        path: PathBuf,
        message: String,
    },
    Compile {
        path: String,
        message: String,
    },
}

impl ComposeError {
    pub fn issues(&self) -> Vec<SpecIssue> {
        match self {
            Self::Validation { issues } => issues.clone(),
            Self::Parse { format, message } => vec![SpecIssue {
                code: "parse_error".to_string(),
                path: "$".to_string(),
                message: format!("{format:?}: {message}"),
                measured_tenths_mm: None,
            }],
            Self::Asset { path, message } => vec![SpecIssue {
                code: "asset_error".to_string(),
                path: path.display().to_string(),
                message: message.clone(),
                measured_tenths_mm: None,
            }],
            Self::Compile { path, message } => vec![SpecIssue {
                code: "compile_error".to_string(),
                path: path.clone(),
                message: message.clone(),
                measured_tenths_mm: None,
            }],
        }
    }
}

impl fmt::Display for ComposeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let issues = self.issues();
        write!(
            f,
            "{}",
            issues
                .iter()
                .map(|issue| format!("{} at {}: {}", issue.code, issue.path, issue.message))
                .collect::<Vec<_>>()
                .join("; ")
        )
    }
}

impl std::error::Error for ComposeError {}

pub struct CompiledSpec {
    pub document: hwp_model::Document,
    pub report: ComposeReport,
    pub(crate) body_tables: Vec<BodyTable>,
    pub body_sources: BodySources,
}

/// The spec block and the column behind each body paragraph, by section and paragraph index of the
/// compiled document.
#[derive(Default)]
pub struct BodySources(Vec<Vec<BodySource>>);

#[derive(Clone, Copy)]
struct BodySource {
    section: usize,
    /// `None` for the paragraph that opens a section.
    block: Option<usize>,
    column_mm: f32,
    /// The width line synthesis starts from in this column, in HWPUNIT.
    line_width: i32,
}

impl BodySources {
    /// The spec path of the block a body paragraph was compiled from.
    pub fn path(&self, section: usize, paragraph: usize) -> String {
        match self.0.get(section).and_then(|s| s.get(paragraph)) {
            Some(BodySource {
                section,
                block: Some(block),
                ..
            }) => format!("$.sections[{section}].blocks[{block}]"),
            Some(source) => format!("$.sections[{}]", source.section),
            None => format!("$.sections[{section}]"),
        }
    }

    /// The width a line has at a body paragraph, in HWPUNIT.
    pub(crate) fn line_width(&self, section: usize, paragraph: usize) -> i32 {
        self.0[section][paragraph].line_width
    }

    /// The spec section a compiled paragraph comes from.
    pub(crate) fn spec_section(&self, section: usize, paragraph: usize) -> Option<usize> {
        Some(self.0.get(section)?.get(paragraph)?.section)
    }

    /// What the column layout does not support in one paragraph of a `sections[]` entry with
    /// several columns. A visual that is only too wide comes with the width of its column in
    /// millimetres. The limit is the one [`is_wider`] uses, so a spec gets the same answer before
    /// and after its visuals are attached.
    pub(crate) fn column_paragraph_refusal(
        &self,
        section: usize,
        paragraph: usize,
        body: &hwp_model::Paragraph,
    ) -> Option<Option<f32>> {
        let column_mm = self.0[section][paragraph].column_mm;
        let too_wide =
            hwp_render::layout::column_paragraph_refusal(paragraph, body, width_limit(column_mm))?;
        Some(too_wide.then_some(column_mm))
    }
}

/// What a section with several columns refuses, and what to do about it.
type ColumnRefusal = (&'static str, &'static str);

/// `root` is where the spec holds the body: `$` in 1.0 and `$.document` in 2.x.
pub(crate) fn column_refusal_message(
    root: &str,
    section: usize,
    (what, remedy): ColumnRefusal,
) -> String {
    format!(
        "{what} cannot be combined with the multi-column layout of {root}.sections[{section}] yet. {remedy}, or make the section single-column"
    )
}

/// An object in a table cell that the row height does not count, so the next region would start
/// inside the table (#1000). An image alone in its paragraph is counted.
pub(crate) fn cell_object_refusal(paragraph: &hwp_model::Paragraph) -> Option<ColumnRefusal> {
    use hwp_model::Control;
    Some(
        match hwp_render::lineseg::unmeasured_cell_object(paragraph)? {
            Control::Table(_) => (
                "a table inside a table cell",
                "Move it out of the cell, for example into merged cells of the outer table",
            ),
            Control::Picture(picture) if !picture.treat_as_char => (
                "a floating image in a table cell",
                "Set placement to inline on this image and give it a paragraph of its own",
            ),
            Control::Picture(_) => (
                "an image that shares a table cell paragraph with text or another object",
                "Give each image in the cell a paragraph of its own",
            ),
            Control::Generic(control) if &control.ctrl_id == b"eqed" => (
                "an equation in a table cell",
                "Move it to a single-column section",
            ),
            _ => (
                "a chart or drawing in a table cell",
                "Move it out of the table",
            ),
        },
    )
}

/// Where a body table with an authored id was compiled: the section and paragraph index of its
/// anchor paragraph in the compiled document. Tables in cells, headers and footers have no entry.
pub(crate) struct BodyTable {
    pub(crate) id: String,
    pub(crate) section: usize,
    pub(crate) paragraph: usize,
    /// See [`BlockCompiler::raised_cells`].
    pub(crate) raised_cells: RaisedCells,
}

/// Merged cells stored taller than their own text so that they size rows only merged cells cover
/// (#1011): the cell index and the height of its text.
pub(crate) type RaisedCells = Vec<(usize, hwp_model::HwpUnit)>;

/// Gives the `raised` cells the height of their own text again when the content of the table keeps
/// the renderer from sizing such rows from merged cells.
pub(crate) fn restore_raised_cells(table: &mut hwp_model::Table, raised: &mut RaisedCells) {
    if hwp_render::lineseg::merged_only_rows(table).contains(&true) {
        return;
    }
    for (cell, height) in raised.drain(..) {
        table.cells[cell].height = height;
    }
}

pub fn parse_spec(input: &str, format: SpecInputFormat) -> Result<DocumentSpec, ComposeError> {
    parse_wire(input, format, false)
}

/// Buffer both wire formats before serde loses the distinction between absent
/// fields and explicit nulls. YAML's value type also rejects duplicate map keys
/// when driven by the JSON deserializer.
pub(crate) fn parse_wire<T: serde::de::DeserializeOwned>(
    input: &str,
    format: SpecInputFormat,
    wrapped: bool,
) -> Result<T, ComposeError> {
    if input.len() > MAX_SPEC_BYTES {
        return Err(ComposeError::Validation {
            issues: vec![SpecIssue {
                code: "limit_exceeded".to_string(),
                path: "$".to_string(),
                message: format!("spec is {} bytes; maximum is {MAX_SPEC_BYTES}", input.len()),
                measured_tenths_mm: None,
            }],
        });
    }
    let mut wire: serde_yaml::Value = match format {
        SpecInputFormat::Json => {
            let mut reader = serde_json::Deserializer::from_str(input);
            let spec = serde_path_to_error::deserialize(&mut reader)
                .map_err(|error| parse_issue(format, error))?;
            reader.end().map_err(|error| ComposeError::Parse {
                format,
                message: error.to_string(),
            })?;
            spec
        }
        SpecInputFormat::Yaml => {
            serde_path_to_error::deserialize(serde_yaml::Deserializer::from_str(input))
                .map_err(|error| parse_issue(format, error))?
        }
    };
    // Outside the v2 `document` a tag may name an enum variant, so only the root loses its own.
    untag(&mut wire);
    if !wrapped {
        strip_local_tags(&mut wire);
    } else {
        if let Some(body) = wire.get_mut("document") {
            strip_local_tags(body);
        }
        strip_visual_tags(&mut wire);
    }
    let root: &serde_json::Value = if wrapped { &V2_RULES } else { &V1_SCHEMA };
    let check =
        |tree: &serde_yaml::Value, allow_replay| check_scalars(tree, root, "$", allow_replay);
    if check(&wire, true)? {
        use serde::de::DeserializeSeed;
        let pass = DecimalPass {
            value: &mut wire,
            rule: root,
            format,
        };
        match format {
            SpecInputFormat::Json => pass
                .deserialize(&mut serde_json::Deserializer::from_str(input))
                .map_err(|e| ComposeError::Parse {
                    format,
                    message: e.to_string(),
                })?,
            SpecInputFormat::Yaml => pass
                .deserialize(serde_yaml::Deserializer::from_str(input))
                .map_err(|e| ComposeError::Parse {
                    format,
                    message: e.to_string(),
                })?,
        }
        check(&wire, false)?;
    }
    serde_path_to_error::deserialize(wire).map_err(|error| parse_issue(format, error))
}

static V1_SCHEMA: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../schemas/document-spec-v1.schema.json"
    ))
    .expect("embedded DocumentSpec v1 schema")
});

/// The part of a v2 spec that takes the v1 scalar rules: the `document`, the location of a visual,
/// and the shapes with their labels. `true` leaves a value to the typed pass, as in JSON Schema.
static V2_RULES: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| {
    use serde_json::json;
    let shape = json!({"properties": {
        "corner_radius_percent": {"type": "integer", "minimum": 0, "maximum": 50},
        "gradient": {"properties": {
            "angle_deg": {"type": "integer", "minimum": 0, "maximum": 360}
        }},
        "text": {"properties": {"blocks": {"items": {"$ref": "#/$defs/paragraph"}}}}
    }});
    let mut alone = shape.clone();
    alone["properties"]["type"] = json!({"const": "shape"});
    let group = json!({"properties": {
        "type": {"const": "group"},
        "children": {"items": {"properties": {"shape": shape}}}
    }});
    let content = json!({"type": ["object", "null"], "oneOf": [alone, group],
        "additionalProperties": true});
    let index = json!({"type": "integer", "minimum": 0, "maximum": i64::MAX});
    let cell = json!({"type": "object", "properties": {"row": index, "column": index,
        "paragraph": index}, "additionalProperties": true});
    let story = json!({"type": "object", "properties": {"paragraph": index},
        "additionalProperties": true});
    let location = json!({"type": "object", "properties": {"section": index, "paragraph": index,
        "cell": cell, "header": story, "footer": story}, "additionalProperties": true});
    let placement = json!({"properties": {"z_order": index}, "additionalProperties": true});
    let visual = json!({"type": ["object", "null"],
        "properties": {"location": location, "placement": placement, "content": content},
        "additionalProperties": true});
    json!({
        "properties": {
            "document": *V1_SCHEMA,
            "visuals": {"type": ["array", "null"], "items": visual}
        },
        "additionalProperties": true
    })
});

/// Local tags carry no meaning in a location, a placement, a shape or a group either, nor around the list and the
/// visual that hold it: a wrapper left in place would hide the numbers inside it from the checks.
fn strip_visual_tags(wire: &mut serde_yaml::Value) {
    let Some(visuals) = wire.get_mut("visuals") else {
        return;
    };
    untag(visuals);
    for visual in visuals.as_sequence_mut().into_iter().flatten() {
        untag(visual);
        if let Some(location) = visual.get_mut("location") {
            strip_local_tags(location);
        }
        if let Some(placement) = visual.get_mut("placement") {
            strip_local_tags(placement);
        }
        if let Some(content) = visual.get_mut("content")
            && matches!(
                content.get("type").and_then(|t| t.as_str()),
                Some("shape" | "group")
            )
        {
            strip_local_tags(content);
        }
    }
}

fn untag(value: &mut serde_yaml::Value) {
    while let serde_yaml::Value::Tagged(tag) = value {
        *value = std::mem::take(&mut tag.value);
    }
}

/// A local YAML tag (`!pct`) carries no meaning in a v1 body. Drop it before the checks and the
/// typed pass: serde refuses an internally tagged enum (a block or a run) in `Value::Tagged`.
fn strip_local_tags(value: &mut serde_yaml::Value) {
    use serde_yaml::Value;
    untag(value);
    match value {
        Value::Mapping(fields) => fields.values_mut().for_each(strip_local_tags),
        Value::Sequence(items) => items.iter_mut().for_each(strip_local_tags),
        _ => {}
    }
}

fn resolve_rule(rule: &serde_json::Value) -> &serde_json::Value {
    match rule["$ref"].as_str() {
        Some(reference) => {
            &V1_SCHEMA["$defs"][reference
                .strip_prefix("#/$defs/")
                .expect("local v1 definition")]
        }
        None => rule,
    }
}

/// A decimal is integral iff shifting its point by the exponent leaves
/// only zero digits to the right. No floating conversion or exponent-sized
/// allocation. v1 values that fit any integer field also fit i64.
fn decimal_integer(token: &str) -> Option<i64> {
    let (mantissa, exponent) = token.split_once(['e', 'E']).unwrap_or((token, "0"));
    let unsigned = mantissa.trim_start_matches(['+', '-']);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = format!("{whole}{frac}");
    if !digits.bytes().all(|d| d.is_ascii_digit()) || digits.is_empty() {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(0);
    }
    let trimmed = significant.trim_end_matches('0');
    let shift = exponent
        .parse::<i64>()
        .ok()?
        .checked_sub(frac.len() as i64)?
        .checked_add((significant.len() - trimmed.len()) as i64)?;
    let scale = 10i64.checked_pow(u32::try_from(shift).ok()?)?;
    let n = trimmed.parse::<i64>().ok()?.checked_mul(scale)?;
    Some(if token.starts_with('-') { -n } else { n })
}

/// The first parse establishes scalar types, duplicate-key checks, and union
/// discriminators, which may follow the numbers. Replay the same input to read
/// floating tokens at integer fields verbatim.
struct DecimalPass<'a> {
    value: &'a mut serde_yaml::Value,
    rule: &'a serde_json::Value,
    format: SpecInputFormat,
}

impl<'de> serde::de::DeserializeSeed<'de> for DecimalPass<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        use serde_yaml::Value;
        match self.value {
            _ if *self.rule == true => serde::de::IgnoredAny::deserialize(d).map(|_| ()),
            Value::Mapping(_) => d.deserialize_map(self),
            Value::Sequence(_) => d.deserialize_seq(self),
            Value::Number(n) if n.is_f64() && self.rule["type"] == "integer" => {
                let integer = match self.format {
                    SpecInputFormat::Json => {
                        decimal_integer(<&serde_json::value::RawValue>::deserialize(d)?.get())
                    }
                    SpecInputFormat::Yaml => decimal_integer(&String::deserialize(d)?),
                };
                if let Some(i) = integer {
                    *self.value = Value::from(i);
                }
                Ok(())
            }
            _ => serde::de::IgnoredAny::deserialize(d).map(|_| ()),
        }
    }
}

impl<'de> serde::de::Visitor<'de> for DecimalPass<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the original document structure")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let rule = object_rule(self.rule, self.value.as_mapping().expect("map visitor"));
        while let Some(key) = map.next_key::<String>()? {
            let child = self
                .value
                .get_mut(key.as_str())
                .ok_or_else(|| serde::de::Error::custom("unexpected document key"))?;
            let sub = field_rule(rule, &key);
            map.next_value_seed(DecimalPass {
                value: child,
                rule: sub,
                format: self.format,
            })?;
        }
        Ok(())
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let rule = resolve_rule(&self.rule["items"]);
        for child in self.value.as_sequence_mut().expect("sequence visitor") {
            seq.next_element_seed(DecimalPass {
                value: child,
                rule,
                format: self.format,
            })?;
        }
        Ok(())
    }
}

fn field_rule<'a>(rule: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    resolve_rule(
        rule["properties"]
            .get(name)
            .unwrap_or(&rule["additionalProperties"]),
    )
}

fn object_rule<'a>(
    rule: &'a serde_json::Value,
    value: &serde_yaml::Mapping,
) -> &'a serde_json::Value {
    let Some(branches) = rule["oneOf"].as_array() else {
        return rule;
    };
    let tag = value.get("type").and_then(serde_yaml::Value::as_str);
    branches
        .iter()
        .map(resolve_rule)
        .find(|branch| branch["properties"]["type"]["const"].as_str() == tag)
        .unwrap_or(rule)
}

/// Walk only the type rules that serde cannot enforce. Blocks and runs use
/// tagged oneOf branches. Other constraints still belong to the typed compiler.
/// Return true at the first floating integer field to request exact token replay.
fn check_scalars(
    value: &serde_yaml::Value,
    rule: &serde_json::Value,
    path: &str,
    allow_replay: bool,
) -> Result<bool, ComposeError> {
    use serde_yaml::Value;
    let invalid = |message: &str| ComposeError::Validation {
        issues: vec![SpecIssue {
            code: "invalid_value".into(),
            path: path.into(),
            message: message.into(),
            measured_tenths_mm: None,
        }],
    };
    let rule = resolve_rule(rule);
    if *rule == true {
        return Ok(false);
    }
    match value {
        Value::Null
            if !rule["type"]
                .as_array()
                .is_some_and(|types| types.iter().any(|ty| ty == "null")) =>
        {
            return Err(invalid(
                "null is not allowed here. Please omit the field if optional or provide a value of its declared type.",
            ));
        }
        Value::Number(n) if rule["type"] == "integer" => {
            if allow_replay && n.is_f64() {
                return Ok(true);
            }
            if !n.as_i64().is_some_and(|i| {
                i >= rule["minimum"].as_i64().expect("v1 minimum")
                    && i <= rule["maximum"].as_i64().expect("v1 maximum")
            }) {
                return Err(invalid(
                    "Expected an integer. Use a whole number within the declared range.",
                ));
            }
        }
        Value::Sequence(items) => {
            for (i, item) in items.iter().enumerate() {
                if check_scalars(item, &rule["items"], &format!("{path}[{i}]"), allow_replay)? {
                    return Ok(true);
                }
            }
        }
        Value::Mapping(fields) => {
            let rule = object_rule(rule, fields);
            if rule["properties"]["count"]["$ref"] == "#/$defs/columnCount" {
                for key in ["widths_mm", "widths", "column_widths_mm"] {
                    if fields.contains_key(key) {
                        return Err(ComposeError::Validation {
                            issues: vec![SpecIssue {
                                code: "unsupported_column_widths".into(),
                                path: format!("{path}.{key}"),
                                message: "Only equal column widths are supported. Remove per-column widths and use count and gap_mm.".into(),
                                measured_tenths_mm: None,
                            }],
                        });
                    }
                }
            }
            for (key, child) in fields {
                if let Some(name) = key.as_str() {
                    let sub = field_rule(rule, name);
                    if check_scalars(child, sub, &format!("{path}.{name}"), allow_replay)? {
                        return Ok(true);
                    }
                }
            }
        }
        _ => {}
    }
    Ok(false)
}

/// Tagged blocks buffer their fields before the run visitor sees them. Keep
/// unsigned and floating overflow on the validation path, using a value outside
/// both permitted ranges. Never round a fractional percentage into a valid one.
fn percentage<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|v| v.as_i64().unwrap_or(i64::MAX)))
}

/// A number can overflow while buffering a block or reading a style, before
/// validation sees it. Keep the tracked path for typography fields.
fn parse_issue<E: fmt::Display>(
    format: SpecInputFormat,
    error: serde_path_to_error::Error<E>,
) -> ComposeError {
    let parse_error = || ComposeError::Parse {
        format,
        message: error.inner().to_string(),
    };
    let Some(serde_path_to_error::Segment::Map { key }) = error.path().iter().next_back() else {
        return parse_error();
    };
    let place: Vec<&str> = error
        .path()
        .iter()
        .map(|segment| match segment {
            serde_path_to_error::Segment::Map { key } => key.as_str(),
            _ => "",
        })
        .collect();
    let (code, message) = match key.as_str() {
        "char_width_percent" | "letter_spacing_percent" => (
            "invalid_value",
            format!("{key} must be an integer in the supported range"),
        ),
        // The indices of a v2 visual's location.
        "section" | "paragraph" | "row" | "column"
            if matches!(
                place[..],
                ["visuals", "", "location", "section" | "paragraph"]
                    | [
                        "visuals",
                        "",
                        "location",
                        "cell",
                        "row" | "column" | "paragraph"
                    ]
                    | ["visuals", "", "location", "header" | "footer", "paragraph"]
            ) =>
        {
            (
                "invalid_value",
                "Expected an integer. Use a whole number, without quotes, that counts from 0."
                    .into(),
            )
        }
        // The same names elsewhere: a misplaced index, or a list the author named so.
        "section" | "paragraph" | "row" | "column" | "indent_first_line_mm" | "position_mm" => {
            ("parse_error", format!("{format:?}: {}", error.inner()))
        }
        _ => return parse_error(),
    };
    ComposeError::Validation {
        issues: vec![SpecIssue {
            code: code.into(),
            path: format!("$.{}", error.path()),
            message,
            measured_tenths_mm: None,
        }],
    }
}

pub fn infer_input_format(path: &Path) -> Result<SpecInputFormat, ComposeError> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => Ok(SpecInputFormat::Json),
        Some("yaml" | "yml") => Ok(SpecInputFormat::Yaml),
        _ => Err(ComposeError::Validation {
            issues: vec![SpecIssue {
                code: "unsupported_input_format".to_string(),
                path: "$".to_string(),
                message: "spec extension must be .json, .yaml, or .yml".to_string(),
                measured_tenths_mm: None,
            }],
        }),
    }
}

pub fn validate_spec(spec: &DocumentSpec, base_dir: &Path) -> Result<(), ComposeError> {
    validate_spec_in_width(spec, base_dir, None, false)
}

/// [`validate_spec`] for blocks that will be spliced into an existing document: when
/// `body_width_mm` is set it replaces every section's writable page width, so a table or image
/// is measured against the text column (or table cell) it will land in rather than the page the
/// spec itself declares. `beside_a_column` says that this text column is one of several, or a table
/// cell: the width the file stores must fit it too.
pub(crate) fn validate_spec_in_width(
    spec: &DocumentSpec,
    _base_dir: &Path,
    body_width_mm: Option<f32>,
    beside_a_column: bool,
) -> Result<(), ComposeError> {
    validate_with(spec, body_width_mm, beside_a_column, false)
}

/// [`validate_spec_in_width`] for a document whose style table was checked elsewhere: the text of
/// one of many shapes that share the table.
pub(crate) fn validate_blocks_in_width(
    spec: &DocumentSpec,
    body_width_mm: f32,
) -> Result<(), ComposeError> {
    validate_with(spec, Some(body_width_mm), false, true)
}

fn validate_with(
    spec: &DocumentSpec,
    body_width_mm: Option<f32>,
    beside_a_column: bool,
    styles_checked: bool,
) -> Result<(), ComposeError> {
    let mut validator = Validator {
        spec,
        issues: Vec::new(),
        blocks: 0,
        runs: 0,
        cells: 0,
        text_chars: 0,
        body_width_override: body_width_mm,
        in_columns: false,
        starts_beside_a_column: beside_a_column,
        beside_a_column,
        stored_body_width: 0,
        styles_checked,
    };
    validator.validate();
    if validator.issues.is_empty() {
        Ok(())
    } else {
        Err(ComposeError::Validation {
            issues: validator.issues,
        })
    }
}

struct Validator<'a> {
    spec: &'a DocumentSpec,
    issues: Vec<SpecIssue>,
    blocks: usize,
    runs: usize,
    cells: usize,
    text_chars: usize,
    body_width_override: Option<f32>,
    /// The blocks belong to the body of a section with several columns anywhere.
    in_columns: bool,
    /// The blocks go into one of several text columns, or a table cell, of an existing document.
    starts_beside_a_column: bool,
    /// The block being checked stands where the body runs in two or more columns, also inside a
    /// table cell there, or goes into a table cell of an existing document.
    beside_a_column: bool,
    /// The body width the file stores for the section being checked, in HWPUNIT.
    stored_body_width: i32,
    styles_checked: bool,
}

impl Validator<'_> {
    fn issue(&mut self, code: &str, path: impl Into<String>, message: impl Into<String>) {
        self.issues.push(SpecIssue {
            code: code.to_string(),
            path: path.into(),
            message: message.into(),
            measured_tenths_mm: None,
        });
    }

    /// A `layout_overflow` issue that also records the measured width (#531).
    fn overflow(&mut self, path: impl Into<String>, measured_mm: f32, message: impl Into<String>) {
        self.issue("layout_overflow", path, message);
        if let Some(issue) = self.issues.last_mut() {
            issue.measured_tenths_mm = measured_mm
                .is_finite()
                .then(|| (f64::from(measured_mm) * 10.0).round() as i64);
        }
    }

    fn validate(&mut self) {
        if self.spec.sections.is_empty() {
            self.issue("required", "$.sections", "at least one section is required");
        }
        if self.spec.sections.len() > MAX_SECTIONS {
            self.issue(
                "limit_exceeded",
                "$.sections",
                format!("at most {MAX_SECTIONS} sections are allowed"),
            );
        }
        self.validate_page(&self.spec.page, "$.page");
        for (name, value, maximum) in [
            (
                "title",
                self.spec.metadata.title.as_deref(),
                MAX_SHORT_TEXT_CHARS,
            ),
            (
                "author",
                self.spec.metadata.author.as_deref(),
                MAX_SHORT_TEXT_CHARS,
            ),
            (
                "subject",
                self.spec.metadata.subject.as_deref(),
                MAX_SHORT_TEXT_CHARS,
            ),
            (
                "keywords",
                self.spec.metadata.keywords.as_deref(),
                MAX_SHORT_TEXT_CHARS,
            ),
            (
                "description",
                self.spec.metadata.description.as_deref(),
                MAX_DESCRIPTION_CHARS,
            ),
        ] {
            if let Some(value) = value
                && value.chars().count() > maximum
            {
                self.issue(
                    "limit_exceeded",
                    format!("$.metadata.{name}"),
                    format!("value cannot exceed {maximum} Unicode scalars"),
                );
            }
        }
        if !self.styles_checked {
            self.validate_styles();
        }
        if self.spec.lists.len() > 256 {
            self.issue("limit_exceeded", "$.lists", "at most 256 lists are allowed");
        }
        for (name, list) in &self.spec.lists {
            let path = format!("$.lists.{name}");
            if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                self.issue(
                    "invalid_name",
                    &path,
                    format!("list name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                );
            }
            if list.levels.is_empty() || list.levels.len() > 7 {
                self.issue(
                    "invalid_list",
                    &path,
                    "list must define between 1 and 7 levels",
                );
            }
            for (index, level) in list.levels.iter().enumerate() {
                let level_path = format!("{path}.levels[{index}]");
                if level.start == 0 {
                    self.issue(
                        "invalid_value",
                        format!("{level_path}.start"),
                        "start must be at least 1",
                    );
                }
                if list.kind == ListKind::Bullet && level.start != 1 {
                    self.issue(
                        "invalid_value",
                        format!("{level_path}.start"),
                        "bullet list start must be 1 because bullets do not count",
                    );
                }
                if level.marker.is_empty() || level.marker.chars().count() > 64 {
                    self.issue(
                        "invalid_value",
                        format!("{level_path}.marker"),
                        "marker must contain 1..=64 characters",
                    );
                }
                match list.kind {
                    ListKind::Ordered if !level.marker.contains("{n}") => self.issue(
                        "invalid_marker",
                        format!("{level_path}.marker"),
                        "ordered marker must contain {n}",
                    ),
                    ListKind::Bullet if level.marker.chars().count() != 1 => self.issue(
                        "invalid_marker",
                        format!("{level_path}.marker"),
                        "bullet marker must be exactly one Unicode scalar",
                    ),
                    _ => {}
                }
                if let Some(style) = &level.style {
                    self.validate_style_ref(style, format!("{level_path}.style"));
                }
            }
        }
        let mut section_ids = BTreeSet::new();
        for (index, section) in self.spec.sections.iter().enumerate() {
            let path = format!("$.sections[{index}]");
            if let Some(page) = &section.page {
                self.validate_page(page, &format!("{path}.page"));
            }
            if let Some(page_number) = &section.page_number {
                self.validate_page_number(page_number, &format!("{path}.page_number"));
            }
            if let Some(id) = &section.id
                && (id.is_empty() || id.chars().count() > MAX_NAME_CHARS)
            {
                self.issue(
                    "invalid_name",
                    format!("{path}.id"),
                    format!("section id must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                );
            } else if let Some(id) = &section.id
                && !section_ids.insert(id)
            {
                self.issue(
                    "duplicate_id",
                    format!("{path}.id"),
                    format!("section id {id:?} is already used"),
                );
            }
            let page = section.page.as_ref().unwrap_or(&self.spec.page);
            let body_width_mm = self
                .body_width_override
                .unwrap_or_else(|| writable_page_width(*page));
            if let Some(header) = &section.header {
                self.validate_header_footer(header, &format!("{path}.header"), 0, body_width_mm);
            }
            if let Some(footer) = &section.footer {
                self.validate_header_footer(footer, &format!("{path}.footer"), 0, body_width_mm);
            }
            self.in_columns = section.multi_column();
            self.stored_body_width = self
                .body_width_override
                .map_or_else(|| page_def(*page).body_width(), mm_to_hwp);
            self.validate_blocks(
                &section.blocks,
                &format!("{path}.blocks"),
                0,
                Some(section),
                body_width_mm,
            );
            self.in_columns = false;
            self.beside_a_column = false;
        }
        if self.blocks > MAX_BLOCKS {
            self.issue(
                "limit_exceeded",
                "$",
                format!(
                    "document contains {} blocks; maximum is {MAX_BLOCKS}",
                    self.blocks
                ),
            );
        }
        if self.runs > MAX_RUNS {
            self.issue(
                "limit_exceeded",
                "$",
                format!(
                    "document contains {} runs; maximum is {MAX_RUNS}",
                    self.runs
                ),
            );
        }
        if self.cells > MAX_TABLE_CELLS {
            self.issue(
                "limit_exceeded",
                "$",
                format!(
                    "document contains {} table cells; maximum is {MAX_TABLE_CELLS}",
                    self.cells
                ),
            );
        }
        if self.text_chars > MAX_TEXT_CHARS {
            self.issue(
                "limit_exceeded",
                "$",
                format!(
                    "document contains {} text characters; maximum is {MAX_TEXT_CHARS}",
                    self.text_chars
                ),
            );
        }
    }

    fn validate_styles(&mut self) {
        if self.spec.styles.len() > 256 {
            self.issue(
                "limit_exceeded",
                "$.styles",
                "at most 256 styles are allowed",
            );
        }
        for (name, style) in &self.spec.styles {
            let path = format!("$.styles.{name}");
            if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                self.issue(
                    "invalid_name",
                    &path,
                    format!("style name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                );
            }
            if let Some(parent) = &style.based_on {
                if parent.is_empty() || parent.chars().count() > MAX_NAME_CHARS {
                    self.issue(
                        "invalid_name",
                        format!("{path}.based_on"),
                        format!("base style name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                    );
                } else if !self.spec.styles.contains_key(parent) {
                    self.issue(
                        "unknown_reference",
                        format!("{path}.based_on"),
                        format!("style {parent:?} does not exist"),
                    );
                }
            }
            self.validate_style(style, &path);
        }
        self.validate_style_cycles();
    }

    fn validate_page(&mut self, page: &PageSpec, path: &str) {
        for (name, value) in [("width_mm", page.width_mm), ("height_mm", page.height_mm)] {
            if !value.is_finite() || !(25.0..=2000.0).contains(&value) {
                self.issue(
                    "invalid_dimension",
                    format!("{path}.{name}"),
                    "page dimension must be finite and within 25..=2000 mm",
                );
            }
        }
        for (name, value) in [
            ("margin_left_mm", page.margin_left_mm),
            ("margin_right_mm", page.margin_right_mm),
            ("margin_top_mm", page.margin_top_mm),
            ("margin_bottom_mm", page.margin_bottom_mm),
            ("margin_header_mm", page.margin_header_mm),
            ("margin_footer_mm", page.margin_footer_mm),
            ("gutter_mm", page.gutter_mm),
        ] {
            if !value.is_finite() || !(0.0..=1000.0).contains(&value) {
                self.issue(
                    "invalid_dimension",
                    format!("{path}.{name}"),
                    "margin must be finite and within 0..=1000 mm",
                );
            }
        }
        let (physical_width, physical_height) = physical_page_size(*page);
        if page.margin_left_mm + page.margin_right_mm + page.gutter_mm >= physical_width {
            self.issue(
                "invalid_page",
                path,
                "horizontal margins and gutter leave no writable width",
            );
        }
        if page.margin_top_mm + page.margin_bottom_mm >= physical_height {
            self.issue(
                "invalid_page",
                path,
                "vertical margins leave no writable height",
            );
        }
    }

    fn validate_style(&mut self, style: &StyleSpec, path: &str) {
        if let Some(size) = style.font_size_pt
            && (!size.is_finite() || !(1.0..=1000.0).contains(&size))
        {
            self.issue(
                "invalid_value",
                format!("{path}.font_size_pt"),
                "font size must be finite and within 1..=1000 pt",
            );
        }
        if let Some(font) = &style.font_family
            && (font.is_empty() || font.chars().count() > 256)
        {
            self.issue(
                "invalid_value",
                format!("{path}.font_family"),
                "font_family must be 1..=256 Unicode scalars",
            );
        }
        for (name, value) in [
            ("margin_left_mm", style.margin_left_mm),
            ("margin_right_mm", style.margin_right_mm),
            ("spacing_before_pt", style.spacing_before_pt),
            ("spacing_after_pt", style.spacing_after_pt),
        ] {
            if let Some(value) = value
                && (!value.is_finite() || !(0.0..=1000.0).contains(&value))
            {
                self.issue(
                    "invalid_value",
                    format!("{path}.{name}"),
                    "value must be finite and within 0..=1000",
                );
            }
        }
        if let Some(value) = style.line_height_percent
            && !(50..=1000).contains(&value)
        {
            self.issue(
                "invalid_value",
                format!("{path}.line_height_percent"),
                "line height must be within 50..=1000 percent",
            );
        }
        if let Some(value) = style.char_width_percent
            && !(50..=200).contains(&value)
        {
            self.issue(
                "invalid_value",
                format!("{path}.char_width_percent"),
                "char width must be an integer within 50..=200 percent",
            );
        }
        if let Some(value) = style.letter_spacing_percent
            && !(-50..=50).contains(&value)
        {
            self.issue(
                "invalid_value",
                format!("{path}.letter_spacing_percent"),
                "letter spacing must be an integer within -50..=50 percent",
            );
        }
        if let Some(value) = style.indent_first_line_mm
            && (!value.is_finite() || !(-1000.0..=1000.0).contains(&value))
        {
            self.issue(
                "invalid_value",
                format!("{path}.indent_first_line_mm"),
                "indent must be finite and within -1000..=1000 mm",
            );
        }
        if let Some(stops) = &style.tab_stops {
            // The TAB_DEF count is a u16, so a longer list has no representation in either writer.
            if stops.len() > usize::from(u16::MAX) {
                self.issue(
                    "invalid_value",
                    format!("{path}.tab_stops"),
                    "a style holds at most 65535 tab stops",
                );
            }
            for (index, stop) in stops.iter().enumerate() {
                if !stop.position_mm.is_finite() || !(0.01..=1000.0).contains(&stop.position_mm) {
                    self.issue(
                        "invalid_value",
                        format!("{path}.tab_stops[{index}].position_mm"),
                        "tab stop position must be finite and within 0.01..=1000 mm",
                    );
                }
            }
        }
        for (name, color) in [
            ("color", style.color.as_deref()),
            ("background", style.background.as_deref()),
        ] {
            if let Some(color) = color
                && parse_color(color).is_none()
            {
                self.issue(
                    "invalid_color",
                    format!("{path}.{name}"),
                    "color must be #RRGGBB",
                );
            }
        }
    }

    fn validate_style_cycles(&mut self) {
        for name in self.spec.styles.keys() {
            let mut seen = BTreeSet::new();
            let mut current = Some(name.as_str());
            while let Some(style_name) = current {
                if !seen.insert(style_name.to_string()) {
                    self.issue(
                        "reference_cycle",
                        format!("$.styles.{name}.based_on"),
                        format!("style inheritance cycle includes {style_name:?}"),
                    );
                    break;
                }
                current = self
                    .spec
                    .styles
                    .get(style_name)
                    .and_then(|style| style.based_on.as_deref());
            }
        }
    }

    fn validate_page_number(&mut self, page_number: &PageNumberSpec, path: &str) {
        if page_number.start == 0 || page_number.start > u32::from(u16::MAX) {
            self.issue(
                "invalid_value",
                format!("{path}.start"),
                format!("start must be within 1..={}", u16::MAX),
            );
        }
        if page_number.format != PageNumberFormat::Decimal {
            self.issue(
                "unsupported_native",
                format!("{path}.format"),
                "v1 native writers currently support decimal page numbers only",
            );
        }
        match (&page_number.prefix, &page_number.suffix) {
            (None, None) => {}
            (Some(prefix), Some(suffix)) if prefix == suffix && prefix.chars().count() == 1 => {}
            _ => self.issue(
                "unsupported_native",
                path,
                "native side characters require equal one-character prefix and suffix",
            ),
        }
    }

    fn validate_header_footer(
        &mut self,
        header_footer: &HeaderFooterSpec,
        path: &str,
        depth: usize,
        body_width_mm: f32,
    ) {
        if !header_footer.first.is_empty() {
            self.issue(
                "unsupported_native",
                format!("{path}.first"),
                "distinct first-page header/footer is not representable by both native writers",
            );
        }
        self.validate_blocks(
            &header_footer.default,
            &format!("{path}.default"),
            depth + 1,
            None,
            body_width_mm,
        );
        self.validate_blocks(
            &header_footer.first,
            &format!("{path}.first"),
            depth + 1,
            None,
            body_width_mm,
        );
        self.validate_blocks(
            &header_footer.odd,
            &format!("{path}.odd"),
            depth + 1,
            None,
            body_width_mm,
        );
        self.validate_blocks(
            &header_footer.even,
            &format!("{path}.even"),
            depth + 1,
            None,
            body_width_mm,
        );
    }

    fn validate_columns(&mut self, columns: &ColumnsSpec, path: &str, full_width_mm: f32) -> f32 {
        if !(1..=4).contains(&columns.count) {
            self.issue(
                "invalid_value",
                format!("{path}.count"),
                "choose a column count from 1 to 4",
            );
        }
        // A gap that leaves no column is refused below. The blocks in it are still checked, against no
        // width and not against a negative one.
        let width = columns.column_width_mm(full_width_mm).max(0.0);
        if !(0.0..=115.0).contains(&columns.gap_mm)
            || (columns.count == 1 && columns.gap_mm != 0.0)
            || (columns.count <= 1 && mm_to_hwp(width) <= 0)
        {
            self.issue("invalid_value", format!("{path}.gap_mm"),
                "choose a gap of 0 to 115 mm that leaves room for every column, or zero for one column");
        } else if columns.count > 1 && columns.stored_line_width(self.stored_body_width) < 4 {
            // Widths and gaps are rounded one by one when they are stored, so a gap that leaves
            // a sliver in millimetres can still leave nothing in the file. A stored line is
            // rounded down to 4 HWPUNIT, so a narrower column has no line either.
            let count = i32::from(columns.count);
            let body_mm = hwpunit_to_mm_f32(self.stored_body_width);
            let largest = self
                .stored_body_width
                .saturating_sub(4 * count)
                .div_euclid(count - 1);
            let message = if largest < 0 {
                format!(
                    "the {body_mm:.3} mm body has no room for {count} columns, even without a gap; reduce the page margins or the column count"
                )
            } else {
                // The largest gap in thousandths of a millimetre that is stored as `largest`.
                let mut thousandths = (hwpunit_to_mm_f32(largest) * 1000.0).ceil() + 3.0;
                while thousandths > 0.0 && mm_to_hwp(thousandths / 1000.0) > largest {
                    thousandths -= 1.0;
                }
                format!(
                    "gap_mm {} leaves no room for {count} columns: the gaps take {:.3} mm of the {body_mm:.3} mm body; choose a gap of at most {:.3} mm",
                    columns.gap_mm,
                    hwpunit_to_mm_f32(mm_to_hwp(columns.gap_mm).saturating_mul(count - 1)),
                    thousandths / 1000.0
                )
            };
            self.issue("invalid_value", format!("{path}.gap_mm"), message);
        }
        if let Some(edge) = &columns.divider {
            if columns.count == 1 {
                self.issue(
                    "invalid_value",
                    format!("{path}.divider"),
                    "omit the divider for one column",
                );
            }
            if edge.style != "solid" {
                self.issue(
                    "invalid_border",
                    format!("{path}.divider.style"),
                    "use a solid column divider",
                );
            }
            if edge.width_mm.is_none() || edge.width().is_none() {
                self.issue(
                    "invalid_border",
                    format!("{path}.divider.width_mm"),
                    "choose a standard HWP line width such as 0.12 mm",
                );
            }
            if edge.color.as_deref().and_then(parse_color).is_none() {
                self.issue(
                    "invalid_color",
                    format!("{path}.divider.color"),
                    "use a #RRGGBB divider color",
                );
            }
        }
        width
    }

    fn validate_blocks(
        &mut self,
        blocks: &[BlockSpec],
        path: &str,
        depth: usize,
        section: Option<&SectionSpec>,
        full_width_mm: f32,
    ) {
        if depth > MAX_NESTING {
            self.issue(
                "limit_exceeded",
                path,
                format!("block nesting exceeds {MAX_NESTING}"),
            );
            return;
        }
        let initial_width =
            section
                .and_then(|s| s.columns.as_ref())
                .map_or(full_width_mm, |columns| {
                    let at = path.strip_suffix(".blocks").unwrap_or(path);
                    self.validate_columns(columns, &format!("{at}.columns"), full_width_mm)
                });
        let mut body_width_mm = initial_width;
        // A cell keeps the columns of the body block that holds it.
        let initial_beside = self.starts_beside_a_column
            || section.is_some_and(|s| s.columns.as_ref().is_some_and(|columns| columns.count > 1));
        if section.is_some() {
            self.beside_a_column = initial_beside;
        }
        self.blocks = self.blocks.saturating_add(blocks.len());
        for (index, block) in blocks.iter().enumerate() {
            let block_path = format!("{path}[{index}]");
            match block {
                BlockSpec::Paragraph {
                    style, list, runs, ..
                } => {
                    if let Some(style) = style {
                        self.validate_style_ref(style, format!("{block_path}.style"));
                    }
                    if let Some(list_ref) = list {
                        if list_ref.name.is_empty()
                            || list_ref.name.chars().count() > MAX_NAME_CHARS
                        {
                            self.issue(
                                "invalid_name",
                                format!("{block_path}.list.name"),
                                format!("list name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                            );
                        }
                        match self.spec.lists.get(&list_ref.name) {
                            None => self.issue(
                                "unknown_reference",
                                format!("{block_path}.list.name"),
                                format!("list {:?} does not exist", list_ref.name),
                            ),
                            Some(list) if usize::from(list_ref.level) >= list.levels.len() => {
                                self.issue(
                                    "invalid_reference",
                                    format!("{block_path}.list.level"),
                                    format!(
                                        "level {} is outside list {:?}",
                                        list_ref.level, list_ref.name
                                    ),
                                );
                            }
                            _ => {}
                        }
                    }
                    if runs.is_empty() {
                        self.issue(
                            "required",
                            format!("{block_path}.runs"),
                            "paragraph requires at least one run",
                        );
                    }
                    self.runs = self.runs.saturating_add(runs.len());
                    for (run_index, run) in runs.iter().enumerate() {
                        self.validate_run(
                            run,
                            &format!("{block_path}.runs[{run_index}]"),
                            body_width_mm,
                        );
                    }
                }
                BlockSpec::Table { caption, id, .. } => {
                    if let Some(caption) = caption {
                        self.validate_caption(caption, &format!("{block_path}.caption"));
                    }
                    if let Some(id) = id
                        && (id.is_empty() || id.chars().count() > MAX_NAME_CHARS)
                    {
                        self.issue(
                            "range",
                            format!("{block_path}.id"),
                            format!("id must contain 1..={MAX_NAME_CHARS} characters"),
                        );
                    }
                    self.validate_table(block, &block_path, depth, body_width_mm);
                }
                BlockSpec::Image {
                    path,
                    width_mm,
                    height_mm,
                    alt,
                    caption,
                    id,
                    ..
                } => {
                    if let Some(caption) = caption {
                        self.validate_caption(caption, &format!("{block_path}.caption"));
                    }
                    if let Some(id) = id
                        && (id.is_empty() || id.chars().count() > MAX_NAME_CHARS)
                    {
                        self.issue(
                            "range",
                            format!("{block_path}.id"),
                            format!("id must contain 1..={MAX_NAME_CHARS} characters"),
                        );
                    }
                    self.validate_positive_dimension(*width_mm, &format!("{block_path}.width_mm"));
                    if is_wider(*width_mm, body_width_mm) {
                        self.overflow(
                            format!("{block_path}.width_mm"),
                            *width_mm,
                            format!(
                                "image width exceeds available column width {body_width_mm:.3} mm; reduce width_mm to fit or place the image in a wider column"
                            ),
                        );
                    }
                    if let Some(height) = height_mm {
                        self.validate_positive_dimension(
                            *height,
                            &format!("{block_path}.height_mm"),
                        );
                    }
                    self.validate_asset(path, &format!("{block_path}.path"));
                    if alt
                        .as_ref()
                        .is_some_and(|alt| alt.chars().count() > MAX_SHORT_TEXT_CHARS)
                    {
                        self.issue(
                            "limit_exceeded",
                            format!("{block_path}.alt"),
                            format!(
                                "alt text cannot exceed {MAX_SHORT_TEXT_CHARS} Unicode scalars"
                            ),
                        );
                    }
                    if alt.as_ref().is_some_and(|alt| !alt.is_empty()) {
                        self.issue(
                            "unsupported_native",
                            format!("{block_path}.alt"),
                            "image alt text is not representable by both native writers in v1",
                        );
                    }
                }
                BlockSpec::Chart {
                    width_mm,
                    height_mm,
                    data,
                } => {
                    self.validate_positive_dimension(*width_mm, &format!("{block_path}.width_mm"));
                    self.validate_positive_dimension(
                        *height_mm,
                        &format!("{block_path}.height_mm"),
                    );
                    if is_wider(*width_mm, body_width_mm) {
                        self.overflow(
                            format!("{block_path}.width_mm"),
                            *width_mm,
                            format!(
                                "chart exceeds the available column width {body_width_mm:.3} mm; reduce width_mm to fit or place the chart in a wider column"
                            ),
                        );
                    }
                    if let Err(message) = hwpx::validate_chart_part(data) {
                        self.issue("invalid_value", format!("{block_path}.data"), message);
                    }
                }
                BlockSpec::Equation {
                    script,
                    width_mm: Some(width_mm),
                    height_mm,
                } => {
                    if script.is_empty() {
                        self.issue(
                            "invalid_value",
                            format!("{block_path}.script"),
                            "equation script cannot be empty",
                        );
                    }
                    if script.chars().count() > MAX_EQUATION_CHARS {
                        self.issue(
                            "limit_exceeded",
                            format!("{block_path}.script"),
                            format!(
                                "equation script cannot exceed {MAX_EQUATION_CHARS} characters"
                            ),
                        );
                    }
                    self.validate_positive_dimension(*width_mm, &format!("{block_path}.width_mm"));
                    if let Some(height) = height_mm {
                        self.validate_positive_dimension(
                            *height,
                            &format!("{block_path}.height_mm"),
                        );
                    }
                }
                BlockSpec::Equation {
                    script,
                    width_mm: None,
                    height_mm,
                } => {
                    if script.is_empty() {
                        self.issue(
                            "invalid_value",
                            format!("{block_path}.script"),
                            "equation script cannot be empty",
                        );
                    }
                    if script.chars().count() > MAX_EQUATION_CHARS {
                        self.issue(
                            "limit_exceeded",
                            format!("{block_path}.script"),
                            format!(
                                "equation script cannot exceed {MAX_EQUATION_CHARS} characters"
                            ),
                        );
                    }
                    if let Some(height) = height_mm {
                        self.validate_positive_dimension(
                            *height,
                            &format!("{block_path}.height_mm"),
                        );
                    }
                }
                BlockSpec::Field { name, value, style } => {
                    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                        self.issue(
                            "invalid_value",
                            format!("{block_path}.name"),
                            format!("field name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                        );
                    }
                    self.text_chars = self.text_chars.saturating_add(value.chars().count());
                    if value.chars().count() > MAX_SHORT_TEXT_CHARS {
                        self.issue(
                            "limit_exceeded",
                            format!("{block_path}.value"),
                            format!(
                                "field value cannot exceed {MAX_SHORT_TEXT_CHARS} Unicode scalars"
                            ),
                        );
                    }
                    if contains_disallowed_text_control(value) {
                        self.issue(
                            "invalid_text",
                            format!("{block_path}.value"),
                            "control characters are not allowed; use explicit break blocks",
                        );
                    }
                    if let Some(style) = style {
                        self.validate_style_ref(style, format!("{block_path}.style"));
                    }
                }
                BlockSpec::Break {
                    kind: BreakKind::Section,
                } if section.is_none() => self.issue(
                    "unsupported_context",
                    &block_path,
                    "section break is not allowed inside a header, footer, or table cell",
                ),
                BlockSpec::Break {
                    kind: BreakKind::Section,
                } => {
                    body_width_mm = initial_width;
                    self.beside_a_column = initial_beside;
                }
                BlockSpec::Break { .. } => {}
                BlockSpec::Columns(columns) => {
                    if section.is_none() {
                        self.issue(
                            "unsupported_context",
                            &block_path,
                            "place column changes in the section body",
                        );
                    }
                    if matches!(
                        blocks.get(index + 1),
                        None | Some(BlockSpec::Columns(_) | BlockSpec::Break { .. })
                    ) {
                        self.issue(
                            "invalid_value",
                            &block_path,
                            "follow a column change with a content block",
                        );
                    }
                    body_width_mm = self.validate_columns(columns, &block_path, full_width_mm);
                    if section.is_some() {
                        self.beside_a_column = columns.count > 1;
                    }
                }
            }
        }
    }

    fn validate_run(&mut self, run: &RunSpec, path: &str, body_width_mm: f32) {
        match run {
            RunSpec::Text {
                text,
                style,
                format,
            } => {
                self.text_chars = self.text_chars.saturating_add(text.chars().count());
                if text.chars().count() > MAX_TEXT_CHARS {
                    self.issue(
                        "limit_exceeded",
                        format!("{path}.text"),
                        format!("one text run cannot exceed {MAX_TEXT_CHARS} characters"),
                    );
                }
                if contains_disallowed_text_control(text) {
                    self.issue(
                        "invalid_text",
                        format!("{path}.text"),
                        "control characters are not allowed; use line_break runs",
                    );
                }
                if let Some(style) = style {
                    self.validate_style_ref(style, format!("{path}.style"));
                }
                self.validate_run_format(format, path);
            }
            RunSpec::Hyperlink { text, url } => {
                let len = text.chars().count();
                self.text_chars = self.text_chars.saturating_add(len);
                if len > MAX_SHORT_TEXT_CHARS
                    || text.trim().is_empty()
                    || invalid_hyperlink_chars(text)
                {
                    self.issue("invalid_text", format!("{path}.text"),
                        "공백만 있는 링크, 줄바꿈, 제어 문자, U+FFFE, U+FFFF는 허용되지 않습니다. 한 줄로 표시할 문구를 1~4096자로 입력하세요.");
                }
                if !validate_hyperlink_url(url) {
                    self.issue("invalid_value", format!("{path}.url"),
                        "호스트가 있는 HTTPS 주소를 1~4096자로 입력하세요. 사용자 정보, 공백, 제어 문자, U+FFFE, U+FFFF는 제외하세요.");
                }
            }
            RunSpec::Field { name, value, style } => {
                if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                    self.issue(
                        "invalid_value",
                        format!("{path}.name"),
                        format!("field name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
                    );
                }
                self.text_chars = self.text_chars.saturating_add(value.chars().count());
                if value.chars().count() > MAX_SHORT_TEXT_CHARS {
                    self.issue(
                        "limit_exceeded",
                        format!("{path}.value"),
                        format!("field value cannot exceed {MAX_SHORT_TEXT_CHARS} Unicode scalars"),
                    );
                }
                if contains_disallowed_text_control(value) {
                    self.issue(
                        "invalid_text",
                        format!("{path}.value"),
                        "control characters are not allowed; use line_break runs",
                    );
                }
                if let Some(style) = style {
                    self.validate_style_ref(style, format!("{path}.style"));
                }
            }
            RunSpec::Equation {
                script,
                width_mm,
                height_mm,
            } => {
                if script.is_empty() {
                    self.issue(
                        "invalid_value",
                        format!("{path}.script"),
                        "equation script cannot be empty",
                    );
                }
                if script.chars().count() > MAX_EQUATION_CHARS {
                    self.issue(
                        "limit_exceeded",
                        format!("{path}.script"),
                        format!("equation script cannot exceed {MAX_EQUATION_CHARS} characters"),
                    );
                }
                if let Some(width) = width_mm {
                    self.validate_positive_dimension(*width, &format!("{path}.width_mm"));
                }
                if let Some(height) = height_mm {
                    self.validate_positive_dimension(*height, &format!("{path}.height_mm"));
                }
            }
            RunSpec::Image {
                path: asset,
                width_mm,
                height_mm,
                alt,
            } => {
                self.validate_positive_dimension(*width_mm, &format!("{path}.width_mm"));
                if is_wider(*width_mm, body_width_mm) {
                    self.overflow(
                        format!("{path}.width_mm"),
                        *width_mm,
                        format!("image width exceeds available column width {body_width_mm:.3} mm; reduce width_mm to fit or place the image in a wider column"),
                    );
                }
                if let Some(height) = height_mm {
                    self.validate_positive_dimension(*height, &format!("{path}.height_mm"));
                }
                self.validate_asset(asset, &format!("{path}.path"));
                if alt
                    .as_ref()
                    .is_some_and(|alt| alt.chars().count() > MAX_SHORT_TEXT_CHARS)
                {
                    self.issue(
                        "limit_exceeded",
                        format!("{path}.alt"),
                        format!("alt text cannot exceed {MAX_SHORT_TEXT_CHARS} Unicode scalars"),
                    );
                }
                if alt.as_ref().is_some_and(|alt| !alt.is_empty()) {
                    self.issue(
                        "unsupported_native",
                        format!("{path}.alt"),
                        "image alt text is not representable by both native writers in v1",
                    );
                }
            }
            RunSpec::LineBreak => {}
        }
    }

    fn validate_run_format(&mut self, format: &RunFormatSpec, path: &str) {
        if let Some(size) = format.font_size_pt
            && (!size.is_finite() || !(1.0..=1000.0).contains(&size))
        {
            self.issue(
                "invalid_value",
                format!("{path}.font_size_pt"),
                "font size must be finite and within 1..=1000 pt",
            );
        }
        if let Some(font) = &format.font_family
            && (font.is_empty() || font.chars().count() > 256)
        {
            self.issue(
                "invalid_value",
                format!("{path}.font_family"),
                "font_family must be 1..=256 Unicode scalars",
            );
        }
        if let Some(value) = format.char_width_percent
            && !(50..=200).contains(&value)
        {
            self.issue(
                "invalid_value",
                format!("{path}.char_width_percent"),
                "char width must be an integer within 50..=200 percent",
            );
        }
        if let Some(value) = format.letter_spacing_percent
            && !(-50..=50).contains(&value)
        {
            self.issue(
                "invalid_value",
                format!("{path}.letter_spacing_percent"),
                "letter spacing must be an integer within -50..=50 percent",
            );
        }
        for (name, color) in [
            ("color", format.color.as_deref()),
            ("background", format.background.as_deref()),
        ] {
            if let Some(color) = color
                && parse_color(color).is_none()
            {
                self.issue(
                    "invalid_color",
                    format!("{path}.{name}"),
                    "color must be #RRGGBB",
                );
            }
        }
    }

    fn validate_margins(&mut self, margins: TableMargins, path: &str) {
        if let Some(i) = margins.invalid_side() {
            let at = match margins {
                TableMargins::All(_) => path.to_owned(),
                TableMargins::Sides(_) => format!("{path}[{i}]"),
            };
            self.issue(
                "invalid_dimension",
                at,
                "margin must be within 0..=231.19 mm",
            );
        }
    }

    fn validate_cell_format(&mut self, format: &CellFormatSpec, path: &str) {
        if let Some(fill) = &format.fill
            && fill != "none"
            && parse_color(fill).is_none()
        {
            self.issue(
                "invalid_color",
                format!("{path}.fill"),
                "fill must be #RRGGBB or none",
            );
        }
        if let Some(padding) = format.padding_mm {
            self.validate_margins(padding, &format!("{path}.padding_mm"));
        }
        if !matches!(
            format.vertical_align.as_deref(),
            None | Some("top" | "middle" | "bottom")
        ) {
            self.issue(
                "invalid_alignment",
                format!("{path}.vertical_align"),
                "expected top, middle or bottom",
            );
        }
        if let Some(borders) = &format.borders {
            for (side, edge) in ["left", "right", "top", "bottom"]
                .into_iter()
                .zip(borders.sides())
            {
                let Some(edge) = edge else { continue };
                let at = format!("{path}.borders.{side}");
                if edge.line_type().is_none() {
                    self.issue(
                        "invalid_border",
                        format!("{at}.style"),
                        "expected none, solid, dashed, dotted or double",
                    );
                }
                if edge.width().is_none() {
                    self.issue(
                        "invalid_border",
                        format!("{at}.width_mm"),
                        "choose a border width of 0.1, 0.12, 0.15, 0.2, 0.25, 0.3, 0.4, 0.5, 0.6, 0.7, 1, 1.5, 2, 3, 4, 5 mm",
                    );
                }
                if let Some(color) = &edge.color
                    && parse_color(color).is_none()
                {
                    self.issue(
                        "invalid_color",
                        format!("{at}.color"),
                        "color must be #RRGGBB",
                    );
                }
            }
        }
    }

    fn padded_cell_width(
        &mut self,
        span: &[TableColumnSpec],
        left: u16,
        right: u16,
        source: impl FnOnce() -> (String, &'static str),
    ) -> f32 {
        let usable = writable_cell_width(span, left, right);
        if usable <= 0 {
            let (path, source) = source();
            let left_mm = hwpunit_to_mm_f32(i32::from(left));
            let right_mm = hwpunit_to_mm_f32(i32::from(right));
            self.issue(
                "invalid_dimension",
                path,
                format!("{source} padding (left {left_mm:.3} mm, right {right_mm:.3} mm) leaves no writable width. Please widen the column or set a smaller padding_mm"),
            );
        }
        hwpunit_to_mm_f32(usable.max(0))
    }

    fn validate_table_rows(&mut self, rows: &[TableRowSpec], headers: usize, path: &str) {
        let mut height = 0i64;
        for (row_index, row) in rows.iter().enumerate() {
            let row_path = format!("{path}.rows[{row_index}]");
            if let Some(defaults) = &row.cell_defaults {
                self.validate_cell_format(defaults, &format!("{row_path}.cell_defaults"));
            }
            if let Some(mm) = row.height_mm {
                self.validate_positive_dimension(mm, &format!("{row_path}.height_mm"));
            }
            height += i64::from(row.height_mm.map_or(1700, mm_to_hwp));
            if row_index >= headers && row.header == Some(true) {
                self.issue(
                    "invalid_header",
                    format!("{row_path}.header"),
                    "header rows must form a leading group",
                );
            }
            if row.cells.is_empty() {
                self.issue(
                    "invalid_table",
                    &row_path,
                    "rows with no starting cells are unsupported. For a row fully covered by spans, shorten the covering row_span values or drop the row and adjust the spans",
                );
            }
        }
        if height > i64::from(i32::MAX) {
            self.issue(
                "invalid_dimension",
                format!("{path}.rows"),
                "table height exceeds the native range",
            );
        }
    }

    fn validate_table(&mut self, block: &BlockSpec, path: &str, depth: usize, body_width_mm: f32) {
        let BlockSpec::Table {
            width_mm,
            columns,
            rows,
            cell_defaults,
            align,
            outer_margin_mm,
            ..
        } = block
        else {
            unreachable!()
        };
        if !matches!(align.as_deref(), None | Some("left" | "center" | "right")) {
            self.issue(
                "invalid_alignment",
                format!("{path}.align"),
                "expected left, center or right",
            );
        }
        if let Some(defaults) = cell_defaults {
            self.validate_cell_format(defaults, &format!("{path}.cell_defaults"));
        }
        if let Some(margin) = outer_margin_mm {
            self.validate_margins(*margin, &format!("{path}.outer_margin_mm"));
        }
        if columns.is_empty() || columns.len() > usize::from(u16::MAX) {
            self.issue(
                "invalid_table",
                format!("{path}.columns"),
                "table requires 1..=65535 columns",
            );
            return;
        }
        if rows.is_empty() || rows.len() > usize::from(u16::MAX) {
            self.issue(
                "invalid_table",
                format!("{path}.rows"),
                "table requires 1..=65535 rows",
            );
            return;
        }
        let Some(grid_cells) = rows.len().checked_mul(columns.len()) else {
            self.issue(
                "limit_exceeded",
                path,
                "table grid dimensions overflow addressable memory",
            );
            return;
        };
        if grid_cells > MAX_TABLE_CELLS {
            self.issue(
                "limit_exceeded",
                path,
                format!("table grid has {grid_cells} slots; maximum is {MAX_TABLE_CELLS}"),
            );
            return;
        }
        let mut column_sum = 0.0_f32;
        for (index, column) in columns.iter().enumerate() {
            self.validate_positive_dimension(
                column.width_mm,
                &format!("{path}.columns[{index}].width_mm"),
            );
            column_sum += column.width_mm;
        }
        // The file stores each column rounded by itself, so a table of many columns can be stored
        // wider than its lengths add up to. In a text column it would reach into the next one, and in
        // a table cell past its margin.
        // Across the full body the difference stays in the page margin, and an exact fit is common.
        let stored_sum = columns_width(columns);
        let beside_a_column = self.beside_a_column;
        let too_wide = is_wider(column_sum, body_width_mm)
            || beside_a_column && stored_sum > width_limit(body_width_mm);
        // Lengths that look equal need the numbers that differ: each total that is over the limit, the
        // converted one and, where the check above reads it, the stored one. The limit is the nominal one:
        // the page can store its columns a unit wider or narrower. It is not given as the value of the
        // width in mm, which the message rounds.
        let compared = |length_mm: f32, stored: i32| {
            let limit = width_limit(body_width_mm);
            let converted = mm_to_hwp(length_mm);
            let total = if !beside_a_column || stored <= limit {
                format!("the total is {converted}")
            } else if converted > limit && converted != stored {
                format!("the total is {converted} HWPUNIT, the file stores the total as {stored}")
            } else {
                format!("the file stores the total as {stored}")
            };
            format!("{total} HWPUNIT, and at most {limit} HWPUNIT fits")
        };
        if let Some(margins) = outer_margin_mm {
            let [left, right, ..] = margins.sides();
            let [stored_left, stored_right, ..] = margins.units().map(i32::from);
            let outer = column_sum + left + right;
            let stored_outer = stored_sum
                .saturating_add(stored_left)
                .saturating_add(stored_right);
            if !too_wide
                && (is_wider(outer, body_width_mm)
                    || beside_a_column && stored_outer > width_limit(body_width_mm))
            {
                self.overflow(
                    format!("{path}.outer_margin_mm"),
                    outer,
                    format!(
                        "table and outer margins total {outer:.3} mm; available column width is {body_width_mm:.3} mm; reduce the left and right margins or the column widths, or place the table in a wider column ({})",
                        compared(outer, stored_outer)
                    ),
                );
            }
        }
        if too_wide {
            // The sum is not rounded: the message about `width_mm` below gives the same number (#1039).
            self.overflow(
                format!("{path}.columns"),
                column_sum,
                format!(
                    "column widths total {column_sum} mm; available column width is {body_width_mm:.3} mm; reduce the column widths to fit or place the table in a wider column ({})",
                    compared(column_sum, stored_sum)
                ),
            );
        }
        if let Some(width) = *width_mm {
            self.validate_positive_dimension(width, &format!("{path}.width_mm"));
            // Three decimals can round to a width that passes, so both messages show enough digits to
            // give the same number back.
            if is_wider(width, body_width_mm) {
                self.overflow(
                    format!("{path}.width_mm"),
                    width,
                    format!(
                        "table width {width} mm ({} HWPUNIT) exceeds available column width {body_width_mm:.3} mm (at most {} HWPUNIT); reduce width_mm and the column widths to fit or place the table in a wider column",
                        mm_to_hwp(width),
                        width_limit(body_width_mm)
                    ),
                );
            }
            if (width - column_sum).abs() > 0.01 {
                // Not rounded: the rounded sum can be a HWPUNIT wider and be refused itself (#1039).
                // A dimension is at most 2000 mm, and columns can add up to more than that.
                let usable = column_sum.min(2000.0);
                let message = if (usable - column_sum).abs() > 0.01 {
                    format!(
                        "table width {width} mm must equal column sum {column_sum} mm, which is more than a width may be (2000 mm); reduce the column widths"
                    )
                } else if usable < column_sum {
                    format!(
                        "table width {width} mm must equal column sum {column_sum} mm (less than 0.01 mm apart); a width may be at most {usable} mm"
                    )
                } else {
                    format!("table width {width} mm must equal column sum {column_sum} mm")
                };
                self.issue("inconsistent_width", format!("{path}.width_mm"), message);
            }
        }
        let mut occupied = vec![vec![false; columns.len()]; rows.len()];
        let headers = rows
            .iter()
            .take_while(|row| row.header == Some(true))
            .count();
        let formatted = cell_defaults.is_some()
            || align.is_some()
            || outer_margin_mm.is_some()
            || rows.iter().any(|row| {
                row.cell_defaults.is_some()
                    || row.header.is_some()
                    || row.height_mm.is_some()
                    || row
                        .cells
                        .iter()
                        .any(|cell| cell.format != CellFormatSpec::default())
            });
        self.validate_table_rows(rows, headers, path);
        for (row_index, row) in rows.iter().enumerate() {
            let mut cursor = 0usize;
            for (cell_index, cell) in row.cells.iter().enumerate() {
                self.cells = self.cells.saturating_add(1);
                while cursor < columns.len() && occupied[row_index][cursor] {
                    cursor += 1;
                }
                let cell_path = format!("{path}.rows[{row_index}].cells[{cell_index}]");
                self.validate_cell_format(&cell.format, &cell_path);
                let col_span = usize::from(cell.col_span);
                let row_span = usize::from(cell.row_span);
                if col_span == 0 || row_span == 0 {
                    self.issue(
                        "invalid_span",
                        &cell_path,
                        "col_span and row_span must be at least 1",
                    );
                    continue;
                }
                let Some(col_end) = cursor.checked_add(col_span) else {
                    self.issue("invalid_span", &cell_path, "column span overflows");
                    continue;
                };
                let Some(row_end) = row_index.checked_add(row_span) else {
                    self.issue("invalid_span", &cell_path, "row span overflows");
                    continue;
                };
                if col_end > columns.len() || row_end > rows.len() {
                    self.issue(
                        "invalid_span",
                        &cell_path,
                        "cell span exceeds the table grid",
                    );
                    continue;
                }
                if row_index < headers && row_end > headers {
                    self.issue(
                        "invalid_header",
                        format!("{cell_path}.row_span"),
                        "a merge cannot cross the header boundary",
                    );
                }
                let overlaps = occupied[row_index..row_end]
                    .iter()
                    .any(|row| row[cursor..col_end].iter().any(|occupied| *occupied));
                if overlaps {
                    self.issue(
                        "overlapping_span",
                        &cell_path,
                        "cell overlaps an earlier row or column span",
                    );
                    continue;
                }
                for row in &mut occupied[row_index..row_end] {
                    row[cursor..col_end].fill(true);
                }
                let span = &columns[cursor..col_end];
                let content_width_mm = if formatted {
                    let [left, right, ..] = cell.margins(row, cell_defaults.as_deref());
                    self.padded_cell_width(span, left, right, || {
                        if cell.format.padding_mm.is_some() {
                            (format!("{cell_path}.padding_mm"), "cell")
                        } else if row
                            .cell_defaults
                            .as_ref()
                            .and_then(|f| f.padding_mm)
                            .is_some()
                        {
                            (
                                format!("{path}.rows[{row_index}].cell_defaults.padding_mm"),
                                "row",
                            )
                        } else if cell_defaults.as_ref().and_then(|f| f.padding_mm).is_some() {
                            (format!("{path}.cell_defaults.padding_mm"), "table")
                        } else {
                            (cell_path.clone(), "inherited default")
                        }
                    })
                } else if self.in_columns || self.body_width_override.is_some() {
                    // A wider object would reach the text of the next column (#881) or out of the
                    // place it is inserted into (#996). Unlike a formatted cell, one without any
                    // writable width is not refused by itself. The branch below is for a body of one
                    // column: a plain table there holds an image up to the body width, unlike a 2.1
                    // visual in the same cell.
                    let [left, right, ..] = cell.margins(row, cell_defaults.as_deref());
                    hwpunit_to_mm_f32(writable_cell_width(span, left, right).max(0))
                } else {
                    body_width_mm
                };
                // In inserted blocks a cell ends at its margin as a text column ends at the next one,
                // as where the blocks go into a cell of the document (#996).
                self.beside_a_column |= self.body_width_override.is_some();
                self.validate_blocks(
                    &cell.blocks,
                    &format!("{cell_path}.blocks"),
                    depth + 1,
                    None,
                    content_width_mm,
                );
                self.beside_a_column = beside_a_column;
                cursor = col_end;
            }
            if occupied[row_index].iter().any(|occupied| !occupied) {
                self.issue(
                    "incomplete_table_row",
                    format!("{path}.rows[{row_index}]"),
                    "row does not cover every table column",
                );
            }
        }
    }

    fn validate_style_ref(&mut self, style: &str, path: String) {
        if style.is_empty() || style.chars().count() > MAX_NAME_CHARS {
            self.issue(
                "invalid_name",
                path,
                format!("style name must be 1..={MAX_NAME_CHARS} Unicode scalars"),
            );
        } else if !self.spec.styles.contains_key(style) {
            self.issue(
                "unknown_reference",
                path,
                format!("style {style:?} does not exist"),
            );
        }
    }

    fn validate_positive_dimension(&mut self, value: f32, path: &str) {
        if !value.is_finite() || !(0.01..=2000.0).contains(&value) {
            self.issue(
                "invalid_dimension",
                path,
                "dimension must be finite and within 0.01..=2000 mm",
            );
        }
    }

    fn validate_caption(&mut self, caption: &CaptionSpec, path: &str) {
        if caption.text.trim().is_empty() {
            self.issue(
                "required",
                format!("{path}.text"),
                "caption text must not be empty",
            );
        }
        if caption.text.chars().count() > MAX_SHORT_TEXT_CHARS {
            self.issue(
                "range",
                format!("{path}.text"),
                format!("caption text exceeds {MAX_SHORT_TEXT_CHARS} characters"),
            );
        }
        if let Some(english) = &caption.caption_en
            && (english.trim().is_empty() || english.chars().count() > MAX_SHORT_TEXT_CHARS)
        {
            self.issue(
                "range",
                format!("{path}.caption_en"),
                format!("English caption must contain 1..={MAX_SHORT_TEXT_CHARS} characters"),
            );
        }
        // A caption is written as plain text. U+0000 to U+001F read back as something else, and
        // the HWPX writer drops U+FFFE and U+FFFF, which XML does not allow.
        for (field, text) in [
            ("text", Some(&caption.text)),
            ("caption_en", caption.caption_en.as_ref()),
        ] {
            let refused = |c| matches!(c, '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}');
            if text.is_some_and(|text| text.chars().any(refused)) {
                self.issue(
                    "invalid_value",
                    format!("{path}.{field}"),
                    "a caption cannot store control characters; remove the line breaks, tabs, \
                     other characters below U+0020, U+FFFE and U+FFFF",
                );
            }
        }
    }

    fn validate_asset(&mut self, asset: &Path, path: &str) {
        if asset.as_os_str().is_empty()
            || asset.to_string_lossy().chars().count() > MAX_SHORT_TEXT_CHARS
        {
            self.issue(
                "invalid_asset",
                path,
                format!("asset path must contain 1..={MAX_SHORT_TEXT_CHARS} Unicode scalars"),
            );
            return;
        }
        if crate::asset_snapshot::validate_relative_path(asset).is_err() {
            self.issue(
                "invalid_asset_path",
                path,
                "asset path must contain only relative normal components",
            );
        }
    }
}

fn parse_color(value: &str) -> Option<u32> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    let red = (rgb >> 16) & 0xff;
    let green = (rgb >> 8) & 0xff;
    let blue = rgb & 0xff;
    Some((blue << 16) | (green << 8) | red)
}

fn writable_page_width(page: PageSpec) -> f32 {
    let (physical_width, _) = physical_page_size(page);
    physical_width - page.margin_left_mm - page.margin_right_mm - page.gutter_mm
}

fn physical_page_size(page: PageSpec) -> (f32, f32) {
    match page.orientation {
        PageOrientation::Portrait => (
            page.width_mm.min(page.height_mm),
            page.width_mm.max(page.height_mm),
        ),
        PageOrientation::Landscape => (
            page.width_mm.max(page.height_mm),
            page.width_mm.min(page.height_mm),
        ),
    }
}

// XML 1.0 excludes U+FFFE and U+FFFF. Reject them before HWPX escaping
// can drop part of the label or destination, with the same rule for HWP.
fn invalid_hyperlink_chars(value: &str) -> bool {
    static INVALID: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[\p{Cc}\p{Zl}\p{Zp}￾￿]").unwrap());
    INVALID.is_match(value)
}

// Check the authored authority before URL parsing can repair missing slashes,
// strip whitespace or discard empty credentials. Keep the original spelling.
fn validate_hyperlink_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    scheme.eq_ignore_ascii_case("https")
        && !authority.is_empty()
        && !authority.contains(['@', '\\'])
        && url.chars().count() <= MAX_SHORT_TEXT_CHARS
        && !url.chars().any(char::is_whitespace)
        && !invalid_hyperlink_chars(url)
        && url::Url::parse(url).is_ok_and(|parsed| parsed.has_host())
}

fn contains_disallowed_text_control(value: &str) -> bool {
    value
        .chars()
        .any(|character| character.is_control() && character != '\t')
}

/// Whether any block, at any table-cell depth, references `name` at `level`.
pub(crate) fn uses_list_level(blocks: &[BlockSpec], name: &str, level: usize) -> bool {
    blocks.iter().any(|block| match block {
        BlockSpec::Paragraph {
            list: Some(reference),
            ..
        } => reference.name == name && usize::from(reference.level) == level,
        BlockSpec::Table { rows, .. } => rows
            .iter()
            .flat_map(|row| &row.cells)
            .any(|cell| uses_list_level(&cell.blocks, name, level)),
        _ => false,
    })
}

/// Check the NUMBERING fallback the HWP writer actually emits. Ordered specs request Digit;
/// only referenced levels need the format check, while every declared marker/start is kept.
pub(crate) fn check_hwp_list_preservation(
    lists: &BTreeMap<String, ListSpec>,
    is_used: impl Fn(&str, usize) -> bool,
) -> Result<(), String> {
    let defaults = hwp5::write::synthesized_numbering_levels();
    for (name, list) in lists {
        if list.kind != ListKind::Ordered {
            continue;
        }
        for (index, level) in list.levels.iter().enumerate() {
            let Some(default) = defaults.get(index) else {
                return Err(format!(
                    "목록 '{name}'의 level {index}는 현재 HWP 출력기의 기본 번호 범위를 벗어납니다. HWPX 출력으로 다시 시도하세요"
                ));
            };
            let token = format!("^{}", index + 1);
            if level.start != default.start
                || level.marker.replace("{n}", &token) != default.template
            {
                let marker = default.template.replace(&token, "{n}");
                return Err(format!(
                    "목록 '{name}'의 level {index} marker/start를 현재 HWP 출력기가 보존할 수 없습니다. HWPX 출력으로 다시 시도하거나 기본 marker '{marker}', start {}을 사용하세요",
                    default.start
                ));
            }
            let used = is_used(name, index);
            if used
                && hwp5::write::DEFAULT_NUMBERING_FORMATS.get(index)
                    != Some(&hwp_model::NumFmt::Digit)
            {
                return Err(format!(
                    "목록 '{name}'의 level {index} 번호 형식(Digit)을 현재 HWP 출력기가 해당 수준의 기본 형식으로 바꿉니다. 번호 형식을 보존하려면 HWPX 출력으로 다시 시도하세요"
                ));
            }
        }
    }
    Ok(())
}

pub fn compile_spec(
    spec: &DocumentSpec,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    allow_visual_fallback: bool,
    roots: &[PathBuf],
) -> Result<CompiledSpec, ComposeError> {
    compile_spec_with_options(
        spec,
        base_dir,
        output,
        dry_run,
        allow_visual_fallback,
        roots,
        CompileOptions::default(),
        "$",
    )
}

/// What a 2.x spec asks of the compilation of the 1.0 document it holds.
#[derive(Default)]
pub(crate) struct CompileOptions {
    /// The placement of a table that states none.
    pub placement: Option<TablePlacementSpec>,
    /// `sections[]` entries whose page number keeps its position but starts nothing: whoever asks
    /// for this numbers the range.
    pub continued_numbers: std::ops::Range<usize>,
}

/// `root` is where the spec holds the body: `$` in 1.0 and `$.document` in 2.x. Messages use it; the
/// paths of the errors start at `$`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_spec_with_options(
    spec: &DocumentSpec,
    base_dir: &Path,
    output: &Path,
    dry_run: bool,
    allow_visual_fallback: bool,
    roots: &[PathBuf],
    options: CompileOptions,
    root: &'static str,
) -> Result<CompiledSpec, ComposeError> {
    validate_spec(spec, base_dir)?;
    let hwp_target = output
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hwp"));
    if hwp_target {
        check_hwp_list_preservation(&spec.lists, |name, level| {
            spec.sections.iter().any(|section| {
                uses_list_level(&section.blocks, name, level)
                    || section
                        .header
                        .iter()
                        .chain(section.footer.iter())
                        .any(|frame| {
                            [&frame.default, &frame.first, &frame.odd, &frame.even]
                                .iter()
                                .any(|blocks| uses_list_level(blocks, name, level))
                        })
            })
        })
        .map_err(|message| ComposeError::Compile {
            path: "$.lists".into(),
            message,
        })?;
    }
    let mut compiler = Compiler::new(
        spec,
        base_dir,
        output,
        dry_run,
        allow_visual_fallback,
        roots,
    )?;
    compiler.blocks.hwp_target = hwp_target;
    compiler.blocks.table_default = options.placement;
    compiler.blocks.root = root;
    compiler.continued_numbers = options.continued_numbers;
    compiler.compile()
}

#[derive(Clone, Copy)]
struct CompiledStyle {
    style_id: hwp_model::StyleId,
    para_shape: hwp_model::ParaShapeId,
    char_shape: hwp_model::CharShapeId,
}

struct CompiledList {
    kind: ListKind,
    definition_ids: Vec<u16>,
    /// The style each level names (`ListLevelSpec::style`), kept with the compiled list so a
    /// paragraph needs no access to the spec the list came from.
    level_styles: Vec<Option<String>>,
}

#[derive(Clone)]
struct EmbeddedAsset {
    item_ref: String,
    pixel_size: (u32, u32),
}

/// The header entries a block falls back to when it names no style, and the border fill a table
/// gets. They are properties of the document the blocks are compiled into, not of the compiler.
///
/// `COMPOSE` is the document `hwp compose` builds (`from_markdown("")`): style 0 is the default
/// style, para shape 2 and char shape 0 are its body shapes, and border fill 3 is its ruled
/// table fill. A document that already exists has its own table layout, so a caller compiling
/// into one passes the ids of the entries that play these roles there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct BlockDefaults {
    pub style: hwp_model::StyleId,
    pub para_shape: hwp_model::ParaShapeId,
    pub char_shape: hwp_model::CharShapeId,
    pub border_fill: hwp_model::BorderFillId,
}

impl BlockDefaults {
    pub(crate) const COMPOSE: Self = Self {
        style: hwp_model::StyleId(0),
        para_shape: hwp_model::ParaShapeId(2),
        char_shape: hwp_model::CharShapeId(0),
        border_fill: hwp_model::BorderFillId(3),
    };
}

/// What the blocks compiled so far added to the report.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct BlockCounts {
    pub tables: usize,
    pub images: usize,
    pub equations: usize,
    pub fields: usize,
}

/// Resolve each edge separately. A specified "none" still wins over an inherited line.
#[derive(Default)]
struct CellPaint {
    background: Option<u32>,
    edges: [Option<(u8, hwp_model::BorderLine)>; 4],
}

impl CellPaint {
    fn resolve(formats: [Option<&CellFormatSpec>; 3]) -> Self {
        let mut paint = Self::default();
        for (rank, format) in formats.into_iter().enumerate() {
            let Some(format) = format else { continue };
            if let Some(color) = &format.fill {
                paint.background = parse_color(color);
            }
            if let Some(borders) = &format.borders {
                for (side, edge) in paint.edges.iter_mut().zip(borders.sides()) {
                    if let Some(edge) = edge {
                        *side = Some((rank as u8, edge.line()));
                    }
                }
            }
        }
        paint
    }
}

/// A merged side can touch several shorter sides. Every overlapping interval on
/// the same grid line must agree, but intervals meeting only at a corner are independent.
fn reconcile_edges(cells: &[hwp_model::Cell], paint: &mut [CellPaint]) {
    if !paint.iter().any(|p| p.edges.iter().any(Option::is_some)) {
        return;
    }
    for vertical in [false, true] {
        let mut sides = Vec::with_capacity(cells.len() * 2);
        for (index, cell) in cells.iter().enumerate() {
            let (line, span, start, length, side) = if vertical {
                (cell.col, cell.col_span, cell.row, cell.row_span, 0)
            } else {
                (cell.row, cell.row_span, cell.col, cell.col_span, 2)
            };
            sides.push((line, start, start + length, index, side));
            sides.push((line + span, start, start + length, index, side + 1));
        }
        sides.sort_unstable();
        let mut rest = &sides[..];
        while let Some(&(line, _, mut end, _, _)) = rest.first() {
            let mut n = 0;
            let mut winner = None;
            for &(at, start, stop, index, side) in rest {
                if at != line || start >= end {
                    break;
                }
                end = end.max(stop);
                n += 1;
                // More specific wins. Break ties by authored (row-major) cell order.
                if let Some((rank, edge)) = paint[index].edges[side]
                    && winner.is_none_or(|(r, i, _)| rank > r || rank == r && index < i)
                {
                    winner = Some((rank, index, edge));
                }
            }
            let (group, next) = rest.split_at(n);
            if let Some((rank, _, edge)) = winner {
                for &(_, _, _, index, side) in group {
                    paint[index].edges[side] = Some((rank, edge));
                }
            }
            rest = next;
        }
    }
}

/// Only simple, non-hatched fills with the regular diagonal are generated here.
/// Never rewrite the palette of an existing document or reuse an opaque decoration.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CellFillKey {
    background: Option<u32>,
    edges: [(u8, u8, u32); 4],
}

impl CellFillKey {
    fn of(fill: &hwp_model::BorderFill) -> Self {
        Self {
            background: fill.bg_color,
            edges: fill
                .sides
                .map(|line| (line.line_type, line.width, line.color)),
        }
    }
}

/// Compiles `BlockSpec`s into paragraphs against the header tables of one document.
///
/// It owns the document while it works, because compiling a block appends to that document's
/// character shapes, paragraph shapes, styles, numbering definitions and binary streams, and the
/// ids it hands out index those tables. [`BlockCompiler::over_document`] starts from any
/// document, so the same compiler serves `hwp compose` (a document built for the spec) and a
/// caller that compiles blocks for insertion into an existing document. Section layout, page
/// setup and headers and footers are not blocks and stay with [`Compiler`].
pub(crate) struct BlockCompiler<'a> {
    base_dir: &'a Path,
    /// MCP sandbox allowed roots (canonicalized). When empty, asset paths get no extra check.
    roots: &'a [PathBuf],
    document: hwp_model::Document,
    defaults: BlockDefaults,
    hwp_target: bool,
    table_default: Option<TablePlacementSpec>,
    /// Where the spec holds the body, for a message that names a section.
    root: &'static str,
    styles: BTreeMap<String, CompiledStyle>,
    lists: BTreeMap<String, CompiledList>,
    list_para_shapes: BTreeMap<(u16, String, u8), hwp_model::ParaShapeId>,
    assets: BTreeMap<String, EmbeddedAsset>,
    asset_paths: BTreeMap<PathBuf, EmbeddedAsset>,
    asset_bytes: u64,
    counts: BlockCounts,
    chart_warnings: Vec<String>,
    cell_fills: Option<BTreeMap<CellFillKey, hwp_model::BorderFillId>>,
    /// The spec section being compiled when it uses several columns anywhere. Its blocks, those in
    /// table cells included, go through [`Self::column_refusal`].
    columns_section: Option<usize>,
    /// The block being compiled is in a table cell.
    in_cell: bool,
    /// The raised cells of the table compiled last, for a caller that adds content to its cells.
    raised_cells: RaisedCells,
}

impl<'a> BlockCompiler<'a> {
    /// Compiles blocks against `document`'s header tables. Nothing is registered yet: call
    /// [`Self::compile_styles`] and [`Self::compile_lists`] for the definitions the blocks name.
    pub(crate) fn over_document(
        document: hwp_model::Document,
        defaults: BlockDefaults,
        base_dir: &'a Path,
        roots: &'a [PathBuf],
    ) -> Self {
        Self {
            base_dir,
            roots,
            document,
            defaults,
            hwp_target: false,
            table_default: None,
            root: "$",
            styles: BTreeMap::new(),
            lists: BTreeMap::new(),
            list_para_shapes: BTreeMap::new(),
            assets: BTreeMap::new(),
            asset_paths: BTreeMap::new(),
            asset_bytes: 0,
            counts: BlockCounts::default(),
            chart_warnings: Vec::new(),
            cell_fills: None,
            columns_section: None,
            in_cell: false,
            raised_cells: Vec::new(),
        }
    }

    /// The document with everything compiled so far.
    pub(crate) fn into_document(self) -> hwp_model::Document {
        self.document
    }

    pub(crate) fn counts(&self) -> BlockCounts {
        self.counts
    }

    fn empty_paragraph(&self) -> hwp_model::Paragraph {
        hwp_model::Paragraph {
            style: self.defaults.style,
            para_shape: self.defaults.para_shape,
            char_shape_runs: vec![(0, self.defaults.char_shape)],
            ..hwp_model::Paragraph::default()
        }
    }

    /// Bind a name to an existing target style without creating or replacing definitions.
    pub(crate) fn register_target_style(
        &mut self,
        name: &str,
        id: hwp_model::StyleId,
    ) -> Result<(), ComposeError> {
        let style = self
            .document
            .header
            .styles
            .get(usize::from(id.0))
            .ok_or_else(|| ComposeError::Compile {
                path: format!("$.styles.{name}"),
                message: "target style id is missing".into(),
            })?;
        if usize::from(style.char_shape.0) >= self.document.header.char_shapes.len()
            || usize::from(style.para_shape.0) >= self.document.header.para_shapes.len()
        {
            return Err(ComposeError::Compile {
                path: format!("$.styles.{name}"),
                message: "target style has a dangling shape reference".into(),
            });
        }
        self.styles.insert(
            name.to_owned(),
            CompiledStyle {
                style_id: id,
                para_shape: style.para_shape,
                char_shape: style.char_shape,
            },
        );
        Ok(())
    }

    /// Reuse the compose style compiler with a resolved target/created parent as its defaults.
    /// The insertion resolver handles name precedence and cycles; compose's own path is unchanged.
    pub(crate) fn compile_style_over(
        &mut self,
        name: &str,
        definition: &StyleSpec,
        parent: hwp_model::StyleId,
    ) -> Result<hwp_model::StyleId, ComposeError> {
        self.register_target_style("", parent)?;
        let base = self.styles[""];
        let defaults = self.defaults;
        self.defaults = BlockDefaults {
            style: parent,
            para_shape: base.para_shape,
            char_shape: base.char_shape,
            ..defaults
        };
        let mut own = definition.clone();
        own.based_on = None;
        let result = self.compile_styles(&BTreeMap::from([(name.to_owned(), own)]));
        self.defaults = defaults;
        result?;
        Ok(self.styles[name].style_id)
    }

    /// Registers `styles` in the document's header: one character shape, one paragraph shape and
    /// one style table row per name, resolved through `based_on`. The shapes the new rows start
    /// from are the document's default shapes ([`BlockDefaults`]).
    pub(crate) fn compile_styles(
        &mut self,
        styles: &BTreeMap<String, StyleSpec>,
    ) -> Result<(), ComposeError> {
        // Allocate each authored list once. Descendants inherit its id, even
        // when they sort before the parent. An explicit [] has its own id.
        let mut tab_ids = BTreeMap::new();
        for (name, style) in styles {
            if let Some(stops) = &style.tab_stops {
                tab_ids.insert(
                    name.as_str(),
                    push_tab_def(&mut self.document.header, stops, name)?,
                );
            }
        }
        for name in styles.keys() {
            let (style, tab_id) =
                Self::resolve_style(styles, name, &tab_ids, &mut BTreeSet::new())?;
            let mut char_shape = self
                .document
                .header
                .char_shapes
                .get(usize::from(self.defaults.char_shape.0))
                .cloned()
                .unwrap_or_default();
            apply_char_style(&mut self.document.header, &mut char_shape, &style);
            let char_shape_id = find_or_push_char_shape(&mut self.document.header, char_shape)?;

            let mut para_shape = self
                .document
                .header
                .para_shapes
                .get(usize::from(self.defaults.para_shape.0))
                .cloned()
                .or_else(|| self.document.header.para_shapes.first().cloned())
                .unwrap_or_default();
            apply_para_style(&mut para_shape, &style);
            if let Some(id) = tab_id {
                para_shape.tab_def_id = id;
            }
            let para_shape_id = find_or_push_para_shape(&mut self.document.header, para_shape)?;

            let style_id = u16::try_from(self.document.header.styles.len()).map_err(|_| {
                ComposeError::Compile {
                    path: format!("$.styles.{name}"),
                    message: "style table exceeds u16".to_string(),
                }
            })?;
            self.document.header.styles.push(hwp_model::Style {
                name: name.clone(),
                english_name: name.clone(),
                attr: 0,
                kind_unknown: false,
                next_style: 0,
                lang_id: 1042,
                para_shape: para_shape_id,
                char_shape: char_shape_id,
                tail: Vec::new(),
            });
            self.styles.insert(
                name.clone(),
                CompiledStyle {
                    style_id: hwp_model::StyleId(style_id),
                    para_shape: para_shape_id,
                    char_shape: char_shape_id,
                },
            );
        }
        Ok(())
    }

    fn resolve_style(
        styles: &BTreeMap<String, StyleSpec>,
        name: &str,
        tab_ids: &BTreeMap<&str, u16>,
        stack: &mut BTreeSet<String>,
    ) -> Result<(StyleSpec, Option<u16>), ComposeError> {
        if !stack.insert(name.to_string()) {
            return Err(ComposeError::Compile {
                path: format!("$.styles.{name}.based_on"),
                message: "style inheritance cycle".to_string(),
            });
        }
        let own = styles.get(name).ok_or_else(|| ComposeError::Compile {
            path: format!("$.styles.{name}"),
            message: "style not found after validation".to_string(),
        })?;
        let (mut resolved, inherited_tab) = match &own.based_on {
            Some(parent) => Self::resolve_style(styles, parent, tab_ids, stack)?,
            None => (StyleSpec::default(), None),
        };
        merge_style(&mut resolved, own);
        resolved.based_on = None;
        stack.remove(name);
        Ok((resolved, tab_ids.get(name).copied().or(inherited_tab)))
    }

    /// Registers `lists` in the document's header: one numbering definition (ordered) or one
    /// bullet character per level (bullet).
    pub(crate) fn compile_lists(
        &mut self,
        lists: &BTreeMap<String, ListSpec>,
    ) -> Result<(), ComposeError> {
        for (name, list) in lists {
            let mut definition_ids = Vec::with_capacity(list.levels.len());
            match list.kind {
                ListKind::Ordered => {
                    let definition_id = u16::try_from(self.document.header.numbering_levels.len())
                        .map_err(|_| ComposeError::Compile {
                            path: format!("$.lists.{name}"),
                            message: "numbering table exceeds u16".to_string(),
                        })?;
                    let mut levels = Vec::with_capacity(7);
                    for level in 0..7 {
                        let value = list.levels.get(level);
                        levels.push(hwp_model::NumLevel {
                            start: value.map_or(1, |value| value.start),
                            fmt: hwp_model::NumFmt::Digit,
                            template: value.map_or_else(
                                || format!("^{}.", level + 1),
                                |value| value.marker.replace("{n}", &format!("^{}", level + 1)),
                            ),
                        });
                    }
                    self.document.header.numbering_levels.push(levels);
                    definition_ids.resize(list.levels.len(), definition_id);
                }
                ListKind::Bullet => {
                    for level in &list.levels {
                        let definition_id = u16::try_from(self.document.header.bullet_chars.len())
                            .map_err(|_| ComposeError::Compile {
                                path: format!("$.lists.{name}"),
                                message: "bullet table exceeds u16".to_string(),
                            })?;
                        self.document
                            .header
                            .bullet_chars
                            .push(level.marker.chars().next().expect("validated marker"));
                        definition_ids.push(definition_id);
                    }
                }
            }
            self.lists.insert(
                name.clone(),
                CompiledList {
                    kind: list.kind,
                    definition_ids,
                    level_styles: list
                        .levels
                        .iter()
                        .map(|level| level.style.clone())
                        .collect(),
                },
            );
        }
        Ok(())
    }

    pub(crate) fn compile_block(
        &mut self,
        block: &BlockSpec,
        path: &str,
    ) -> Result<Vec<hwp_model::Paragraph>, ComposeError> {
        let paragraphs = self.compile_block_content(block, path)?;
        if let Some(section) = self.columns_section
            && let Some(refusal) = self.column_refusal(&paragraphs)
        {
            return Err(ComposeError::Compile {
                path: path.into(),
                message: column_refusal_message(self.root, section, refusal),
            });
        }
        Ok(paragraphs)
    }

    fn compile_block_content(
        &mut self,
        block: &BlockSpec,
        path: &str,
    ) -> Result<Vec<hwp_model::Paragraph>, ComposeError> {
        match block {
            BlockSpec::Paragraph {
                style,
                list,
                runs,
                keep_with_next,
                keep_lines,
            } => {
                let mut paragraph =
                    self.compile_paragraph(style.as_deref(), list.as_ref(), runs, path)?;
                self.override_keep(&mut paragraph, *keep_with_next, *keep_lines)?;
                Ok(vec![paragraph])
            }
            BlockSpec::Table { caption, .. } => {
                let mut paragraph = self.compile_table(block, path)?;
                if let Some(caption) = caption
                    && let Some(hwp_model::Control::Table(table)) = paragraph.controls.first_mut()
                {
                    table.caption =
                        Some(document_spec_caption(caption, hwp_model::CaptionSide::Top));
                }
                Ok(vec![paragraph])
            }
            BlockSpec::Image {
                path: asset,
                width_mm,
                height_mm,
                placement,
                caption,
                ..
            } => {
                let mut paragraph = self.empty_paragraph();
                self.append_image(
                    &mut paragraph,
                    asset,
                    *width_mm,
                    *height_mm,
                    *placement == ImagePlacement::Inline,
                    path,
                )?;
                if let Some(caption) = caption
                    && let Some(hwp_model::Control::Picture(picture)) =
                        paragraph.controls.first_mut()
                {
                    picture.caption = Some(document_spec_caption(
                        caption,
                        hwp_model::CaptionSide::Bottom,
                    ));
                }
                Ok(vec![paragraph])
            }
            BlockSpec::Chart {
                width_mm,
                height_mm,
                data,
            } => {
                let mut paragraph = self.empty_paragraph();
                if self.hwp_target {
                    return Err(ComposeError::Compile {
                        path: path.into(),
                        message: "chart_control_unrepresentable: HWP 출력에는 v2.1 차트의 그림 대체 정책이 필요합니다".into(),
                    });
                }
                report_chart_positions(data, &format!("{path}.data"), &mut self.chart_warnings);
                append_control(
                    &mut paragraph,
                    hwp_model::ctrl_char::OBJECT,
                    chart_control(data, *width_mm, *height_mm, None),
                )?;
                Ok(vec![paragraph])
            }
            BlockSpec::Equation {
                script,
                width_mm,
                height_mm,
            } => {
                let mut paragraph = self.empty_paragraph();
                self.append_equation(&mut paragraph, script, *width_mm, *height_mm, true)?;
                Ok(vec![paragraph])
            }
            BlockSpec::Field { name, value, style } => {
                let mut paragraph = self.empty_paragraph();
                let shape = self.char_shape_for_style(style.as_deref())?;
                append_field(&mut paragraph, name, value, shape)?;
                self.counts.fields += 1;
                Ok(vec![paragraph])
            }
            BlockSpec::Break {
                kind: BreakKind::Page,
            } => {
                let mut paragraph = self.empty_paragraph();
                paragraph.header.break_type = 0x04;
                Ok(vec![paragraph])
            }
            BlockSpec::Break {
                kind: BreakKind::Column,
            } => {
                let mut paragraph = self.empty_paragraph();
                paragraph.header.break_type = 0x08;
                Ok(vec![paragraph])
            }
            BlockSpec::Break {
                kind: BreakKind::Section,
            }
            | BlockSpec::Columns(_) => Err(ComposeError::Compile {
                path: path.to_string(),
                message: "section or column change reached nested compiler".to_string(),
            }),
        }
    }

    fn compile_paragraph(
        &mut self,
        style_name: Option<&str>,
        list_ref: Option<&ListRefSpec>,
        runs: &[RunSpec],
        path: &str,
    ) -> Result<hwp_model::Paragraph, ComposeError> {
        // Owned: the name lives in `self.lists`, and the runs below borrow `self` mutably.
        let list_level_style: Option<String> = list_ref.and_then(|list_ref| {
            self.lists
                .get(&list_ref.name)
                .and_then(|list| list.level_styles.get(usize::from(list_ref.level)))
                .and_then(Clone::clone)
        });
        let style_name = style_name.or(list_level_style.as_deref());
        let compiled_style = style_name
            .and_then(|name| self.styles.get(name).copied())
            .unwrap_or(CompiledStyle {
                style_id: self.defaults.style,
                para_shape: self.defaults.para_shape,
                char_shape: self.defaults.char_shape,
            });
        let para_shape = match list_ref {
            Some(list_ref) => self.list_para_shape(compiled_style.para_shape, list_ref, path)?,
            None => compiled_style.para_shape,
        };
        let mut paragraph = hwp_model::Paragraph {
            para_shape,
            style: compiled_style.style_id,
            char_shape_runs: vec![(0, compiled_style.char_shape)],
            ..hwp_model::Paragraph::default()
        };
        let mut current_shape = compiled_style.char_shape;
        for (run_index, run) in runs.iter().enumerate() {
            let run_path = format!("{path}.runs[{run_index}]");
            match run {
                RunSpec::Text {
                    text,
                    style,
                    format,
                } => {
                    let shape = self.resolve_run_shape(style.as_deref().or(style_name), format)?;
                    set_run_shape(&mut paragraph, shape);
                    current_shape = shape;
                    append_text(&mut paragraph, text);
                }
                RunSpec::Hyperlink { text, url } => {
                    let (start, end, control) = hwp_convert::field::hyperlink_field_parts(url);
                    let shape = hwp_convert::field::hyperlink_char_shape(&mut self.document);
                    set_run_shape(&mut paragraph, shape);
                    paragraph.chars.push(start);
                    paragraph.controls.push(control);
                    append_text(&mut paragraph, text);
                    paragraph.chars.push(end);
                    self.counts.fields += 1;
                }
                RunSpec::Field { name, value, style } => {
                    let shape = self.char_shape_for_style(style.as_deref().or(style_name))?;
                    append_field(&mut paragraph, name, value, shape)?;
                    current_shape = shape;
                    self.counts.fields += 1;
                }
                RunSpec::Equation {
                    script,
                    width_mm,
                    height_mm,
                } => {
                    set_run_shape(&mut paragraph, current_shape);
                    self.append_equation(&mut paragraph, script, *width_mm, *height_mm, true)?;
                }
                RunSpec::Image {
                    path: asset,
                    width_mm,
                    height_mm,
                    ..
                } => {
                    set_run_shape(&mut paragraph, current_shape);
                    self.append_image(
                        &mut paragraph,
                        asset,
                        *width_mm,
                        *height_mm,
                        true,
                        &run_path,
                    )?;
                }
                RunSpec::LineBreak => paragraph.chars.push(hwp_model::HwpChar::CharCtrl(
                    hwp_model::ctrl_char::LINE_BREAK,
                )),
            }
        }
        if runs
            .iter()
            .any(|run| matches!(run, RunSpec::Hyperlink { .. }))
        {
            hwp_convert::field::relink_ctrl_index(&mut paragraph);
        }
        Ok(paragraph)
    }

    fn list_para_shape(
        &mut self,
        base: hwp_model::ParaShapeId,
        list_ref: &ListRefSpec,
        path: &str,
    ) -> Result<hwp_model::ParaShapeId, ComposeError> {
        let key = (base.0, list_ref.name.clone(), list_ref.level);
        if let Some(existing) = self.list_para_shapes.get(&key) {
            return Ok(*existing);
        }
        let list = self
            .lists
            .get(&list_ref.name)
            .ok_or_else(|| ComposeError::Compile {
                path: format!("{path}.list.name"),
                message: "list not found after validation".to_string(),
            })?;
        let definition_id = *list
            .definition_ids
            .get(usize::from(list_ref.level))
            .ok_or_else(|| ComposeError::Compile {
                path: format!("{path}.list.level"),
                message: "list level not found after validation".to_string(),
            })?;
        let mut shape = self
            .document
            .header
            .para_shapes
            .get(usize::from(base.0))
            .cloned()
            .unwrap_or_default();
        shape.attr1 &= !((0x3 << 23) | (0x7 << 25));
        let head_type = match list.kind {
            ListKind::Ordered => 2_u32,
            ListKind::Bullet => 3_u32,
        };
        shape.attr1 |= head_type << 23;
        // The IR's attr1 level bits follow the source format. HWPX- and spec-built documents
        // hold the one-based semantic level there (the HWPX reader adds one). An HWP5-read
        // document holds the on-disk bits unchanged, and genuine Hangul-saved HWP5 files store
        // them zero-based: level n sits at bits n, matching the zero-based level in the
        // PARA_SHAPE tail and the NUMBERING slot n+1 (07-hangul-compat-rules, #472). Writing
        // n+1 there made a level-0 item draw slot 2, Hangul syllables. `list_level` keeps
        // the semantic level readable in the IR; the HWP5 writer emits attr1 as it is.
        // Bullets keep the prior encoding: the probe measured numbered (head type 2) only.
        if self.document.meta.source_format == "hwp5" && list.kind == ListKind::Ordered {
            shape.attr1 |= u32::from(list_ref.level.min(6)) << 25;
            // Genuine files repeat the zero-based level in the tail's final u32; the deepest
            // measured form is bits 6 with tail 7 (the eighth level, 07 K1). No deeper value
            // is measured, so the tail is bounded to 7.
            if shape.tail.len() >= 16 {
                shape.tail[12..16].copy_from_slice(&u32::from(list_ref.level.min(7)).to_le_bytes());
            }
            shape.list_level = Some(list_ref.level + 1);
        } else {
            shape.attr1 |= (u32::from(list_ref.level) + 1) << 25;
        }
        shape.numbering_id = definition_id;
        let id = find_or_push_para_shape(&mut self.document.header, shape)?;
        self.list_para_shapes.insert(key, id);
        Ok(id)
    }

    fn char_shape_for_style(
        &self,
        style: Option<&str>,
    ) -> Result<hwp_model::CharShapeId, ComposeError> {
        match style {
            Some(style) => self
                .styles
                .get(style)
                .map(|compiled| compiled.char_shape)
                .ok_or_else(|| ComposeError::Compile {
                    path: format!("$.styles.{style}"),
                    message: "style not found after validation".to_string(),
                }),
            None => Ok(self.defaults.char_shape),
        }
    }

    fn resolve_run_shape(
        &mut self,
        style: Option<&str>,
        format: &RunFormatSpec,
    ) -> Result<hwp_model::CharShapeId, ComposeError> {
        let base_id = self.char_shape_for_style(style)?;
        if *format == RunFormatSpec::default() {
            return Ok(base_id);
        }
        let mut shape = self
            .document
            .header
            .char_shapes
            .get(usize::from(base_id.0))
            .cloned()
            .unwrap_or_default();
        apply_run_format(&mut self.document.header, &mut shape, format);
        find_or_push_char_shape(&mut self.document.header, shape)
    }

    fn append_equation(
        &mut self,
        paragraph: &mut hwp_model::Paragraph,
        script: &str,
        width_mm: Option<f32>,
        height_mm: Option<f32>,
        inline: bool,
    ) -> Result<(), ComposeError> {
        append_control(
            paragraph,
            hwp_model::ctrl_char::OBJECT,
            hwp_model::Control::Generic(hwp_model::GenericControl {
                ctrl_id: *b"eqed",
                data: Vec::new(),
                paragraph_lists: Vec::new(),
                extras: Vec::new(),
                raw_children: Vec::new(),
                gso_shapes: Vec::new(),
                equation: Some(Box::new(hwp_model::Equation {
                    script: script.to_string(),
                    width: width_mm.map_or(0, mm_to_hwp),
                    height: height_mm.map_or(0, mm_to_hwp),
                    inline,
                    x: 0,
                    y: 0,
                    ..hwp_model::Equation::authored()
                })),
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }),
        )?;
        self.counts.equations += 1;
        Ok(())
    }

    fn append_image(
        &mut self,
        paragraph: &mut hwp_model::Paragraph,
        asset: &Path,
        width_mm: f32,
        height_mm: Option<f32>,
        inline: bool,
        path: &str,
    ) -> Result<(), ComposeError> {
        let embedded = self.load_asset(asset, &format!("{path}.path"))?;
        let width = mm_to_hwp(width_mm);
        let height_mm = match height_mm {
            Some(height) => height,
            None => {
                let (pixel_width, pixel_height) = embedded.pixel_size;
                width_mm * (pixel_height as f32 / pixel_width as f32)
            }
        };
        if !height_mm.is_finite() || !(0.01..=2000.0).contains(&height_mm) {
            return Err(ComposeError::Compile {
                path: format!("{path}.height_mm"),
                message: "natural image height must be within 0.01..=2000 mm".to_string(),
            });
        }
        let height = mm_to_hwp(height_mm);
        append_control(
            paragraph,
            hwp_model::ctrl_char::OBJECT,
            hwp_model::Control::Picture(hwp_model::Picture {
                instance_id: None,
                common_data: Vec::new(),
                width: hwp_model::HwpUnit(width),
                height: hwp_model::HwpUnit(height),
                treat_as_char: inline,
                z_order: if inline { 0 } else { 10 },
                vert_offset: 0,
                horz_offset: 0,
                description: None,
                crop: None,
                flip: 0,
                rotation: None,
                brightness: 0,
                contrast: 0,
                effect_flags: 0,
                effects_raw: Vec::new(),
                placement: None,
                caption: None,
                bin_ref: hwp_model::BinRef::ItemRef(embedded.item_ref),
                extras: Vec::new(),
            }),
        )?;
        self.counts.images += 1;
        Ok(())
    }

    fn load_asset(&mut self, asset: &Path, path: &str) -> Result<EmbeddedAsset, ComposeError> {
        if let Some(existing) = self.asset_paths.get(asset) {
            return Ok(existing.clone());
        }
        let snapshot = crate::asset_snapshot::read_contained_with_roots(
            self.base_dir,
            asset,
            MAX_ASSET_BYTES,
            self.roots,
        )
        .map_err(|error| ComposeError::Compile {
            path: path.to_string(),
            message: format!("asset_snapshot_{}: {error}", error.code.as_str()),
        })?;
        let data = snapshot.data;
        let (extension, _) = hwp_convert::image_kind(&data);
        if extension == "bin" {
            return Err(ComposeError::Compile {
                path: path.to_string(),
                message: "asset snapshot is not a supported PNG, JPEG, GIF, or BMP image"
                    .to_string(),
            });
        }
        let pixel_size = hwp_convert::image_pixel_size(&data)
            .filter(|(width, height)| *width > 0 && *height > 0);
        let Some(pixel_size) = pixel_size else {
            return Err(ComposeError::Compile {
                path: path.to_string(),
                message: "image header has no valid pixel dimensions".to_string(),
            });
        };
        let digest_hex = snapshot
            .sha256
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if let Some(existing) = self.assets.get(&digest_hex) {
            let embedded = existing.clone();
            self.asset_paths
                .insert(asset.to_path_buf(), embedded.clone());
            return Ok(embedded);
        }
        self.asset_bytes = self.asset_bytes.saturating_add(data.len() as u64);
        if self.asset_bytes > MAX_TOTAL_ASSET_BYTES {
            return Err(ComposeError::Compile {
                path: path.to_string(),
                message: format!("embedded assets exceed {MAX_TOTAL_ASSET_BYTES} total bytes"),
            });
        }
        let name = format!("asset-{}.{}", &digest_hex[..16], extension);
        self.document.bin_streams.push(hwp_model::BinStream {
            name: name.clone(),
            data,
        });
        let embedded = EmbeddedAsset {
            item_ref: name,
            pixel_size,
        };
        self.assets.insert(digest_hex, embedded.clone());
        self.asset_paths
            .insert(asset.to_path_buf(), embedded.clone());
        Ok(embedded)
    }

    fn intern_border_fill(
        &mut self,
        fill: hwp_model::BorderFill,
    ) -> Result<hwp_model::BorderFillId, ComposeError> {
        let fills = &mut self.document.header.border_fills;
        let index = self.cell_fills.get_or_insert_with(|| {
            let mut index = BTreeMap::new();
            for (i, entry) in fills.iter().enumerate() {
                if entry.attr == 0
                    && entry.diagonal == fill.diagonal
                    && entry.fill_type == u32::from(entry.bg_color.is_some())
                    && entry.hatch.is_none()
                    && entry.gradient.is_none()
                    && !entry.image_fill_dropped
                    && (entry.tail.is_empty()
                        || hwp5::write::is_materialized_generated_border_fill_tail(entry))
                    && let Ok(id) = u16::try_from(i + 1)
                {
                    index
                        .entry(CellFillKey::of(entry))
                        .or_insert(hwp_model::BorderFillId(id));
                }
            }
            index
        });
        let key = CellFillKey::of(&fill);
        if let Some(id) = index.get(&key) {
            return Ok(*id);
        }
        let id = hwp_model::BorderFillId(u16::try_from(fills.len() + 1).map_err(|_| {
            ComposeError::Compile {
                path: "$.sections".to_string(),
                message: "table border fill count exceeds u16".to_string(),
            }
        })?);
        fills.push(fill);
        index.insert(key, id);
        Ok(id)
    }

    fn apply_cell_paint(
        &mut self,
        cells: &mut [hwp_model::Cell],
        mut paint: Vec<CellPaint>,
    ) -> Result<(), ComposeError> {
        if paint
            .iter()
            .all(|p| p.background.is_none() && p.edges.iter().all(Option::is_none))
        {
            return Ok(());
        }
        reconcile_edges(cells, &mut paint);
        let base = &self.document.header.border_fills;
        let Some(default) = usize::from(self.defaults.border_fill.0)
            .checked_sub(1)
            .and_then(|index| base.get(index))
        else {
            return Err(ComposeError::Compile {
                path: "$.sections".to_string(),
                message: "missing default table border fill".to_string(),
            });
        };
        let sides = default.sides;
        let diagonal = default.diagonal;
        for (cell, style) in cells.iter_mut().zip(paint) {
            if style.background.is_none() && style.edges.iter().all(Option::is_none) {
                continue;
            }
            let fill = hwp_model::BorderFill {
                sides: std::array::from_fn(|i| style.edges[i].map_or(sides[i], |(_, line)| line)),
                diagonal,
                fill_type: u32::from(style.background.is_some()),
                bg_color: style.background,
                ..Default::default()
            };
            cell.border_fill = self.intern_border_fill(fill)?;
        }
        Ok(())
    }

    fn cell_paragraphs(
        &mut self,
        cell: &TableCellSpec,
        path: &str,
    ) -> Result<Vec<hwp_model::Paragraph>, ComposeError> {
        let mut paragraphs = Vec::new();
        let outer = std::mem::replace(&mut self.in_cell, true);
        for (index, block) in cell.blocks.iter().enumerate() {
            paragraphs.extend(self.compile_block(block, &format!("{path}.blocks[{index}]"))?);
        }
        self.in_cell = outer;
        if paragraphs.is_empty() {
            paragraphs.push(self.empty_paragraph());
        }
        Ok(paragraphs)
    }

    /// What a section with several columns cannot place yet, set on the block or in its style, and
    /// what to do about it. A keep rule cannot follow a column change. A line closer than its own
    /// height ends below the space it takes, so the next region would start over it (#881). The
    /// width and the lines of a caption are not measured (#1004), nor is the place a tab reaches
    /// (#1006): the leader of a stop past the line would cross the next column. In a table cell the
    /// height of some objects is not measured either ([`cell_object_refusal`]), nor is text larger than
    /// the first character of its paragraph (#987), nor a line break at the end of a cell when only
    /// merged cells cover a row of the table (#1013).
    fn column_refusal(&self, paragraphs: &[hwp_model::Paragraph]) -> Option<ColumnRefusal> {
        let shapes = &self.document.header.para_shapes;
        paragraphs.iter().find_map(|paragraph| {
            let captioned = paragraph.controls.iter().any(|control| match control {
                hwp_model::Control::Table(table) => table.caption.is_some(),
                hwp_model::Control::Picture(picture) => picture.caption.is_some(),
                _ => false,
            });
            let floating = paragraph.controls.iter().any(|control| {
                matches!(control, hwp_model::Control::Table(table)
                    if table.placement.as_ref().is_some_and(|p| !p.treat_as_char))
            });
            let line_break = paragraph.controls.iter().any(|control| {
                matches!(control, hwp_model::Control::Table(table)
                    if hwp_render::lineseg::line_break_beside_merged_rows(table))
            });
            let shape = shapes.get(usize::from(paragraph.para_shape.0))?;
            if floating {
                Some(("a floating table", "Set placement to inline on this table"))
            } else if line_break {
                Some((
                    "a line break at the end of a cell in a table with a row where every cell is merged",
                    "Remove the line break, or give each row a cell with row_span 1",
                ))
            } else if shape.keep_with_next() {
                Some((
                    "keep_with_next",
                    "Set keep_with_next to false on this block or in its style",
                ))
            } else if shape.keep_lines() {
                Some((
                    "keep_lines",
                    "Set keep_lines to false on this block or in its style",
                ))
            } else if shape.line_spacing_type == 0 && shape.line_spacing < 100 {
                Some((
                    "line_height_percent below 100",
                    "Set line_height_percent to 100 or more in the style of this block",
                ))
            } else if captioned {
                Some((
                    "a caption",
                    "Remove caption from this block and put its text in a paragraph next to it",
                ))
            } else if paragraph.chars.iter().any(|c| {
                matches!(c, hwp_model::HwpChar::InlineCtrl { code, .. }
                    if *code == hwp_model::ctrl_char::TAB)
            }) {
                Some((
                    "a tab character",
                    "Remove the tab from the text of this block, for example by using a table",
                ))
            } else if self.in_cell {
                cell_object_refusal(paragraph).or_else(|| {
                    hwp_render::lineseg::outgrows_first_size(&self.document, paragraph).then_some((
                        "text larger than the first character of its paragraph in a table cell",
                        "Put the larger text first or in a paragraph of its own",
                    ))
                })
            } else {
                None
            }
        })
    }

    // Apply overrides after style and list resolution. A shared shape must never be
    // changed in place, including when the block explicitly clears an inherited flag.
    fn override_keep(
        &mut self,
        paragraph: &mut hwp_model::Paragraph,
        next: Option<bool>,
        lines: Option<bool>,
    ) -> Result<(), ComposeError> {
        if next.is_none() && lines.is_none() {
            return Ok(());
        }
        let header = &mut self.document.header;
        let mut shape = header.para_shapes[usize::from(paragraph.para_shape.0)].clone();
        let before = shape.attr1;
        hwp_convert::format::apply_keep_flags(&mut shape, next, lines, None);
        if shape.attr1 != before {
            paragraph.para_shape = find_or_push_para_shape(header, shape)?;
        }
        Ok(())
    }

    fn table_anchor(&mut self, align: Option<&str>) -> Result<hwp_model::Paragraph, ComposeError> {
        let mut paragraph = self.empty_paragraph();
        // Inline tables follow the anchor paragraph. Floating ones use horz_align.
        if let Some(align) = align {
            let header = &mut self.document.header;
            let mut shape = header.para_shapes[usize::from(paragraph.para_shape.0)].clone();
            let alignment = match align {
                "center" => Alignment::Center,
                "right" => Alignment::Right,
                _ => Alignment::Left,
            };
            apply_para_style(
                &mut shape,
                &StyleSpec {
                    align: Some(alignment),
                    ..Default::default()
                },
            );
            paragraph.para_shape = find_or_push_para_shape(header, shape)?;
        }
        Ok(paragraph)
    }

    fn compile_table(
        &mut self,
        block: &BlockSpec,
        path: &str,
    ) -> Result<hwp_model::Paragraph, ComposeError> {
        let BlockSpec::Table {
            columns,
            rows,
            cell_defaults,
            align,
            outer_margin_mm,
            placement,
            keep_with_next,
            ..
        } = block
        else {
            unreachable!()
        };
        let placement = placement
            .or(self.table_default)
            .unwrap_or(TablePlacementSpec::Inline);
        if *keep_with_next == Some(true) && placement == TablePlacementSpec::Floating {
            return Err(ComposeError::Validation {
                issues: vec![SpecIssue {
                    code: "unsupported_native".into(),
                    path: format!("{path}.keep_with_next"),
                    message: "떠 있는 표는 다음 쪽으로 이어질 수 있습니다. 다음 문단과 묶으려면 placement를 inline으로 지정하세요.".into(),
                    measured_tenths_mm: None,
                }],
            });
        }
        let defaults = cell_defaults.as_deref();
        let inner_margins = defaults.and_then(|f| f.padding_mm).map_or(
            hwp_model::control::DEFAULT_CELL_MARGINS,
            TableMargins::units,
        );
        let mut paint = Vec::new();
        let heights: Vec<_> = rows
            .iter()
            .map(|r| r.height_mm.map_or(1700, mm_to_hwp))
            .collect();
        // Rows where every cell is merged take their height from the merged cells (#1011), unless
        // the content of the table rules it out; see `restore_raised_cells`.
        let merged_only: Vec<_> = rows
            .iter()
            .map(|r| r.cells.iter().all(|cell| cell.row_span > 1))
            .collect();
        let repeat = rows.first().is_some_and(|r| r.header == Some(true));
        let mut occupied = vec![vec![false; columns.len()]; rows.len()];
        let mut cells = Vec::new();
        let mut raised = RaisedCells::new();
        let mut row_cell_counts = Vec::with_capacity(rows.len());
        for (row_index, row) in rows.iter().enumerate() {
            let mut cursor = 0usize;
            let mut anchors = 0_u16;
            for (cell_index, cell) in row.cells.iter().enumerate() {
                while occupied[row_index][cursor] {
                    cursor += 1;
                }
                let col_end = cursor + usize::from(cell.col_span);
                let row_end = row_index + usize::from(cell.row_span);
                for occupied_row in &mut occupied[row_index..row_end] {
                    occupied_row[cursor..col_end].fill(true);
                }
                let paragraphs = self.cell_paragraphs(
                    cell,
                    &format!("{path}.rows[{row_index}].cells[{cell_index}]"),
                )?;
                let width = columns_width(&columns[cursor..col_end]);
                let paragraph_count = i32::try_from(paragraphs.len()).unwrap_or(i32::MAX);
                paint.push(CellPaint::resolve([
                    defaults,
                    row.cell_defaults.as_ref(),
                    Some(&cell.format),
                ]));
                let spanned: i32 = heights[row_index..row_end].iter().sum();
                let text = 1700_i32.saturating_mul(paragraph_count.max(1));
                let height = if rows[row_index..row_end]
                    .iter()
                    .any(|r| r.height_mm.is_some())
                {
                    spanned
                } else if merged_only[row_index..row_end].contains(&true) {
                    raised.push((cells.len(), hwp_model::HwpUnit(text)));
                    spanned.max(text)
                } else {
                    text
                };
                let margins = cell.margins(row, defaults);
                let mut list_attr = cell.list_attr(row, defaults);
                if margins != inner_margins {
                    list_attr |= hwp_model::Cell::OWN_MARGIN;
                }
                cells.push(hwp_model::Cell {
                    origin: Default::default(),
                    list_attr,
                    col: u16::try_from(cursor).expect("validated table column"),
                    row: u16::try_from(row_index).expect("validated table row"),
                    col_span: cell.col_span,
                    row_span: cell.row_span,
                    width: hwp_model::HwpUnit(width),
                    height: hwp_model::HwpUnit(height),
                    margins,
                    border_fill: self.defaults.border_fill,
                    header_tail: Vec::new(),
                    paragraphs,
                });
                anchors = anchors.saturating_add(1);
                cursor = col_end;
            }
            row_cell_counts.push(anchors);
        }
        self.apply_cell_paint(&mut cells, paint)?;
        let align_code = match align.as_deref() {
            Some("center") => 1,
            Some("right") => 2,
            _ => 0,
        };
        let mut table = hwp_model::Table {
            instance_id: None,
            common_data: Vec::new(),
            placement: Some(hwp_model::GsoPlacement {
                treat_as_char: true,
                affect_line_spacing: false,
                flow_with_text: true,
                hold_anchor: false,
                vert_rel_to: 2,
                horz_rel_to: 3,
                vert_align: 0,
                horz_align: align_code,
                vert_offset: 0,
                horz_offset: 0,
                z_order: 0,
                width: columns_width(columns),
                height: heights.iter().sum(),
                out_margins: outer_margin_mm.map_or([0; 4], TableMargins::units),
                text_wrap: hwp_model::TextWrap::TopAndBottom,
                picture_settings: None,
            }),
            // HWP 5.0 §4.3.9.1, table 75. TABLE (1) keeps a body row together at
            // a page break, bit 2 repeats the headers. Pagination requires floating placement.
            attr: if repeat { 0b101 } else { 0 },
            rows: u16::try_from(rows.len()).expect("validated table rows"),
            cols: u16::try_from(columns.len()).expect("validated table columns"),
            cell_spacing: 0,
            inner_margins,
            row_cell_counts,
            border_fill: self.defaults.border_fill,
            table_tail: Vec::new(),
            cells,
            caption: None,
            extras: Vec::new(),
        };
        restore_raised_cells(&mut table, &mut raised);
        self.raised_cells = raised;
        hwp_convert::edit::apply_table_placement(&mut table, placement.canonical());
        let mut paragraph = self.table_anchor(align.as_deref())?;
        // #884: the Hangul-saved pair puts bit 17 on the host, never on its cells.
        self.override_keep(&mut paragraph, *keep_with_next, None)?;
        append_control(
            &mut paragraph,
            hwp_model::ctrl_char::OBJECT,
            hwp_model::Control::Table(table),
        )?;
        self.counts.tables += 1;
        Ok(paragraph)
    }
}

/// The start of a chart label warning, in front of the spec path it names.
pub(crate) const CHART_LABEL_POSITION: &str = "chart_label_position: ";

/// Report the actual placement before normalization loses the authored position.
pub(crate) fn report_chart_positions(
    data: &hwp_model::ChartData,
    path: &str,
    warnings: &mut Vec<String>,
) {
    let mut check = |labels: &hwp_model::ChartLabels, series: Option<usize>| {
        let position = data.label_position(Some(labels));
        if position != labels.position {
            let field = series.map(|i| format!(".series[{i}]")).unwrap_or_default();
            warnings.push(format!(
                "{CHART_LABEL_POSITION}{path}{field}.data_labels.position {} -> {}",
                serde_json::json!(labels.position),
                serde_json::json!(position)
            ));
        }
    };
    if let Some(labels) = &data.data_labels {
        check(labels, None);
    }
    for (i, series) in data.series.iter().enumerate() {
        if let Some(labels) = &series.data_labels {
            check(labels, Some(i));
        }
    }
}

/// Resolve implicit scatter coordinates and chart defaults for both target representations.
pub(crate) fn chart_data(data: &hwp_model::ChartData) -> hwp_model::ChartData {
    let mut data = data.clone();
    if data.kind == hwp_model::ChartKind::Scatter {
        for series in &mut data.series {
            if series.x_values.is_empty() {
                series.x_values = (0..series.values.len()).map(|i| i as f64 + 1.0).collect();
            }
        }
    }
    data.canonicalize_options();
    data
}

pub(crate) fn chart_control(
    data: &hwp_model::ChartData,
    width_mm: f32,
    height_mm: f32,
    description: Option<String>,
) -> hwp_model::Control {
    let chart = hwp_model::Chart {
        description,
        placement: hwp_model::GsoPlacement {
            width: mm_to_hwp(width_mm),
            height: mm_to_hwp(height_mm),
            treat_as_char: true,
            flow_with_text: true,
            vert_rel_to: 2,
            horz_rel_to: 3,
            ..Default::default()
        },
        part_id: None,
        data: Some(std::sync::Arc::new(chart_data(data))),
        reversed_categories: false,
    };
    hwp_model::Control::Generic(hwp_model::GenericControl {
        ctrl_id: *b"chrt",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: None,
        caption: None,
        chart: Some(Box::new(chart)),
        hwpx_raw_xml: None,
        container_box: None,
    })
}

/// Section-level compilation of a whole `DocumentSpec`: the document it builds, page setup,
/// headers and footers. Everything inside a block goes through [`BlockCompiler`].
struct Compiler<'a> {
    spec: &'a DocumentSpec,
    blocks: BlockCompiler<'a>,
    report: ComposeReport,
    body_tables: Vec<BodyTable>,
    body_sources: BodySources,
    continued_numbers: std::ops::Range<usize>,
}

impl<'a> Compiler<'a> {
    fn new(
        spec: &'a DocumentSpec,
        base_dir: &'a Path,
        output: &Path,
        dry_run: bool,
        allow_visual_fallback: bool,
        roots: &'a [PathBuf],
    ) -> Result<Self, ComposeError> {
        let mut document = hwp_convert::from_markdown("");
        document.sections.clear();
        document.bin_streams.clear();
        document.metadata.title = spec.metadata.title.clone();
        document.metadata.author = spec.metadata.author.clone();
        document.metadata.subject = spec.metadata.subject.clone();
        document.metadata.keywords = spec.metadata.keywords.clone();
        document.metadata.description = spec.metadata.description.clone();
        document.meta.source_format = "document-spec-v1".to_string();
        document.meta.source_version = "1.0".to_string();

        let mut compiler = Self {
            spec,
            blocks: BlockCompiler::over_document(document, BlockDefaults::COMPOSE, base_dir, roots),
            report: ComposeReport {
                schema_version: SpecVersion::V1,
                output: output.display().to_string(),
                dry_run,
                deterministic: true,
                native: true,
                visual_fallback_allowed: allow_visual_fallback,
                visual_fallback_used: Vec::new(),
                sections: 0,
                paragraphs: 0,
                tables: 0,
                images: 0,
                equations: 0,
                fields: 0,
                warnings: Vec::new(),
            },
            body_tables: Vec::new(),
            body_sources: BodySources::default(),
            continued_numbers: 0..0,
        };
        compiler.blocks.compile_styles(&spec.styles)?;
        compiler.blocks.compile_lists(&spec.lists)?;
        Ok(compiler)
    }

    fn compile(mut self) -> Result<CompiledSpec, ComposeError> {
        for (index, section) in self.spec.sections.iter().enumerate() {
            let sections = self.compile_section(section, index)?;
            self.blocks.document.sections.extend(sections);
        }
        self.blocks.document.header.properties.section_count =
            u16::try_from(self.blocks.document.sections.len()).unwrap_or(u16::MAX);
        self.report.sections = self.blocks.document.sections.len();
        self.report.paragraphs = count_document_paragraphs(&self.blocks.document);
        let counts = self.blocks.counts();
        self.report.tables = counts.tables;
        self.report.images = counts.images;
        self.report.equations = counts.equations;
        self.report.fields = counts.fields;
        self.report.warnings.append(&mut self.blocks.chart_warnings);
        Ok(CompiledSpec {
            document: self.blocks.into_document(),
            report: self.report,
            body_tables: self.body_tables,
            body_sources: self.body_sources,
        })
    }

    fn compile_section(
        &mut self,
        section: &SectionSpec,
        section_index: usize,
    ) -> Result<Vec<hwp_model::Section>, ComposeError> {
        let page = section.page.unwrap_or(self.spec.page);
        let mut output = Vec::new();
        let mut paragraphs = vec![self.compile_section_anchor(section, page, section_index)?];
        let full_width_mm = writable_page_width(page);
        let stored_body_width = page_def(page).body_width();
        let full_line_width = stored_body_width.div_euclid(4) * 4;
        let opening = BodySource {
            section: section_index,
            block: None,
            column_mm: section
                .columns
                .as_ref()
                .map_or(full_width_mm, |cols| cols.column_width_mm(full_width_mm)),
            line_width: section.columns.as_ref().map_or(full_line_width, |cols| {
                cols.stored_line_width(stored_body_width)
            }),
        };
        let mut column_mm = opening.column_mm;
        let mut line_width = opening.line_width;
        let mut sources = vec![opening];
        let mut pending = None;
        let initial_multi = section.columns.as_ref().is_some_and(|cols| cols.count > 1);
        let mut multi = initial_multi;
        let mut column_break = false;
        self.blocks.columns_section = section.multi_column().then_some(section_index);
        for (block_index, block) in section.blocks.iter().enumerate() {
            // In the #881 save the right-hand content paragraph itself carries
            // bit 3. Keep the old standalone break for specs without columns.
            if multi
                && matches!(
                    block,
                    BlockSpec::Break {
                        kind: BreakKind::Column
                    }
                )
                && section.blocks.get(block_index + 1).is_some_and(|next| {
                    !matches!(next, BlockSpec::Break { .. } | BlockSpec::Columns(_))
                })
            {
                column_break = true;
                continue;
            }
            if let BlockSpec::Columns(columns) = block {
                multi = columns.count > 1;
                column_mm = columns.column_width_mm(full_width_mm);
                line_width = columns.stored_line_width(stored_body_width);
                pending = Some(columns);
                continue;
            }
            if matches!(
                block,
                BlockSpec::Break {
                    kind: BreakKind::Section
                }
            ) {
                output.push(hwp_model::Section {
                    paragraphs,
                    extras: Vec::new(),
                });
                self.body_sources
                    .0
                    .push(std::mem::replace(&mut sources, vec![opening]));
                multi = initial_multi;
                column_mm = opening.column_mm;
                line_width = opening.line_width;
                // Repeated headers and footers share the original source paths.
                let reported = self.blocks.chart_warnings.len();
                paragraphs = vec![self.compile_section_anchor(section, page, section_index)?];
                self.blocks.chart_warnings.truncate(reported);
                continue;
            }
            let path = format!("$.sections[{section_index}].blocks[{block_index}]");
            let mut emitted = self.blocks.compile_block(block, &path)?;
            if let BlockSpec::Table { id: Some(id), .. } = block {
                self.body_tables.push(BodyTable {
                    id: id.clone(),
                    section: self.blocks.document.sections.len() + output.len(),
                    paragraph: paragraphs.len(),
                    raised_cells: std::mem::take(&mut self.blocks.raised_cells),
                });
            }
            if std::mem::take(&mut column_break) {
                emitted[0].header.break_type |= 0x08;
            }
            if let Some(columns) = pending.take() {
                // #881 Hangul saves both transitions as a leading cold on the first
                // content paragraph, with bit 1 set and no extra blank paragraph.
                let mut prefix = hwp_model::Paragraph::default();
                append_control(
                    &mut prefix,
                    hwp_model::ctrl_char::SECTION_COLUMN_DEF,
                    columns.control(),
                )?;
                let first = emitted.first_mut().ok_or_else(|| ComposeError::Compile {
                    path,
                    message: "column change requires a paragraph".into(),
                })?;
                hwp_convert::report_blocks::move_leading_definitions(&mut prefix, first);
                first.header.break_type |= 0x02;
            }
            let source = BodySource {
                block: Some(block_index),
                column_mm,
                line_width,
                ..opening
            };
            sources.extend(emitted.iter().map(|_| source));
            paragraphs.extend(emitted);
        }
        output.push(hwp_model::Section {
            paragraphs,
            extras: Vec::new(),
        });
        self.body_sources.0.push(sources);
        // The checks apply to the whole `sections[]` entry, on both sides of a section break.
        if !section.multi_column() {
            return Ok(output);
        }
        let first = self.blocks.document.sections.len();
        for (offset, part) in output.iter().enumerate() {
            let at = first + offset;
            for (index, paragraph) in part.paragraphs.iter().enumerate() {
                let width = self.body_sources.0[at][index].line_width;
                let place = format!("paragraph {index}");
                if let Some(message) = without_text_width(
                    &self.blocks.document,
                    paragraph,
                    &place,
                    width,
                    "column",
                    "",
                ) {
                    return Err(ComposeError::Compile {
                        path: self.body_sources.path(at, index),
                        message,
                    });
                }
            }
            let refusal = part
                .paragraphs
                .iter()
                .enumerate()
                .find_map(|(index, paragraph)| {
                    let width = self
                        .body_sources
                        .column_paragraph_refusal(at, index, paragraph)?;
                    Some((index, width))
                });
            if let Some((index, width)) = refusal {
                return Err(ComposeError::Compile {
                    path: self.body_sources.path(at, index),
                    message: match width {
                        Some(width) => column_width_message(index, width),
                        None => format!(
                            "unsupported object in column layout at paragraph {index}. Use text or a standalone inline table. Use a standalone inline image or chart within the column width, without a caption or outer margins. Move other objects to a single-column section"
                        ),
                    },
                });
            }
        }
        Ok(output)
    }

    fn compile_section_anchor(
        &mut self,
        section: &SectionSpec,
        page: PageSpec,
        section_index: usize,
    ) -> Result<hwp_model::Paragraph, ComposeError> {
        let mut paragraph = hwp_model::Paragraph {
            char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
            header: hwp_model::ParaHeaderInfo {
                break_type: 0x03,
                ..hwp_model::ParaHeaderInfo::default()
            },
            ..hwp_model::Paragraph::default()
        };
        append_control(
            &mut paragraph,
            hwp_model::ctrl_char::SECTION_COLUMN_DEF,
            hwp_model::Control::SectionDef(hwp_model::SectionDef {
                data: Vec::new(),
                page: Some(page_def(page)),
                extras: Vec::new(),
                secpr_raw_children: Vec::new(),
                secpr_xmlns: Vec::new(),
                footnote_shape_raw: None,
                endnote_shape_raw: None,
                page_border_fills_raw: Vec::new(),
            }),
        )?;
        append_control(
            &mut paragraph,
            hwp_model::ctrl_char::SECTION_COLUMN_DEF,
            section
                .columns
                .as_ref()
                .unwrap_or(&ColumnsSpec {
                    count: 1,
                    gap_mm: 0.0,
                    divider: None,
                })
                .control(),
        )?;
        if let Some(header) = &section.header {
            self.append_header_footer(
                &mut paragraph,
                header,
                *b"head",
                &format!("$.sections[{section_index}].header"),
            )?;
        }
        if let Some(footer) = &section.footer {
            self.append_header_footer(
                &mut paragraph,
                footer,
                *b"foot",
                &format!("$.sections[{section_index}].footer"),
            )?;
        }
        if let Some(page_number) = &section.page_number {
            // The document starts at the first section's number; a later one restarts with its own
            // control.
            if section_index == 0 {
                self.blocks.document.header.properties.start_numbers[0] =
                    u16::try_from(page_number.start).expect("validated page number");
            }
            if !self.continued_numbers.contains(&section_index) {
                let mut new_number = Vec::with_capacity(6);
                new_number.extend_from_slice(&0_u32.to_le_bytes());
                new_number.extend_from_slice(
                    &u16::try_from(page_number.start)
                        .expect("validated page number")
                        .to_le_bytes(),
                );
                append_control(
                    &mut paragraph,
                    hwp_model::ctrl_char::PAGE_CONTROL,
                    generic_control(*b"nwno", new_number),
                )?;
            }

            let side = page_number
                .suffix
                .as_deref()
                .and_then(|suffix| suffix.encode_utf16().next())
                .unwrap_or(0);
            let position = page_number_position_code(page_number.position);
            let mut data = Vec::with_capacity(12);
            data.extend_from_slice(&(u32::from(position) << 8).to_le_bytes());
            data.extend_from_slice(&[0_u8; 6]);
            data.extend_from_slice(&side.to_le_bytes());
            append_control(
                &mut paragraph,
                hwp_model::ctrl_char::PAGE_CONTROL,
                generic_control(*b"pgnp", data),
            )?;
        }
        Ok(paragraph)
    }

    fn append_header_footer(
        &mut self,
        paragraph: &mut hwp_model::Paragraph,
        spec: &HeaderFooterSpec,
        ctrl_id: [u8; 4],
        path: &str,
    ) -> Result<(), ComposeError> {
        // A header or footer is laid out across the page, not in the columns.
        let columns_section = self.blocks.columns_section.take();
        for (apply, label, blocks) in [
            (0_u32, "default", &spec.default),
            (1_u32, "even", &spec.even),
            (2_u32, "odd", &spec.odd),
        ] {
            if blocks.is_empty() {
                continue;
            }
            let mut paragraphs = Vec::new();
            for (index, block) in blocks.iter().enumerate() {
                paragraphs.extend(
                    self.blocks
                        .compile_block(block, &format!("{path}.{label}[{index}]"))?,
                );
            }
            if paragraphs.is_empty() {
                paragraphs.push(self.blocks.empty_paragraph());
            }
            let mut data = Vec::with_capacity(8);
            data.extend_from_slice(&apply.to_le_bytes());
            data.extend_from_slice(&0_u32.to_le_bytes());
            append_control(
                paragraph,
                hwp_model::ctrl_char::HEADER_FOOTER,
                hwp_model::Control::Generic(hwp_model::GenericControl {
                    ctrl_id,
                    data,
                    paragraph_lists: vec![hwp_model::ParagraphList {
                        header_data: Vec::new(),
                        paragraphs,
                    }],
                    extras: Vec::new(),
                    raw_children: Vec::new(),
                    gso_shapes: Vec::new(),
                    equation: None,
                    column_def: None,
                    caption: None,
                    hwpx_raw_xml: None,
                    chart: None,
                    container_box: None,
                }),
            )?;
        }
        self.blocks.columns_section = columns_section;
        Ok(())
    }
}

fn merge_style(target: &mut StyleSpec, own: &StyleSpec) {
    macro_rules! merge {
        ($field:ident) => {
            if own.$field.is_some() {
                target.$field = own.$field.clone();
            }
        };
    }
    merge!(font_family);
    merge!(font_size_pt);
    merge!(bold);
    merge!(italic);
    merge!(underline);
    merge!(strike);
    merge!(color);
    merge!(background);
    merge!(align);
    merge!(margin_left_mm);
    merge!(margin_right_mm);
    merge!(spacing_before_pt);
    merge!(spacing_after_pt);
    merge!(line_height_percent);
    merge!(keep_with_next);
    merge!(keep_lines);
    merge!(char_width_percent);
    merge!(letter_spacing_percent);
    merge!(indent_first_line_mm);
    // resolve_style inherits tab ids separately to avoid copying potentially large lists.
}

fn apply_char_style(
    header: &mut hwp_model::DocHeader,
    shape: &mut hwp_model::CharShape,
    style: &StyleSpec,
) {
    if let Some(font) = &style.font_family {
        shape.face_ids = ensure_font(header, font);
    }
    if let Some(size) = style.font_size_pt {
        shape.base_size = pt_to_hwp(size);
    }
    if let Some(value) = style.bold {
        shape.attr = (shape.attr & !(1 << 1)) | (u32::from(value) << 1);
    }
    if let Some(value) = style.italic {
        shape.attr = (shape.attr & !1) | u32::from(value);
    }
    if let Some(value) = style.underline {
        shape.attr = (shape.attr & !(0x3 << 2)) | (u32::from(value) << 2);
        if value {
            shape.underline_shape = 1;
            if shape.underline_color == 0xFFFF_FFFF {
                shape.underline_color = shape.text_color;
            }
        }
    }
    if let Some(value) = style.strike {
        shape.strike = value;
    }
    if let Some(value) = style.color.as_deref().and_then(parse_color) {
        shape.text_color = value;
    }
    if let Some(value) = style.background.as_deref().and_then(parse_color) {
        shape.shade_color = value;
    }
    // The validator bounds both to a signed byte; clamp so a direct compile caller cannot wrap.
    if let Some(value) = style.char_width_percent {
        shape.ratios = [value.clamp(50, 200) as u8; hwp_model::LANG_COUNT];
    }
    if let Some(value) = style.letter_spacing_percent {
        shape.spacings = [value.clamp(-50, 50) as i8; hwp_model::LANG_COUNT];
    }
}

fn apply_run_format(
    header: &mut hwp_model::DocHeader,
    shape: &mut hwp_model::CharShape,
    format: &RunFormatSpec,
) {
    let style = StyleSpec {
        font_family: format.font_family.clone(),
        font_size_pt: format.font_size_pt,
        bold: format.bold,
        italic: format.italic,
        underline: format.underline,
        strike: format.strike,
        color: format.color.clone(),
        background: format.background.clone(),
        char_width_percent: format.char_width_percent,
        letter_spacing_percent: format.letter_spacing_percent,
        ..StyleSpec::default()
    };
    apply_char_style(header, shape, &style);
}

fn apply_para_style(shape: &mut hwp_model::ParaShape, style: &StyleSpec) {
    hwp_convert::format::apply_keep_flags(shape, style.keep_with_next, style.keep_lines, None);
    if let Some(align) = style.align {
        let value = match align {
            Alignment::Justify => 0,
            Alignment::Left => 1,
            Alignment::Right => 2,
            Alignment::Center => 3,
            Alignment::Distribute => 4,
        };
        shape.attr1 = (shape.attr1 & !(0x7 << 2)) | (value << 2);
    }
    // A paragraph shape keeps these four fields at 2 x HWPUNIT
    // (docs/design/05-rendering.md, section 0), while the spec states millimetres and points.
    if let Some(value) = style.margin_left_mm {
        shape.margin_left = mm_to_hwp(value) * 2;
    }
    if let Some(value) = style.margin_right_mm {
        shape.margin_right = mm_to_hwp(value) * 2;
    }
    if let Some(value) = style.spacing_before_pt {
        shape.spacing_top = pt_to_hwp(value) * 2;
    }
    if let Some(value) = style.spacing_after_pt {
        shape.spacing_bottom = pt_to_hwp(value) * 2;
    }
    if let Some(value) = style.line_height_percent {
        shape.line_spacing_type = 0;
        shape.line_spacing = i32::from(value);
        shape.line_spacing_old = i32::from(value);
    }
    if let Some(value) = style.indent_first_line_mm {
        // Paragraph geometry is twice HWPUNIT (`layout::para_geometry` divides by 200), so a
        // negative value is a hanging indent at the same magnitude.
        shape.indent = mm_to_hwp(value) * 2;
    }
}

/// The face id of `font` in each of the seven language tables, appending the face to every table
/// that lacks it.
///
/// The tables are separate and need not be parallel: a real document's Hangul table can hold
/// `휴먼고딕` at index 3 while its Latin table holds `휴먼명조` there, and the tables differ in
/// length. So each table is searched for the name on its own, and a missing face is appended at
/// that table's own next index. Reusing one id for all seven (the compose document's tables are
/// built identical, which is why that worked there) names a different font in six of them.
fn ensure_font(header: &mut hwp_model::DocHeader, font: &str) -> [u16; hwp_model::LANG_COUNT] {
    std::array::from_fn(|language| {
        let table = &mut header.fonts[language];
        let index = table
            .iter()
            .position(|face| face.name == font)
            .unwrap_or_else(|| {
                table.push(hwp_model::FaceName {
                    attr: 1,
                    name: font.to_string(),
                    default_name: Some(font.to_string()),
                    ..hwp_model::FaceName::default()
                });
                table.len() - 1
            });
        u16::try_from(index).unwrap_or(u16::MAX)
    })
}

fn find_or_push_char_shape(
    header: &mut hwp_model::DocHeader,
    shape: hwp_model::CharShape,
) -> Result<hwp_model::CharShapeId, ComposeError> {
    if let Some(index) = header
        .char_shapes
        .iter()
        .position(|candidate| *candidate == shape)
    {
        return Ok(hwp_model::CharShapeId(
            u16::try_from(index).unwrap_or(u16::MAX),
        ));
    }
    let id = u16::try_from(header.char_shapes.len()).map_err(|_| ComposeError::Compile {
        path: "$.styles".to_string(),
        message: "character shape table exceeds u16".to_string(),
    })?;
    header.char_shapes.push(shape);
    Ok(hwp_model::CharShapeId(id))
}

fn find_or_push_para_shape(
    header: &mut hwp_model::DocHeader,
    shape: hwp_model::ParaShape,
) -> Result<hwp_model::ParaShapeId, ComposeError> {
    if let Some(index) = header
        .para_shapes
        .iter()
        .position(|candidate| *candidate == shape)
    {
        return Ok(hwp_model::ParaShapeId(
            u16::try_from(index).unwrap_or(u16::MAX),
        ));
    }
    let id = u16::try_from(header.para_shapes.len()).map_err(|_| ComposeError::Compile {
        path: "$.styles".to_string(),
        message: "paragraph shape table exceeds u16".to_string(),
    })?;
    header.para_shapes.push(shape);
    Ok(hwp_model::ParaShapeId(id))
}

/// Catalogues `stops` as one TAB_DEF and returns its id. Only the semantic table is appended:
/// the hwpx writer reads `tab_stops`, and the hwp5 writer generates the record for an id that
/// has no raw payload (`hwp5::write::tab_defs_for_write`), so no native bytes are minted here.
fn push_tab_def(
    header: &mut hwp_model::DocHeader,
    stops: &[TabStopSpec],
    style: &str,
) -> Result<u16, ComposeError> {
    // Even an omitted tabProperties table can have live paragraph references.
    // Reserve their slots just as document_merge::tab_slot_count does.
    let referenced = header
        .para_shapes
        .iter()
        .map(|shape| usize::from(shape.tab_def_id) + 1)
        .max()
        .unwrap_or(0);
    let id = u16::try_from(
        referenced
            .max(header.tab_stops.len())
            .max(header.tab_defs.len()),
    )
    .map_err(|_| ComposeError::Compile {
        path: format!("$.styles.{style}.tab_stops"),
        message: "tab definition table exceeds u16".to_string(),
    })?;
    while header.tab_stops.len() < usize::from(id) {
        header.tab_stops.push(hwp_model::TabDef::default());
    }
    let mut items: Vec<hwp_model::TabItem> = stops
        .iter()
        .map(|stop| hwp_model::TabItem {
            pos: mm_to_hwp(stop.position_mm),
            kind: tab_align_code(stop.align),
            fill: tab_leader_code(stop.leader),
        })
        .collect();
    items.sort_by_key(|item| item.pos);
    if items.len() > usize::from(u16::MAX) {
        return Err(ComposeError::Compile {
            path: format!("$.styles.{style}.tab_stops"),
            message: "a tab definition holds at most 65535 stops".to_string(),
        });
    }
    header.tab_stops.push(hwp_model::TabDef { attr: 0, items });
    Ok(id)
}

fn tab_align_code(align: TabAlign) -> u8 {
    match align {
        TabAlign::Left => 0,
        TabAlign::Right => 1,
        TabAlign::Center => 2,
        TabAlign::Decimal => 3,
    }
}

fn tab_leader_code(leader: TabLeader) -> u8 {
    match leader {
        TabLeader::None => 0,
        TabLeader::Solid => 1,
        TabLeader::Dash => 2,
        TabLeader::Dot => 3,
    }
}

/// Whether a length does not fit an available width. The file stores whole HWPUNIT, and equal
/// lengths can differ in the last `f32` digit, which may put them on two sides of one rounding step.
fn is_wider(length_mm: f32, available_mm: f32) -> bool {
    !length_mm.is_finite() || mm_to_hwp(length_mm) > width_limit(available_mm)
}

/// The width the file stores for a cell or table over these columns, in HWPUNIT. Each column is
/// rounded by itself, so the sum can differ from the rounded sum of the lengths.
fn columns_width(span: &[TableColumnSpec]) -> i32 {
    span.iter()
        .map(|column| mm_to_hwp(column.width_mm))
        .fold(0, i32::saturating_add)
}

/// The width between the left and right padding of a cell, in HWPUNIT, negative when the padding
/// is wider.
fn writable_cell_width(span: &[TableColumnSpec], left: u16, right: u16) -> i32 {
    columns_width(span)
        .saturating_sub(i32::from(left))
        .saturating_sub(i32::from(right))
}

/// The widest object, in HWPUNIT, that an available width takes.
fn width_limit(available_mm: f32) -> i32 {
    mm_to_hwp(available_mm).saturating_add(1)
}

/// The error for a visual that is wider than its column.
pub(crate) fn column_width_message(paragraph: usize, column_mm: f32) -> String {
    format!(
        "the visual at paragraph {paragraph} is wider than its {column_mm:.3} mm column layout. Reduce width_mm to fit or place the visual in a wider column"
    )
}

fn page_def(page: PageSpec) -> hwp_model::PageDef {
    // The file keeps the portrait extent, and the attribute alone rotates the page
    // (`PageDef::paper`). Hangul draws a swapped extent as a portrait page.
    let width = mm_to_hwp(page.width_mm.min(page.height_mm));
    let height = mm_to_hwp(page.width_mm.max(page.height_mm));
    hwp_model::PageDef {
        width: hwp_model::HwpUnit(width),
        height: hwp_model::HwpUnit(height),
        margin_left: hwp_model::HwpUnit(mm_to_hwp(page.margin_left_mm)),
        margin_right: hwp_model::HwpUnit(mm_to_hwp(page.margin_right_mm)),
        margin_top: hwp_model::HwpUnit(mm_to_hwp(page.margin_top_mm)),
        margin_bottom: hwp_model::HwpUnit(mm_to_hwp(page.margin_bottom_mm)),
        margin_header: hwp_model::HwpUnit(mm_to_hwp(page.margin_header_mm)),
        margin_footer: hwp_model::HwpUnit(mm_to_hwp(page.margin_footer_mm)),
        gutter: hwp_model::HwpUnit(mm_to_hwp(page.gutter_mm)),
        attr: u32::from(page.orientation == PageOrientation::Landscape),
    }
}

fn generic_control(ctrl_id: [u8; 4], data: Vec<u8>) -> hwp_model::Control {
    hwp_model::Control::Generic(hwp_model::GenericControl {
        ctrl_id,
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
    })
}

fn document_spec_caption(
    caption: &CaptionSpec,
    side: hwp_model::CaptionSide,
) -> hwp_model::Caption {
    let mut paragraphs = vec![caption_text_paragraph(&caption.text)];
    if let Some(english) = caption
        .caption_en
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        paragraphs.push(caption_text_paragraph(english));
    }
    hwp_model::Caption {
        side,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 0,
        width: None,
        last_width: 0,
        paragraphs,
    }
}

fn caption_text_paragraph(text: &str) -> hwp_model::Paragraph {
    hwp_model::Paragraph {
        chars: text
            .chars()
            .map(hwp_model::HwpChar::Text)
            .chain(std::iter::once(hwp_model::HwpChar::CharCtrl(13)))
            .collect(),
        char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
        ..hwp_model::Paragraph::default()
    }
}

fn append_control(
    paragraph: &mut hwp_model::Paragraph,
    code: u16,
    control: hwp_model::Control,
) -> Result<(), ComposeError> {
    let index = u32::try_from(paragraph.controls.len()).map_err(|_| ComposeError::Compile {
        path: "$".to_string(),
        message: "paragraph control count exceeds u32".to_string(),
    })?;
    let ctrl_id = control.ctrl_id();
    let mut reverse = ctrl_id;
    reverse.reverse();
    let mut payload = vec![0_u8; 12];
    payload[..4].copy_from_slice(&reverse);
    paragraph.chars.push(hwp_model::HwpChar::ExtCtrl {
        code,
        ctrl_id,
        payload,
        ctrl_index: Some(index),
    });
    paragraph.controls.push(control);
    Ok(())
}

fn append_field(
    paragraph: &mut hwp_model::Paragraph,
    name: &str,
    value: &str,
    shape: hwp_model::CharShapeId,
) -> Result<(), ComposeError> {
    let ctrl_id = *b"%clk";
    // Hangul gives the field start the size of the value after it. A start in another size would
    // set the saved height of a line that begins with the field.
    set_run_shape(paragraph, shape);
    let raw_children = vec![hwp_model::OpaqueRecord {
        tag: 0x0057,
        data: hwp_convert::field::make_field_ctrl_data(name),
        children: Vec::new(),
    }];
    append_control(
        paragraph,
        hwp_model::ctrl_char::FIELD_START,
        hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id,
            data: vec![0_u8; 11],
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children,
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }),
    )?;
    append_text(paragraph, value);
    paragraph.chars.push(hwp_model::HwpChar::InlineCtrl {
        code: hwp_model::ctrl_char::FIELD_END,
        payload: hwp_convert::field::field_end_payload(&ctrl_id),
    });
    Ok(())
}

fn append_text(paragraph: &mut hwp_model::Paragraph, value: &str) {
    for character in value.chars() {
        if character == '\t' {
            paragraph.chars.push(hwp_model::HwpChar::InlineCtrl {
                code: hwp_model::ctrl_char::TAB,
                payload: vec![0; 12],
            });
        } else {
            paragraph.chars.push(hwp_model::HwpChar::Text(character));
        }
    }
}

fn set_run_shape(paragraph: &mut hwp_model::Paragraph, shape: hwp_model::CharShapeId) {
    let position = paragraph.wchar_len();
    if paragraph
        .char_shape_runs
        .last()
        .is_some_and(|(_, current)| *current == shape)
    {
        return;
    }
    if let Some(last) = paragraph.char_shape_runs.last_mut()
        && last.0 == position
    {
        last.1 = shape;
    } else {
        paragraph.char_shape_runs.push((position, shape));
    }
}

fn page_number_position_code(position: PageNumberPosition) -> u8 {
    match position {
        PageNumberPosition::TopLeft => 1,
        PageNumberPosition::TopCenter => 2,
        PageNumberPosition::TopRight => 3,
        PageNumberPosition::BottomLeft => 4,
        PageNumberPosition::BottomCenter => 5,
        PageNumberPosition::BottomRight => 6,
        PageNumberPosition::Outside => 8,
        PageNumberPosition::Inside => 10,
    }
}

fn hwpunit_to_mm_f32(value: i32) -> f32 {
    (f64::from(value) * 25.4 / f64::from(hwp_model::HwpUnit::PER_INCH)) as f32
}

/// Why a paragraph has no room for text: the body column or the table cell that holds it has no
/// width for a line, or the margins and indent take all of it. `at` says which paragraph it is, and
/// `width` and `place` describe that column or cell; `parts` says what the width is left from.
/// A paragraph without text, margins or indent passes whatever the width is.
/// Every length is the stored one: 20 mm is stored as 19.999 mm. Those that the spec sets are shown in
/// HWPUNIT too, and the line width that is left is shown in mm only.
fn without_text_width(
    document: &hwp_model::Document,
    paragraph: &hwp_model::Paragraph,
    at: &str,
    width: i32,
    place: &str,
    parts: &str,
) -> Option<String> {
    if let Some(shape) = document
        .header
        .para_shapes
        .get(paragraph.para_shape.0 as usize)
    {
        // A paragraph shape stores twice the length.
        let settings = [
            ("margin_left_mm", shape.margin_left / 2),
            ("margin_right_mm", shape.margin_right / 2),
            ("indent_first_line_mm", shape.indent / 2),
        ];
        let taken: i32 = settings.iter().map(|(_, value)| value.abs()).sum();
        let has_text = paragraph
            .chars
            .iter()
            .any(|c| matches!(c, hwp_model::HwpChar::Text(_)));
        // A stored line is rounded down to 4 HWPUNIT, so less than that is no width.
        if (taken > 0 || has_text) && width - taken < 4 {
            let named = settings
                .iter()
                .filter(|(_, value)| *value != 0)
                .map(|(name, value)| {
                    format!("{name} {:.3}, {value} HWPUNIT", hwpunit_to_mm_f32(*value))
                })
                .collect::<Vec<_>>()
                .join("; ");
            let (named, reduce) = if named.is_empty() {
                (named, "")
            } else {
                (
                    format!(" ({named})"),
                    "reduce the margins or the indent, or ",
                )
            };
            return Some(format!(
                "{at} has no room for text in the {:.3} mm width of its {place}{parts}{named}; {reduce}use a wider {place}",
                hwpunit_to_mm_f32(width.max(0))
            ));
        }
    }
    paragraph.controls.iter().find_map(|control| {
        let hwp_model::Control::Table(table) = control else {
            return None;
        };
        table.cells.iter().find_map(|cell| {
            let [left, right, ..] = table.cell_margins(cell);
            // Line synthesis rounds the inner width down to 4 before it takes the margins off.
            let inner = cell.width.0 - i32::from(left) - i32::from(right);
            let width = inner.div_euclid(4) * 4;
            // The rounding can take a width that the lengths in mm do not show.
            let [cell_width, left, right] = [cell.width.0, left.into(), right.into()]
                .map(|value| format!("{:.3} mm ({value} HWPUNIT)", hwpunit_to_mm_f32(value)));
            let parts = format!(", {cell_width} wide with padding of {left} left and {right} right");
            cell.paragraphs
                .iter()
                .enumerate()
                .find_map(|(index, paragraph)| {
                    let at = format!(
                        "paragraph {index} of the table cell at row {}, column {} (counted from 0) in {at}",
                        cell.row, cell.col
                    );
                    without_text_width(document, paragraph, &at, width, "table cell", &parts)
                })
        })
    })
}

pub(crate) fn mm_to_hwp(value: f32) -> i32 {
    (f64::from(value) / 25.4 * f64::from(hwp_model::HwpUnit::PER_INCH)).round() as i32
}

fn pt_to_hwp(value: f32) -> i32 {
    (f64::from(value) * f64::from(hwp_model::HwpUnit::PER_PT)).round() as i32
}

/// Paragraphs of the body, the tables and the nested lists of `document`.
pub fn count_document_paragraphs(document: &hwp_model::Document) -> usize {
    fn count(paragraph: &hwp_model::Paragraph) -> usize {
        1 + paragraph
            .controls
            .iter()
            .map(|control| match control {
                hwp_model::Control::Table(table) => table
                    .cells
                    .iter()
                    .flat_map(|cell| &cell.paragraphs)
                    .map(count)
                    .sum(),
                hwp_model::Control::Generic(generic) => generic
                    .paragraph_lists
                    .iter()
                    .flat_map(|list| &list.paragraphs)
                    .map(count)
                    .sum(),
                _ => 0,
            })
            .sum::<usize>()
    }
    document
        .sections
        .iter()
        .flat_map(|section| &section.paragraphs)
        .map(count)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_spec() -> DocumentSpec {
        DocumentSpec {
            version: SpecVersion::V1,
            metadata: MetadataSpec::default(),
            page: PageSpec::default(),
            styles: BTreeMap::new(),
            lists: BTreeMap::new(),
            sections: vec![SectionSpec {
                id: None,
                page: None,
                columns: None,
                header: None,
                footer: None,
                page_number: None,
                blocks: vec![BlockSpec::Paragraph {
                    style: None,
                    list: None,
                    keep_with_next: None,
                    keep_lines: None,
                    runs: vec![RunSpec::Text {
                        text: "본문".to_string(),
                        style: None,
                        format: RunFormatSpec::default(),
                    }],
                }],
            }],
        }
    }

    /// The existing document the factored compiler targets: the committed HWPX sample, whose
    /// header tables are nothing like the ones `hwp compose` builds (57 character shapes, 58
    /// paragraph shapes, 30 styles, 22 border fills), loaded through the real reader.
    fn existing_document() -> hwp_model::Document {
        let sample =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/samples/report-tables.hwpx");
        hwpx::read_document(&sample)
            .expect("the committed sample reads")
            .document
    }

    fn text_paragraph(style: Option<&str>, text: &str) -> BlockSpec {
        BlockSpec::Paragraph {
            style: style.map(str::to_string),
            list: None,
            keep_with_next: None,
            keep_lines: None,
            runs: vec![RunSpec::Text {
                text: text.to_string(),
                style: None,
                format: RunFormatSpec::default(),
            }],
        }
    }

    fn one_cell_table(text: &str) -> BlockSpec {
        BlockSpec::Table {
            cell_defaults: None,
            align: None,
            outer_margin_mm: None,
            keep_with_next: None,
            placement: None,
            width_mm: None,
            caption: None,
            id: None,
            columns: vec![TableColumnSpec { width_mm: 30.0 }],
            rows: vec![TableRowSpec {
                height_mm: None,
                header: None,
                cell_defaults: None,
                cells: vec![TableCellSpec {
                    format: CellFormatSpec::default(),
                    col_span: 1,
                    row_span: 1,
                    blocks: vec![text_paragraph(None, text)],
                }],
            }],
        }
    }

    #[test]
    fn legacy_v1_spec_without_caption_fields_still_validates_and_builds() {
        let legacy = r#"{
          "version":"1.0",
          "sections":[{
            "blocks":[
              {
                "type":"table",
                "columns":[{"width_mm":30}],
                "rows":[{"cells":[{"blocks":[
                  {"type":"paragraph","runs":[{"type":"text","text":"Legacy table"}]}
                ]}]}]
              },
              {"type":"image","path":"legacy.gif","width_mm":10,"placement":"inline"}
            ]
          }]
        }"#;
        let root = std::env::temp_dir().join(format!(
            "hwp-document-spec-legacy-caption-fields-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("legacy.gif"), b"GIF89a\x01\x00\x01\x00").unwrap();
        let value: serde_json::Value = serde_json::from_str(legacy).unwrap();
        let schema: serde_json::Value = serde_json::from_str(include_str!(
            "../../../schemas/document-spec-v1.schema.json"
        ))
        .unwrap();
        let validator = jsonschema::validator_for(&schema).unwrap();
        assert!(
            validator.is_valid(&value),
            "{:?}",
            validator.iter_errors(&value).collect::<Vec<_>>()
        );

        let spec = parse_spec(legacy, SpecInputFormat::Json).expect("legacy v1 parses");
        validate_spec(&spec, &root).expect("legacy v1 validates");
        let compiled = compile_spec(&spec, &root, &root.join("legacy.hwpx"), true, false, &[])
            .expect("legacy v1 builds without new caption fields");
        assert_eq!(compiled.report.tables, 1);
        assert_eq!(compiled.report.images, 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn document_spec_table_and_image_blocks_compile_native_captions() {
        let root =
            std::env::temp_dir().join(format!("hwp-document-spec-caption-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("figure.gif"), b"GIF89a\x01\x00\x01\x00").unwrap();
        let mut compiler =
            BlockCompiler::over_document(existing_document(), BlockDefaults::COMPOSE, &root, &[]);
        let table = BlockSpec::Table {
            cell_defaults: None,
            align: None,
            outer_margin_mm: None,
            keep_with_next: None,
            placement: None,
            width_mm: None,
            caption: Some(CaptionSpec {
                text: "Table caption".into(),
                caption_en: Some("English table caption".into()),
            }),
            id: Some("table-result".into()),
            columns: vec![TableColumnSpec { width_mm: 30.0 }],
            rows: vec![TableRowSpec {
                height_mm: None,
                header: None,
                cell_defaults: None,
                cells: vec![TableCellSpec {
                    format: CellFormatSpec::default(),
                    col_span: 1,
                    row_span: 1,
                    blocks: vec![text_paragraph(None, "Cell")],
                }],
            }],
        };
        let paragraphs = compiler
            .compile_block(&table, "$.sections[0].blocks[0]")
            .unwrap();
        let hwp_model::Control::Table(table) = &paragraphs[0].controls[0] else {
            panic!("expected table control");
        };
        let caption = table.caption.as_ref().expect("native table caption");
        assert_eq!(caption.side, hwp_model::CaptionSide::Top);
        assert_eq!(caption.paragraphs[0].own_text(), "Table caption");
        assert_eq!(caption.paragraphs[1].own_text(), "English table caption");

        let image = BlockSpec::Image {
            path: PathBuf::from("figure.gif"),
            width_mm: 10.0,
            height_mm: None,
            alt: None,
            placement: ImagePlacement::Inline,
            caption: Some(CaptionSpec {
                text: "Figure caption".into(),
                caption_en: Some("English figure caption".into()),
            }),
            id: Some("figure-result".into()),
        };
        let paragraphs = compiler
            .compile_block(&image, "$.sections[0].blocks[1]")
            .unwrap();
        let picture = paragraphs[0]
            .controls
            .iter()
            .find_map(|control| match control {
                hwp_model::Control::Picture(picture) => Some(picture),
                _ => None,
            })
            .expect("picture control");
        let caption = picture.caption.as_ref().expect("native picture caption");
        assert_eq!(caption.side, hwp_model::CaptionSide::Bottom);
        assert_eq!(caption.paragraphs[0].own_text(), "Figure caption");
        assert_eq!(caption.paragraphs[1].own_text(), "English figure caption");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn document_spec_inline_table_keeps_font_based_line_spacing() {
        let mut compiler = BlockCompiler::over_document(
            existing_document(),
            BlockDefaults::COMPOSE,
            std::path::Path::new("."),
            &[],
        );
        let paragraphs = compiler
            .compile_block(&one_cell_table("Cell"), "$.blocks[0]")
            .unwrap();
        let hwp_model::Control::Table(table) = &paragraphs[0].controls[0] else {
            panic!("expected a table");
        };
        let placement = table.placement.as_ref().unwrap();
        assert!(placement.treat_as_char);
        assert!(!placement.affect_line_spacing);
    }

    /// Blocks compile against an existing document's header tables: the defaults a block falls
    /// back to are the ones the caller names, new styles and shapes are appended after the
    /// document's own rows, and nothing already in the header moves. Hardcoding the compose
    /// layout (style 0, paragraph shape 2, border fill 3) would pass the compose tests and fail
    /// here, because this document's roles are played by other rows.
    #[test]
    fn blocks_compile_against_an_existing_documents_header_tables() {
        let document = existing_document();
        let before = document.header.clone();
        let defaults = BlockDefaults {
            style: hwp_model::StyleId(23),
            para_shape: hwp_model::ParaShapeId(5),
            char_shape: hwp_model::CharShapeId(5),
            border_fill: hwp_model::BorderFillId(11),
        };
        assert_ne!(defaults, BlockDefaults::COMPOSE);
        assert!(
            before.border_fills.len() > 11 && before.para_shapes.len() > 5,
            "the chosen default ids exist in the sample"
        );

        let base_dir = PathBuf::new();
        let mut compiler = BlockCompiler::over_document(document, defaults, &base_dir, &[]);
        let mut styles = BTreeMap::new();
        styles.insert(
            "강조".to_string(),
            StyleSpec {
                bold: Some(true),
                font_size_pt: Some(17.0),
                ..StyleSpec::default()
            },
        );
        compiler.compile_styles(&styles).expect("styles register");

        let mut paragraphs = Vec::new();
        for (index, block) in [
            text_paragraph(None, "기본"),
            text_paragraph(Some("강조"), "새 스타일"),
            one_cell_table("셀"),
        ]
        .iter()
        .enumerate()
        {
            paragraphs.extend(
                compiler
                    .compile_block(block, &format!("$.blocks[{index}]"))
                    .expect("block compiles"),
            );
        }
        let counts = compiler.counts();
        let document = compiler.into_document();

        // A block that names no style gets the caller's defaults, not compose's.
        assert_eq!(paragraphs[0].style, defaults.style);
        assert_eq!(paragraphs[0].para_shape, defaults.para_shape);
        assert_eq!(
            paragraphs[0].char_shape_runs,
            vec![(0, defaults.char_shape)]
        );

        // A new style is appended after the document's 30 rows, and the paragraph names it.
        assert_eq!(document.header.styles.len(), before.styles.len() + 1);
        let new_id = u16::try_from(before.styles.len()).unwrap();
        assert_eq!(paragraphs[1].style, hwp_model::StyleId(new_id));
        assert_eq!(document.header.styles[usize::from(new_id)].name, "강조");
        let new_style = &document.header.styles[usize::from(new_id)];
        let new_char = &document.header.char_shapes[usize::from(new_style.char_shape.0)];
        assert!(
            new_char.is_bold(),
            "the style's bold reached its character shape"
        );
        assert_eq!(new_char.base_size, 1700);

        // The new shapes start from the defaults' shapes, not from compose's row 0 and row 2.
        // Row 5 differs from row 0 in its face ids and text colour, so a start from row 0 fails.
        let from_default = &before.char_shapes[usize::from(defaults.char_shape.0)];
        assert_ne!(from_default.face_ids, before.char_shapes[0].face_ids);
        assert_ne!(from_default.text_color, before.char_shapes[0].text_color);
        assert_eq!(new_char.face_ids, from_default.face_ids);
        assert_eq!(new_char.text_color, from_default.text_color);
        let from_para_default = &before.para_shapes[usize::from(defaults.para_shape.0)];
        let new_para = &document.header.para_shapes[usize::from(new_style.para_shape.0)];
        assert_eq!(new_para.margin_left, from_para_default.margin_left);

        // Nothing already in the header moved or changed.
        assert_eq!(
            &document.header.char_shapes[..before.char_shapes.len()],
            &before.char_shapes[..]
        );
        assert_eq!(
            &document.header.para_shapes[..before.para_shapes.len()],
            &before.para_shapes[..]
        );
        assert_eq!(
            &document.header.styles[..before.styles.len()],
            &before.styles[..]
        );
        assert_eq!(document.header.border_fills, before.border_fills);

        // The table takes the caller's border fill, and so does each of its cells.
        let hwp_model::Control::Table(table) = &paragraphs[2].controls[0] else {
            panic!("a table control expected");
        };
        assert_eq!(table.border_fill, defaults.border_fill);
        assert!(
            table
                .cells
                .iter()
                .all(|c| c.border_fill == defaults.border_fill)
        );
        assert_eq!(table.cells[0].paragraphs[0].para_shape, defaults.para_shape);
        assert_eq!(
            counts,
            BlockCounts {
                tables: 1,
                ..BlockCounts::default()
            }
        );
    }

    /// Every empty-paragraph caller (a table's anchor paragraph, an empty cell, an image, an
    /// equation, a field and the breaks) carries the target document's default style, not
    /// compose's style 0: they all go through the same constructor, and a paragraph that names
    /// style 0 in a document whose default style is another row restyles itself on the next
    /// open (T19-F1).
    #[test]
    fn every_empty_paragraph_kind_carries_the_documents_default_style() {
        let defaults = BlockDefaults {
            style: hwp_model::StyleId(23),
            para_shape: hwp_model::ParaShapeId(5),
            char_shape: hwp_model::CharShapeId(5),
            border_fill: hwp_model::BorderFillId(11),
        };
        let root = std::env::temp_dir().join(format!("hwp-bc-style-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("p.gif"), b"GIF89a\x01\x00\x01\x00").unwrap();
        let mut compiler = BlockCompiler::over_document(existing_document(), defaults, &root, &[]);

        let empty_cell_table = BlockSpec::Table {
            cell_defaults: None,
            align: None,
            outer_margin_mm: None,
            keep_with_next: None,
            placement: None,
            width_mm: None,
            caption: None,
            id: None,
            columns: vec![TableColumnSpec { width_mm: 30.0 }],
            rows: vec![TableRowSpec {
                height_mm: None,
                header: None,
                cell_defaults: None,
                cells: vec![TableCellSpec {
                    format: CellFormatSpec::default(),
                    col_span: 1,
                    row_span: 1,
                    blocks: Vec::new(),
                }],
            }],
        };
        let blocks: Vec<(&str, BlockSpec)> = vec![
            ("table anchor", one_cell_table("셀")),
            ("empty-cell table anchor", empty_cell_table),
            (
                "image",
                BlockSpec::Image {
                    path: PathBuf::from("p.gif"),
                    width_mm: 10.0,
                    height_mm: Some(10.0),
                    alt: None,
                    placement: ImagePlacement::Inline,
                    caption: None,
                    id: None,
                },
            ),
            (
                "equation",
                BlockSpec::Equation {
                    script: "a+b".to_string(),
                    width_mm: None,
                    height_mm: None,
                },
            ),
            (
                "field",
                BlockSpec::Field {
                    name: "n".to_string(),
                    value: "v".to_string(),
                    style: None,
                },
            ),
            (
                "page break",
                BlockSpec::Break {
                    kind: BreakKind::Page,
                },
            ),
            (
                "column break",
                BlockSpec::Break {
                    kind: BreakKind::Column,
                },
            ),
        ];
        let mut checked = 0;
        for (label, block) in &blocks {
            let paragraphs = compiler
                .compile_block(block, "$.blocks[0]")
                .unwrap_or_else(|error| panic!("{label}: {error:?}"));
            for paragraph in &paragraphs {
                assert_eq!(paragraph.style, defaults.style, "{label}");
                assert_eq!(paragraph.para_shape, defaults.para_shape, "{label}");
                checked += 1;
            }
            // The cells of a table are paragraphs too, including the one filled in for an empty
            // cell.
            if let Some(hwp_model::Control::Table(table)) = paragraphs[0].controls.first() {
                for cell in &table.cells {
                    for inner in &cell.paragraphs {
                        assert_eq!(inner.style, defaults.style, "{label} cell paragraph");
                        checked += 1;
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        // 7 blocks give 7 anchor paragraphs; the two tables add their cells' paragraphs: one
        // with text, one with the empty-cell placeholder.
        assert_eq!(
            checked, 9,
            "every kind and every cell paragraph was visited"
        );
    }

    /// A font family resolves to the face of THAT name in every language table. The seven tables
    /// of a real document differ in length and order (in `report-tables.hwpx`, `휴먼고딕` is the
    /// fourth Hangul face but `휴먼명조` is the fourth Latin one), so one id reused for all seven
    /// names a different font in six of them. A font the document lacks is appended to every
    /// table, at that table's own next index (T19-F2).
    #[test]
    fn font_family_resolves_per_language_table_in_an_existing_document() {
        let document = existing_document();
        let before: Vec<Vec<String>> = document
            .header
            .fonts
            .iter()
            .map(|table| table.iter().map(|face| face.name.clone()).collect())
            .collect();
        // The premise of the bug: the tables are not parallel.
        assert_eq!(before[0][3], "휴먼고딕");
        assert_ne!(before[1][3], "휴먼고딕");
        assert_ne!(before[0].len(), before[1].len());

        let mut compiler =
            BlockCompiler::over_document(document, BlockDefaults::COMPOSE, Path::new(""), &[]);
        let mut styles = BTreeMap::new();
        for (name, font) in [("기존", "휴먼고딕"), ("새것", "나눔손글씨")] {
            styles.insert(
                name.to_string(),
                StyleSpec {
                    font_family: Some(font.to_string()),
                    ..StyleSpec::default()
                },
            );
        }
        compiler.compile_styles(&styles).expect("styles register");
        let document = compiler.into_document();

        for (style_name, font) in [("기존", "휴먼고딕"), ("새것", "나눔손글씨")] {
            let style = document
                .header
                .styles
                .iter()
                .find(|style| style.name == style_name)
                .expect("the style was registered");
            let shape = &document.header.char_shapes[usize::from(style.char_shape.0)];
            for (language, table) in document.header.fonts.iter().enumerate() {
                let id = usize::from(shape.face_ids[language]);
                assert_eq!(
                    table.get(id).map(|face| face.name.as_str()),
                    Some(font),
                    "{style_name}: language table {language} names {:?} at id {id}, expected {font}",
                    table.get(id).map(|face| &face.name),
                );
            }
        }
        // A face is appended to a table only when that table lacks the name, at the table's own
        // end, and rows that were there did not move. `휴먼고딕` exists only in the Hangul table
        // here; `나눔손글씨` exists in none.
        for (language, names) in before.iter().enumerate() {
            let table = &document.header.fonts[language];
            let mut expected = names.clone();
            for font in ["휴먼고딕", "나눔손글씨"] {
                if !expected.iter().any(|name| name == font) {
                    expected.push(font.to_string());
                }
            }
            let actual: Vec<&str> = table.iter().map(|face| face.name.as_str()).collect();
            assert_eq!(actual, expected, "language table {language}");
        }
        assert_eq!(
            before
                .iter()
                .filter(|names| names.iter().any(|n| n == "휴먼고딕"))
                .count(),
            1,
            "the premise: the existing font is in exactly one language table"
        );
    }

    /// The compose defaults are the values the compiler used before it was factored, so
    /// `hwp compose` output does not move.
    #[test]
    fn the_compose_defaults_are_the_pre_factoring_constants() {
        let defaults = BlockDefaults::COMPOSE;
        assert_eq!(defaults.style, hwp_model::StyleId(0));
        assert_eq!(defaults.para_shape, hwp_model::ParaShapeId(2));
        assert_eq!(defaults.char_shape, hwp_model::CharShapeId(0));
        assert_eq!(defaults.border_fill, hwp_model::BorderFillId(3));
    }

    fn issue_codes(error: ComposeError) -> Vec<String> {
        error.issues().into_iter().map(|issue| issue.code).collect()
    }

    #[test]
    fn nested_run_unknown_property_is_rejected_in_json_and_yaml() {
        let json = r#"{
          "version": "1.0",
          "sections": [{
            "blocks": [{
              "type": "paragraph",
              "runs": [{"type": "text", "text": "x", "font_weight": 700}]
            }]
          }]
        }"#;
        let yaml = r#"
version: "1.0"
sections:
  - blocks:
      - type: paragraph
        runs:
          - type: text
            text: x
            font_weight: 700
"#;

        assert!(matches!(
            parse_spec(json, SpecInputFormat::Json),
            Err(ComposeError::Parse { .. })
        ));
        assert!(matches!(
            parse_spec(yaml, SpecInputFormat::Yaml),
            Err(ComposeError::Parse { .. })
        ));
    }

    #[test]
    fn unknown_block_and_table_cell_properties_are_rejected() {
        let block = r#"{
          "version": "1.0",
          "sections": [{"blocks": [{
            "type": "break", "kind": "page", "unknown": true
          }]}]
        }"#;
        let cell = r#"
version: "1.0"
sections:
  - blocks:
      - type: table
        columns:
          - width_mm: 20
        rows:
          - cells:
              - unknown: true
"#;
        assert!(matches!(
            parse_spec(block, SpecInputFormat::Json),
            Err(ComposeError::Parse { .. })
        ));
        assert!(matches!(
            parse_spec(cell, SpecInputFormat::Yaml),
            Err(ComposeError::Parse { .. })
        ));
    }

    #[test]
    fn flattened_known_run_format_is_accepted() {
        let json = r#"{
          "version": "1.0",
          "sections": [{
            "blocks": [{
              "type": "paragraph",
              "runs": [{"type": "text", "text": "x", "bold": true}]
            }]
          }]
        }"#;

        let parsed = parse_spec(json, SpecInputFormat::Json).expect("known format property");
        let BlockSpec::Paragraph { runs, .. } = &parsed.sections[0].blocks[0] else {
            panic!("paragraph expected");
        };
        let RunSpec::Text { format, .. } = &runs[0] else {
            panic!("text run expected");
        };
        assert_eq!(format.bold, Some(true));
    }

    #[test]
    fn names_are_bounded_by_unicode_scalars_not_utf8_bytes() {
        let mut accepted = minimal_spec();
        accepted
            .styles
            .insert("한".repeat(MAX_NAME_CHARS), StyleSpec::default());
        validate_spec(&accepted, Path::new(".")).expect("128 Korean scalars are valid");

        let mut rejected = minimal_spec();
        rejected
            .styles
            .insert("한".repeat(MAX_NAME_CHARS + 1), StyleSpec::default());
        let error = validate_spec(&rejected, Path::new(".")).expect_err("129 scalars");
        assert!(issue_codes(error).iter().any(|code| code == "invalid_name"));
    }

    #[test]
    fn section_ids_are_unique_logical_keys() {
        let mut spec = minimal_spec();
        spec.sections[0].id = Some("same".to_string());
        spec.sections.push(spec.sections[0].clone());
        let error = validate_spec(&spec, Path::new(".")).expect_err("duplicate id");
        assert!(issue_codes(error).iter().any(|code| code == "duplicate_id"));
    }

    #[test]
    fn bullet_start_cannot_be_silently_ignored() {
        let mut spec = minimal_spec();
        spec.lists.insert(
            "bullet".to_string(),
            ListSpec {
                kind: ListKind::Bullet,
                levels: vec![ListLevelSpec {
                    marker: "○".to_string(),
                    start: 2,
                    style: None,
                }],
            },
        );
        let error = validate_spec(&spec, Path::new(".")).expect_err("bullet start");
        assert!(error.issues().iter().any(|issue| {
            issue.code == "invalid_value" && issue.path == "$.lists.bullet.levels[0].start"
        }));
    }

    #[test]
    fn oversized_table_grid_is_rejected_before_occupancy_allocation() {
        let mut spec = minimal_spec();
        spec.sections[0].blocks = vec![BlockSpec::Table {
            cell_defaults: None,
            align: None,
            outer_margin_mm: None,
            keep_with_next: None,
            placement: None,
            width_mm: None,
            caption: None,
            id: None,
            columns: vec![TableColumnSpec { width_mm: 1.0 }; 101],
            rows: vec![
                TableRowSpec {
                    height_mm: None,
                    header: None,
                    cell_defaults: None,
                    cells: Vec::new()
                };
                1001
            ],
        }];

        let error = validate_spec(&spec, Path::new(".")).expect_err("grid exceeds limit");
        assert!(
            issue_codes(error)
                .iter()
                .any(|code| code == "limit_exceeded")
        );
    }

    #[test]
    fn declared_table_width_must_match_columns_and_page_body() {
        let mut spec = minimal_spec();
        spec.sections[0].blocks = vec![BlockSpec::Table {
            cell_defaults: None,
            align: None,
            outer_margin_mm: None,
            keep_with_next: None,
            placement: None,
            width_mm: Some(50.0),
            caption: None,
            id: None,
            columns: vec![
                TableColumnSpec { width_mm: 20.0 },
                TableColumnSpec { width_mm: 20.0 },
            ],
            rows: vec![TableRowSpec {
                height_mm: None,
                header: None,
                cell_defaults: None,
                cells: vec![
                    TableCellSpec {
                        format: CellFormatSpec::default(),
                        col_span: 1,
                        row_span: 1,
                        blocks: Vec::new(),
                    },
                    TableCellSpec {
                        format: CellFormatSpec::default(),
                        col_span: 1,
                        row_span: 1,
                        blocks: Vec::new(),
                    },
                ],
            }],
        }];

        let error = validate_spec(&spec, Path::new(".")).expect_err("width mismatch");
        assert!(
            issue_codes(error)
                .iter()
                .any(|code| code == "inconsistent_width")
        );
    }

    #[test]
    fn compile_maps_tab_to_inline_control() {
        let mut spec = minimal_spec();
        let BlockSpec::Paragraph { runs, .. } = &mut spec.sections[0].blocks[0] else {
            panic!("paragraph expected");
        };
        *runs = vec![RunSpec::Text {
            text: "가\t나".to_string(),
            style: None,
            format: RunFormatSpec::default(),
        }];

        let compiled = compile_spec(
            &spec,
            Path::new("."),
            Path::new("out.hwpx"),
            true,
            false,
            &[],
        )
        .expect("compile");
        let paragraph = &compiled.document.sections[0].paragraphs[1];
        assert!(paragraph.chars.iter().any(|character| matches!(
            character,
            hwp_model::HwpChar::InlineCtrl {
                code: hwp_model::ctrl_char::TAB,
                payload
            } if payload.len() == 12
        )));
        assert!(!paragraph.chars.contains(&hwp_model::HwpChar::Text('\t')));
    }

    #[test]
    fn non_empty_image_alt_fails_closed_for_block_and_run() {
        let root =
            std::env::temp_dir().join(format!("hwp-document-spec-alt-{}", std::process::id()));
        let asset = PathBuf::from("assets/image.gif");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join(&asset), b"GIF89a\x01\x00\x01\x00").unwrap();

        let mut block_spec = minimal_spec();
        block_spec.sections[0].blocks = vec![BlockSpec::Image {
            path: asset.clone(),
            width_mm: 10.0,
            height_mm: None,
            alt: Some("설명".to_string()),
            placement: ImagePlacement::Inline,
            caption: None,
            id: None,
        }];
        let error = validate_spec(&block_spec, &root).expect_err("alt unsupported");
        assert!(
            error.issues().iter().any(|issue| {
                issue.code == "unsupported_native" && issue.path.ends_with(".alt")
            })
        );

        let mut run_spec = minimal_spec();
        {
            let BlockSpec::Paragraph { runs, .. } = &mut run_spec.sections[0].blocks[0] else {
                panic!("paragraph expected");
            };
            *runs = vec![RunSpec::Image {
                path: asset.clone(),
                width_mm: 10.0,
                height_mm: None,
                alt: Some(String::new()),
            }];
        }
        validate_spec(&run_spec, &root).expect("empty alt is absent-equivalent");
        let BlockSpec::Paragraph { runs, .. } = &mut run_spec.sections[0].blocks[0] else {
            panic!("paragraph expected");
        };
        let RunSpec::Image { alt, .. } = &mut runs[0] else {
            panic!("image run expected");
        };
        *alt = Some("설명".to_string());
        let error = validate_spec(&run_spec, &root).expect_err("run alt unsupported");
        assert!(
            error.issues().iter().any(|issue| {
                issue.code == "unsupported_native" && issue.path.ends_with(".alt")
            })
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn omitted_image_height_preserves_intrinsic_aspect_ratio() {
        let root =
            std::env::temp_dir().join(format!("hwp-document-spec-ratio-{}", std::process::id()));
        let asset = PathBuf::from("assets/image.gif");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join(&asset), b"GIF89a\x02\x00\x01\x00").unwrap();
        let mut spec = minimal_spec();
        spec.sections[0].blocks = vec![BlockSpec::Image {
            path: asset.clone(),
            width_mm: 20.0,
            height_mm: None,
            alt: None,
            placement: ImagePlacement::Inline,
            caption: None,
            id: None,
        }];

        let compiled = compile_spec(&spec, &root, &root.join("out.hwpx"), true, false, &[])
            .expect("compile image");
        let picture = compiled.document.sections[0].paragraphs[1]
            .controls
            .iter()
            .find_map(|control| match control {
                hwp_model::Control::Picture(picture) => Some(picture),
                _ => None,
            })
            .expect("picture");
        assert_eq!(picture.width.0, mm_to_hwp(20.0));
        assert_eq!(picture.height.0, mm_to_hwp(10.0));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sandbox_roots_bind_image_assets() {
        let root =
            std::env::temp_dir().join(format!("hwp-document-spec-roots-{}", std::process::id()));
        let sandbox = root.join("sandbox");
        std::fs::create_dir_all(&sandbox).unwrap();
        let asset = PathBuf::from("assets/image.gif");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join(&asset), b"GIF89a\x02\x00\x01\x00").unwrap();
        let mut spec = minimal_spec();
        spec.sections[0].blocks = vec![BlockSpec::Image {
            path: asset,
            width_mm: 20.0,
            height_mm: None,
            alt: None,
            placement: ImagePlacement::Inline,
            caption: None,
            id: None,
        }];

        // An asset below base_dir but outside the allowed roots is rejected.
        let sandbox_only = vec![std::fs::canonicalize(&sandbox).unwrap()];
        let error = match compile_spec(
            &spec,
            &root,
            &root.join("out.hwpx"),
            true,
            false,
            &sandbox_only,
        ) {
            Ok(_) => panic!("asset outside roots must fail"),
            Err(error) => error,
        };
        assert!(
            error
                .issues()
                .iter()
                .any(|issue| issue.message.contains("asset_snapshot_outside_roots")),
            "{:?}",
            error.issues()
        );

        // An asset under the allowed roots composes as usual.
        let parent_root = vec![std::fs::canonicalize(&root).unwrap()];
        compile_spec(
            &spec,
            &root,
            &root.join("out.hwpx"),
            true,
            false,
            &parent_root,
        )
        .expect("asset under roots");

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn checked_in_examples_parse_and_schema_hash_is_frozen() {
        let json_spec = parse_spec(
            include_str!("../../../examples/document-spec-v1/basic.json"),
            SpecInputFormat::Json,
        )
        .expect("basic JSON");
        parse_spec(
            include_str!("../../../examples/document-spec-v1/comprehensive.yaml"),
            SpecInputFormat::Yaml,
        )
        .expect("comprehensive YAML");
        let yaml = serde_yaml::to_string(&json_spec).unwrap();
        assert_eq!(
            parse_spec(&yaml, SpecInputFormat::Yaml).expect("same model from YAML"),
            json_spec
        );

        let digest: [u8; 32] = Sha256::digest(include_bytes!(
            "../../../schemas/document-spec-v1.schema.json"
        ))
        .into();
        let actual = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        assert_eq!(
            actual,
            "70166038d870f4644b4901d72555de000109e030b13664ff1c8a365eac5b986d"
        );
    }
}
