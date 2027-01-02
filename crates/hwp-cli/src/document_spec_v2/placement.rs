//! Where a visual sits: in the line, or floating at a stated place.
//!
//! A floating position is an explicit distance from a named reference. Nothing here searches for
//! free space, so a box that does not fit is an issue with the JSON path of the field.

use std::collections::BTreeSet;

use serde::de::value::MapAccessDeserializer;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    HeaderFooterPages, Place, ResolvedLocation, SpecVersionV2, VisualSpec, header_footer,
    hwp_to_mm, issue, mm_to_hwp, stated,
};
use crate::document_spec::{self, SpecIssue};

/// The bare string `"inline"`, or a [`FloatingPlacement`] object.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum VisualPlacement {
    #[default]
    Inline,
    Floating(FloatingPlacement),
}

impl Serialize for VisualPlacement {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Inline => serializer.serialize_str("inline"),
            Self::Floating(floating) => floating.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for VisualPlacement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Placement;
        impl<'de> serde::de::Visitor<'de> for Placement {
            type Value = VisualPlacement;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("\"inline\" or a placement object with mode \"floating\"")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                if value == "inline" {
                    Ok(VisualPlacement::Inline)
                } else {
                    Err(E::invalid_value(serde::de::Unexpected::Str(value), &self))
                }
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                FloatingPlacement::deserialize(MapAccessDeserializer::new(map))
                    .map(VisualPlacement::Floating)
            }
        }
        deserializer.deserialize_any(Placement)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloatingPlacement {
    pub mode: FloatingMode,
    /// What `horizontal` and `vertical` are measured from.
    pub anchor: PlacementAnchor,
    pub horizontal: HorizontalPosition,
    pub vertical: VerticalPosition,
    pub wrap: PlacementWrap,
    /// Among visuals with the same wrap, the higher number is painted later.
    #[serde(default)]
    /// Wide, so that a value past `i32::MAX` gets the range error of this field.
    pub z_order: u64,
    /// Distance kept to the text on all four sides.
    #[serde(default)]
    pub outer_margin_mm: f32,
    #[serde(default)]
    pub allow_overlap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FloatingMode {
    Floating,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementAnchor {
    Paper,
    /// The body box: the paper without its margins, header and footer.
    Page,
    Column,
    Paragraph,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementWrap {
    BehindText,
    InFrontOfText,
    Square,
    TopAndBottom,
}

/// Exactly one of the two is set.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HorizontalPosition {
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub align: Option<HorizontalAlign>,
    /// From the left edge of the reference to the left edge of the box.
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub offset_mm: Option<f32>,
}

/// Exactly one of the two is set.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerticalPosition {
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub align: Option<super::VerticalAlign>,
    /// From the top edge of the reference to the top edge of the box.
    #[serde(
        default,
        deserialize_with = "stated",
        skip_serializing_if = "Option::is_none"
    )]
    pub offset_mm: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HorizontalAlign {
    Left,
    Center,
    Right,
}

const SUPPORTED: &str = "paper with behind_text or in_front_of_text, page with behind_text or \
                         in_front_of_text, paragraph with square or top_and_bottom";

/// A4 is 59528 x 84188 HWPUNIT in Hangul, one unit off the converted 210 x 297 mm.
const ROUNDING: i32 = 2;

/// The rules that need nothing but the visual itself.
pub(super) fn validate(
    version: SpecVersionV2,
    visual: &VisualSpec,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) {
    use PlacementAnchor::{Page, Paper, Paragraph};
    use PlacementWrap::{BehindText, InFrontOfText, Square, TopAndBottom};

    let VisualPlacement::Floating(floating) = visual.placement else {
        return;
    };
    let path = format!("{path}.placement");
    if version == SpecVersionV2::V2 {
        issues.push(issue(
            "floating_requires_v2_1",
            &path,
            "a floating placement requires version 2.1",
        ));
    }
    if visual.location.cell.is_some() {
        issues.push(issue(
            "unsupported_placement",
            &path,
            "a visual in a table cell is placed inline. Remove placement or name a body paragraph",
        ));
    }
    if matches!(visual.content, super::VisualContent::TextBox { .. }) {
        issues.push(issue(
            "unsupported_placement",
            &path,
            "a text box is placed inline. For a floating box use a rectangle shape with text and the \
             prefer_native policy, which places it as a picture",
        ));
    }
    if let Some((name, ..)) = visual.location.header_footer() {
        // Hangul paints an in_front_of_text picture of a header below the body text as well.
        if !matches!((floating.anchor, floating.wrap), (Paper | Page, BehindText)) {
            issues.push(issue(
                "unsupported_placement",
                &path,
                format!(
                    "this anchor and wrap are not supported in a {name}. Supported there: paper or page with behind_text"
                ),
            ));
        }
    } else if !matches!(
        (floating.anchor, floating.wrap),
        (Paper | Page, BehindText | InFrontOfText) | (Paragraph, Square | TopAndBottom)
    ) {
        issues.push(issue(
            "unsupported_placement",
            &path,
            format!("this anchor and wrap are not supported together. Supported: {SUPPORTED}"),
        ));
    }
    for (name, align, offset) in [
        (
            "horizontal",
            floating.horizontal.align.is_some(),
            floating.horizontal.offset_mm,
        ),
        (
            "vertical",
            floating.vertical.align.is_some(),
            floating.vertical.offset_mm,
        ),
    ] {
        if align == offset.is_some() {
            issues.push(issue(
                "invalid_placement",
                format!("{path}.{name}"),
                "state either align or offset_mm",
            ));
        }
        if offset.is_some_and(|mm| !mm.is_finite()) {
            issues.push(issue(
                "invalid_dimension",
                format!("{path}.{name}.offset_mm"),
                "offset must be finite",
            ));
        }
    }
    if floating.anchor == Paragraph
        && !matches!(
            floating.vertical.align,
            None | Some(super::VerticalAlign::Top)
        )
    {
        issues.push(issue(
            "unsupported_placement",
            format!("{path}.vertical.align"),
            "a paragraph anchor aligns to the top only. Use top or offset_mm",
        ));
    }
    if i32::try_from(floating.z_order).is_err() {
        issues.push(issue(
            "invalid_placement",
            format!("{path}.z_order"),
            format!("z_order must be at most {}", i32::MAX),
        ));
    }
    let margin = floating.outer_margin_mm;
    if !margin.is_finite() || !(0.0..=100.0).contains(&margin) {
        issues.push(issue(
            "invalid_dimension",
            format!("{path}.outer_margin_mm"),
            "outer margin must be finite and within 0..=100 mm",
        ));
    } else if margin > 0.0 && (floating.anchor, floating.wrap) != (Paragraph, Square) {
        // A header or footer takes no square wrap, so the body's advice would lead nowhere.
        let message = match visual.location.header_footer() {
            Some((name, ..)) => format!(
                "an outer margin is not supported in a {name}. Remove outer_margin_mm or set it to 0."
            ),
            None => {
                "an outer margin is supported for a paragraph anchor with square wrap only".into()
            }
        };
        issues.push(issue(
            "unsupported_placement",
            format!("{path}.outer_margin_mm"),
            message,
        ));
    }
}

/// A floating visual in HWPUNIT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FloatingBox {
    /// Distance from the anchor's left and top edge, as the document stores it. In a header or
    /// footer that is the edge of the header or footer box, whatever the anchor (#880).
    pub(super) offset: (i32, i32),
    /// Top left corner on the paper, or in the column and from the anchor paragraph.
    origin: (i32, i32),
    size: (i32, i32),
}

impl FloatingBox {
    fn overlaps(&self, other: &Self) -> bool {
        let apart = |a: i32, a_size: i32, b: i32, b_size: i32| {
            a + a_size <= b + ROUNDING || b + b_size <= a + ROUNDING
        };
        !apart(self.origin.0, self.size.0, other.origin.0, other.size.0)
            && !apart(self.origin.1, self.size.1, other.origin.1, other.size.1)
    }
}

/// Places a floating visual whose own values are valid. `None` is an inline visual or a box that
/// leaves its area, which is reported.
pub(super) fn resolve(
    visual: &VisualSpec,
    section: &hwp_model::Section,
    location: ResolvedLocation,
    path: &str,
    issues: &mut Vec<SpecIssue>,
) -> Option<FloatingBox> {
    let VisualPlacement::Floating(floating) = visual.placement else {
        return None;
    };
    let page = section.section_def()?.page.as_ref()?;
    let (paper_width, paper_height) = page.paper();
    let top = page.margin_top.0 + page.margin_header.0;
    let body_height = paper_height - top - page.margin_bottom.0 - page.margin_footer.0;
    let size = (mm_to_hwp(visual.width_mm), mm_to_hwp(visual.height_mm));
    // The corner and size of the reference, then the size of the area the box has to stay in.
    let (corner, reference, area, area_name) = match floating.anchor {
        PlacementAnchor::Paper => (
            (0, 0),
            (paper_width, paper_height),
            (paper_width, paper_height),
            "the paper",
        ),
        PlacementAnchor::Page | PlacementAnchor::Column => (
            (page.body_left(), top),
            (page.body_width(), body_height),
            (paper_width, paper_height),
            "the paper",
        ),
        // A section with several columns takes inline visuals only, so the column is the body.
        PlacementAnchor::Paragraph => (
            (0, 0),
            (page.body_width(), body_height),
            (page.body_width(), body_height),
            "the column of its paragraph",
        ),
    };
    let horizontal = match (floating.horizontal.offset_mm, floating.horizontal.align) {
        (Some(mm), _) => document_spec::mm_to_hwp(mm),
        (None, None | Some(HorizontalAlign::Left)) => 0,
        (None, Some(HorizontalAlign::Center)) => (reference.0 - size.0) / 2,
        (None, Some(HorizontalAlign::Right)) => reference.0 - size.0,
    };
    let vertical = match (floating.vertical.offset_mm, floating.vertical.align) {
        (Some(mm), _) => document_spec::mm_to_hwp(mm),
        (None, None | Some(super::VerticalAlign::Top)) => 0,
        (None, Some(super::VerticalAlign::Center)) => (reference.1 - size.1) / 2,
        (None, Some(super::VerticalAlign::Bottom)) => reference.1 - size.1,
    };
    let mut inside = true;
    for (name, start, length, limit) in [
        (
            "horizontal",
            corner.0.saturating_add(horizontal),
            size.0,
            area.0,
        ),
        (
            "vertical",
            corner.1.saturating_add(vertical),
            size.1,
            area.1,
        ),
    ] {
        let end = start.saturating_add(length);
        if start < -ROUNDING || end > limit.saturating_add(ROUNDING) {
            inside = false;
            issues.push(issue(
                "layout_overflow",
                format!("{path}.placement.{name}"),
                format!(
                    "the box runs from {:.3} to {:.3} mm and leaves {area_name}, which is {:.3} mm. Change the position or the size",
                    hwp_to_mm(start),
                    hwp_to_mm(end),
                    hwp_to_mm(limit)
                ),
            ));
        }
    }
    // Only a box on the paper has an origin that is safe to add up.
    if !inside {
        return None;
    }
    let origin = (corner.0 + horizontal, corner.1 + vertical);
    let base = match location.place {
        Place::HeaderFooter { ctrl_id, .. } if ctrl_id == *b"head" => {
            (page.body_left(), page.margin_top.0)
        }
        Place::HeaderFooter { .. } => (
            page.body_left(),
            paper_height - page.margin_bottom.0 - page.margin_footer.0,
        ),
        Place::Body | Place::Cell(..) => corner,
    };
    Some(FloatingBox {
        offset: (origin.0 - base.0, origin.1 - base.1),
        origin,
        size,
    })
}

/// The placement a floating visual's picture is stored with. `None` is an inline visual.
///
/// Alignment is already part of the offset, so the output always uses the top left form.
/// `flow_with_text` is the opposite of `allow_overlap`: the two pairs the measured HWP5 and HWPX
/// files share. Hangul can store both flags set, which compose never writes.
pub(super) fn stored(visual: &VisualSpec) -> Option<hwp_model::GsoPlacement> {
    let VisualPlacement::Floating(floating) = visual.placement else {
        return None;
    };
    let (vert_rel_to, horz_rel_to) = match floating.anchor {
        PlacementAnchor::Paper => (0, 0),
        PlacementAnchor::Page => (1, 1),
        PlacementAnchor::Column => (2, 2),
        PlacementAnchor::Paragraph => (2, 3),
    };
    // Validation keeps the margin within 0..=100 mm, which is 28346 units.
    let margin = document_spec::mm_to_hwp(floating.outer_margin_mm) as u16;
    Some(hwp_model::GsoPlacement {
        vert_rel_to,
        horz_rel_to,
        text_wrap: match floating.wrap {
            PlacementWrap::BehindText => hwp_model::TextWrap::BehindText,
            PlacementWrap::InFrontOfText => hwp_model::TextWrap::InFrontOfText,
            PlacementWrap::Square => hwp_model::TextWrap::Square,
            PlacementWrap::TopAndBottom => hwp_model::TextWrap::TopAndBottom,
        },
        picture_settings: Some(hwp_model::control::PicturePositionSettings {
            affect_line_spacing: false,
            flow_with_text: !floating.allow_overlap,
            allow_overlap: floating.allow_overlap,
            hold_anchor: false,
            out_margins: [margin; 4],
        }),
        ..Default::default()
    })
}

/// Whether two visuals are on one page for certain, whatever the layout does, given the odd and
/// even pages each is on.
///
/// Body visuals are when they share the anchor paragraph: the pages of different paragraphs are
/// known after layout only. A header or footer meets one with a page in common, and a body visual
/// only when it is on odd and even pages alike.
fn share_a_page(
    (this, this_pages): (ResolvedLocation, [bool; 2]),
    (other, other_pages): (ResolvedLocation, [bool; 2]),
) -> bool {
    let story = |location: ResolvedLocation| matches!(location.place, Place::HeaderFooter { .. });
    this.section == other.section
        && match (story(this), story(other)) {
            (true, true) => (0..2).any(|parity| this_pages[parity] && other_pages[parity]),
            (true, false) => this_pages == [true; 2],
            (false, true) => other_pages == [true; 2],
            (false, false) => this.paragraph == other.paragraph,
        }
}

/// The odd and even pages each visual's header or footer is shown on: the default one leaves the
/// pages that have their own to that one. Body visuals count as on both.
fn shown_pages(
    document: &hwp_model::Document,
    placed: &[(usize, &VisualSpec, ResolvedLocation, FloatingBox)],
) -> Vec<[bool; 2]> {
    let mut own = std::collections::BTreeMap::new();
    placed
        .iter()
        .map(|(_, _, location, _)| match location.place {
            Place::HeaderFooter { ctrl_id, pages, .. } => match pages {
                HeaderFooterPages::Odd => [true, false],
                HeaderFooterPages::Even => [false, true],
                HeaderFooterPages::Default => {
                    *own.entry((location.section, ctrl_id)).or_insert_with(|| {
                        [HeaderFooterPages::Odd, HeaderFooterPages::Even].map(|pages| {
                            document.sections[location.section]
                                .paragraphs
                                .iter()
                                .flat_map(|paragraph| &paragraph.controls)
                                .all(|control| header_footer(control, ctrl_id, pages).is_none())
                        })
                    })
                }
            },
            _ => [true; 2],
        })
        .collect()
}

/// Overlap on a shared page needs the consent of both visuals. A visual reports its first conflict
/// only, so the report stays linear in the number of visuals.
pub(super) fn validate_overlap(
    document: &hwp_model::Document,
    placed: &[(usize, &VisualSpec, ResolvedLocation, FloatingBox)],
    issues: &mut Vec<SpecIssue>,
) {
    let floating = |visual: &VisualSpec| match visual.placement {
        VisualPlacement::Floating(floating) => Some(floating),
        VisualPlacement::Inline => None,
    };
    let by_paragraph = |f: &FloatingPlacement| f.anchor == PlacementAnchor::Paragraph;
    // Hangul paints the body's behind-text pictures, then the header's, then the footer's, so
    // `z_order` decides only within one of them.
    let story = |location: &ResolvedLocation| match location.place {
        Place::HeaderFooter { ctrl_id, .. } => Some(ctrl_id),
        _ => None,
    };
    let pages = shown_pages(document, placed);
    for (position, (index, visual, location, area)) in placed.iter().enumerate() {
        for (at, (_, earlier, earlier_location, earlier_area)) in
            placed[..position].iter().enumerate()
        {
            let (Some(this), Some(other)) = (floating(visual), floating(earlier)) else {
                continue;
            };
            if !share_a_page((*location, pages[position]), (*earlier_location, pages[at]))
                || by_paragraph(&this) != by_paragraph(&other)
                || !area.overlaps(earlier_area)
            {
                continue;
            }
            if !(this.allow_overlap && other.allow_overlap) {
                issues.push(issue(
                    "visual_overlap",
                    format!("$.visuals[{index}].placement"),
                    format!(
                        "the box overlaps visual {:?}. Move one of them, or set allow_overlap on both",
                        earlier.id
                    ),
                ));
                break;
            } else if story(location) == story(earlier_location)
                && this.wrap == other.wrap
                && this.z_order == other.z_order
            {
                issues.push(issue(
                    "ambiguous_z_order",
                    format!("$.visuals[{index}].placement.z_order"),
                    format!(
                        "visual {:?} overlaps this one and has the same z_order. Give them different numbers",
                        earlier.id
                    ),
                ));
                break;
            }
        }
    }
}

/// A floating visual needs a paragraph whose place `ahwp render` and the report blocks keep.
///
/// - The renderer stops placing pictures from their anchor at a column break, for the rest of the
///   section (`admits_body_anchor`).
/// - A section strip replaces its heading and leaves out one that holds a picture.
/// - A table of contents drops the empty paragraph that holds the definitions of the document. With
///   a picture in it the paragraph stays, and the body starts one line lower.
/// - A visual placed from the paper or the page shares its paragraph with visuals of that kind
///   only. The renderer lays it out as a text line when a table, a picture in the text or an object
///   anchored to the paragraph follows it (`mixed_after_b20`), and whether it overlaps an object
///   anchored to the paragraph is known after layout only.
pub(super) fn validate_anchor_paragraphs(
    anchored: &[(usize, &VisualSpec, (usize, usize))],
    document: &hwp_model::Document,
    report_blocks: &super::ReportBlocksSpec,
    in_columned_entry: &dyn Fn(usize) -> bool,
    issues: &mut Vec<SpecIssue>,
) {
    let anchor = |visual: &VisualSpec| match visual.placement {
        VisualPlacement::Floating(floating) => Some(floating.anchor),
        _ => None,
    };
    let from_page =
        |visual: &VisualSpec| anchor(visual).is_some_and(|a| a != PlacementAnchor::Paragraph);
    let shared: BTreeSet<_> = anchored
        .iter()
        .filter(|(_, visual, _)| !from_page(visual))
        .map(|(_, _, paragraph)| *paragraph)
        .collect();
    for (index, visual, at) in anchored {
        if anchor(visual).is_none() {
            continue;
        }
        let paragraphs = &document.sections[at.0].paragraphs;
        let paragraph = &paragraphs[at.1];
        let (path, message) = if paragraphs[..=at.1]
            .iter()
            .any(|p| p.header.break_type & 0x08 != 0)
        {
            (
                "placement",
                // No paragraph of an entry with several columns takes a floating visual, so
                // another paragraph or a page break would not help there.
                if in_columned_entry(at.0) {
                    "a floating visual cannot stand in a section with several columns. Use an \
                     inline visual within the column width, or move it to a single-column section"
                } else {
                    "a floating visual cannot stand at or after a column break in its section. \
                     Name a paragraph before the break, or use a page break"
                },
            )
        } else if report_blocks.toc && *at == (0, 0) {
            (
                "placement",
                "report_blocks.toc reserves the empty paragraph 0 of section 0, so a floating visual \
                 cannot be anchored to it while the option is on. Name the first paragraph with text, or turn toc off",
            )
        } else if report_blocks.section_strips
            && hwp_convert::report_blocks::section_strip_heading(document, paragraph).is_some()
        {
            (
                "placement",
                "a floating visual cannot be anchored to a heading that report_blocks.section_strips \
                 replaces. Name another paragraph, or turn section_strips off",
            )
        } else if from_page(visual) && (shared.contains(at) || holds_object(paragraph)) {
            (
                "placement.anchor",
                if in_columned_entry(at.0) {
                    "a paper or page anchor needs a paragraph without a table, an inline object or \
                     a visual anchored to the paragraph. No other paragraph of an entry with \
                     several columns takes it, so move the visual to a separate sections[] entry \
                     with one column"
                } else {
                    "a paper or page anchor needs a paragraph without a table, an inline object or \
                     a visual anchored to the paragraph. Name another paragraph for one of them"
                },
            )
        } else {
            continue;
        };
        issues.push(issue(
            "unsupported_placement",
            format!("$.visuals[{index}].{path}"),
            message,
        ));
    }
}

/// Whether a table, picture, shape or equation stands in the paragraph.
fn holds_object(paragraph: &hwp_model::Paragraph) -> bool {
    paragraph.chars.iter().any(|char| {
        matches!(
            char,
            hwp_model::HwpChar::ExtCtrl {
                code: hwp_model::ctrl_char::OBJECT,
                ..
            }
        )
    })
}
