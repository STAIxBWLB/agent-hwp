//! Tab stops — the semantic model (`DocHeader::tab_stops`) is the source of truth for a
//! paragraph's explicit tab stops, since both the hwp5 and hwpx readers populate it. The raw
//! `TAB_DEF` bytes (`DocHeader::tab_defs`, hwp5-only) are a fallback, used only when the semantic
//! definition for the same `tab_def_id` is empty — the case where an hwp5 document's semantic
//! parse (`hwp5::doc_info::parse_tab_def`) failed but the raw record still carries the data. Each
//! stop carries its kind and leader (fill) code alongside its position.
//!
//! A definition's automatic left tab (`autoTabLeft`) adds a stop where a hanging-indent
//! paragraph's body starts. Inside #898's measured scope - the first line of a body or table-cell
//! paragraph that is justified or left-aligned, has no right margin and carries no list marker -
//! a LEFT stop is measured from the column edge; every other line and stop kind keeps the line
//! start. The automatic stop belongs to that measured first line only, so any other line never
//! lands on it and falls back to the default grid, as every line did before #898 added it.
//!
//! "Measured" is carried as `Option<f32>` (`None` = the line's own start), never as a zero
//! distance: a measured first line can start exactly on the column edge, and its stop still
//! applies there.

use hwp_model::{Document, ParaShape, Paragraph};

/// One tab stop: position in points, tab kind, leader (fill) code, and whether the tab
/// definition's `autoTabLeft` synthesized it.
///
/// `pos_pt` is a position from the column's left edge, which is where a tab definition stores it.
/// `next_tab_at_inset` shifts a left stop to the line's own coordinates; the stop it returns is
/// the definition's, unshifted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabStop {
    /// Tab position in points, from the column's left edge.
    pub pos_pt: f32,
    /// Tab kind: 0 left, 1 right, 2 center, 3 decimal.
    pub kind: u8,
    /// Leader/fill line-type code (border-line-style family). 0 means no leader.
    pub fill: u8,
    /// Set on the stop `autoTabLeft` synthesizes. That stop is not declared, so it exists only
    /// where the definition's automatic tabs apply - the line that measures from the column edge.
    pub auto: bool,
}

/// A paragraph's explicit tab stops (pt, ascending), plus the definition's automatic left stop
/// when it has one. Empty means "use the default interval".
pub fn tab_stops(doc: &Document, para: &Paragraph) -> Vec<TabStop> {
    let shape = doc.header.para_shapes.get(para.para_shape.0 as usize);
    let pid = shape.map_or(0, |p| p.tab_def_id);
    let def = doc.header.tab_stops.get(pid as usize);
    let mut stops: Vec<TabStop> = match def {
        Some(def) if !def.items.is_empty() => def
            .items
            .iter()
            .filter(|item| item.pos > 0)
            .map(|item| TabStop {
                pos_pt: item.pos as f32 / 100.0,
                kind: item.kind,
                fill: item.fill,
                auto: false,
            })
            .collect(),
        // Semantic definition missing or empty: fall back to the raw hwp5 bytes for the same
        // tab_def_id (covers an hwp5 document whose semantic parse produced an empty TabDef while
        // tab_defs still carries the original bytes).
        _ => match doc.header.tab_defs.get(pid as usize) {
            Some(entry) => parse_tab_stops(&entry.data),
            None => Vec::new(),
        },
    };
    let attr = tab_attr(doc, para);
    if let Some(shape) = shape
        && let Some(stop) = auto_left_stop(shape, attr)
    {
        // Pushed last so the stable sort keeps a declared stop at the same position first.
        stops.push(stop);
    }
    stops.sort_by(|a, b| {
        a.pos_pt
            .partial_cmp(&b.pos_pt)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    stops
}

/// A paragraph's raw `TAB_DEF` attribute word: the semantic definition's, or — when that
/// definition is missing — the hwp5-only raw record's.
fn tab_attr(doc: &Document, para: &Paragraph) -> u32 {
    let pid = doc
        .header
        .para_shapes
        .get(para.para_shape.0 as usize)
        .map_or(0, |p| p.tab_def_id);
    match doc.header.tab_stops.get(pid as usize) {
        Some(def) => def.attr,
        None => doc
            .header
            .tab_defs
            .get(pid as usize)
            .map_or(0, |entry| parse_tab_attr(&entry.data)),
    }
}

/// Whether a tab landing in this paragraph measures its stop from the column's left edge (#898),
/// or keeps the line-start origin.
///
/// The measured case has five terms, and each lives where it can be decided: this function
/// holds the paragraph's (`justified or left-aligned`, `no right margin`, `no list marker`), the
/// caller holds "first line of the paragraph", and `next_tab_at_inset` holds "a left stop".
///
/// Base behaviour, unmeasured by #898 and therefore unchanged: a tab on the second and later
/// lines of a wrapped paragraph, a centred or right-aligned paragraph, the default tab grid with
/// no explicit stop (where an automatic right tab lands too — this crate has no `autoTabRight`
/// handling), a right, centre or decimal stop, any stop in a paragraph with a right margin, and
/// any stop in a paragraph that carries a list marker (outline, number or bullet).
///
/// The marker is the fourth term rather than a detail of the first line: the renderer paints it
/// left of that line and shifts the line by its advance, which reaches the measured inset inside
/// the line's indent, while the cached line records its advance from the line start. Hangul's tab
/// position beside a marker is unmeasured, so a marker paragraph keeps the line-start origin in
/// every path, render and synthesis alike. An unmeasured line places its stop from its own start
/// in both renderers: the cached path already begins there, and `place_wrapped` frames the stop at
/// `line_left`, which carries a first-line indent or a marker's advance.
///
/// ponytail: the rest of #898's "Not measured yet" list is the upgrade path — a tab on the
/// second and later lines of a wrapped paragraph, a stop reached from a centred or right-aligned
/// paragraph, the default grid, the automatic right tab, a stop with a right margin, and a stop
/// beside a list marker. Each needs its own Hangul measurement before it can join this rule;
/// until then this function returns `false` for it and the tab keeps the line-start origin.
pub(crate) fn column_edge_paragraph(shape: &ParaShape, align: u8) -> bool {
    (align == 0 || align == 1) && shape.margin_right == 0 && shape.head_type() == 0
}

/// The automatic left tab (`autoTabLeft`, `TAB_DEF` attr bit0) of a hanging-indent paragraph:
/// Hangul puts a left stop where the paragraph's body starts, `margin_left - indent` from the
/// column edge, and a tab there lands on that start (#898, probe P03).
///
/// The stop is not declared by the definition, so it is marked `auto`: it exists only where that
/// automatic tab applies, the line measured from the column edge.
fn auto_left_stop(shape: &ParaShape, tab_attr: u32) -> Option<TabStop> {
    // Only a hanging indent moves the body right of the left margin.
    if tab_attr & 0x1 == 0 || shape.indent >= 0 {
        return None;
    }
    // Both fields are stored at twice HWPUNIT, so one point is 200.
    let pos_pt = (shape.margin_left - shape.indent) as f32 / 200.0;
    (pos_pt > 0.0).then_some(TabStop {
        pos_pt,
        kind: 0,
        fill: 0,
        auto: true,
    })
}

/// The raw `TAB_DEF` attribute word, used only when the semantic definition is missing.
fn parse_tab_attr(raw: &[u8]) -> u32 {
    match raw.get(..4) {
        Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => 0,
    }
}

/// The TAB_DEF header contains u32 attributes, a u16 count and a reserved word.
/// Each item has an i32 position in half-HWPUNIT, u8 kind, u8 fill and a reserved word.
/// Used only as the hwp5-origin fallback when the semantic parse produced an empty definition.
fn parse_tab_stops(raw: &[u8]) -> Vec<TabStop> {
    if raw.len() < 8 {
        return Vec::new();
    }
    let count = usize::from(u16::from_le_bytes([raw[4], raw[5]]));
    let mut out = Vec::with_capacity(count.min(64));
    for i in 0..count {
        let base = 8 + i * 8;
        if base + 4 > raw.len() {
            break;
        }
        let pos = i32::from_le_bytes([raw[base], raw[base + 1], raw[base + 2], raw[base + 3]]) / 2;
        if pos <= 0 {
            continue;
        }
        // The type/fill bytes are bounds-checked separately from the position; a truncated
        // entry that has a valid position but no room for them just falls back to 0/0.
        let (kind, fill) = if base + 6 <= raw.len() {
            (raw[base + 4], raw[base + 5])
        } else {
            (0, 0)
        };
        out.push(TabStop {
            pos_pt: pos as f32 / 100.0,
            kind,
            fill,
            auto: false,
        });
    }
    out
}

/// Current position `rel` (pt, relative to line start) -> next tab position, plus the stop
/// landed on when it was an explicit one (`None` when the default grid interval was used).
///
/// Explicit stops win: the nearest stop strictly greater than `rel` (with the existing epsilon)
/// is selected, so a tab landing exactly on a stop advances past it rather than standing still.
///
/// `inset` names the line's origin, and being measured is not the same as sitting away from the
/// column edge: `Some(distance)` is the measured first line, starting `distance` pt from the
/// column's left edge (the paragraph's left margin plus that line's indent), and `None` is any
/// other line, which starts on its own origin. A measured line can start exactly on the edge, so
/// the distance is never a stand-in for the flag. Each stop is measured from its own origin: a
/// left stop from the column edge (#898), so this function shifts it to the line's own
/// coordinates; a right, centre or decimal stop from the line start, which is its origin before
/// #898. The default grid stays on the line start too, its origin before #898.
///
/// A stop marked `auto` is skipped when `inset` is `None`: the definition's automatic left tab
/// applies only to the measured first line (#898), so every other line falls through to the
/// default grid, which is where it landed before #898 synthesized the stop at all.
pub(crate) fn next_tab_at_inset(
    tabs: &[TabStop],
    rel: f32,
    inset: Option<f32>,
    default_interval: f32,
) -> (f32, Option<TabStop>) {
    let mut nearest: Option<(f32, &TabStop)> = None;
    for stop in tabs {
        if stop.auto && inset.is_none() {
            continue;
        }
        let position = if stop.kind == 0 {
            stop.pos_pt - inset.unwrap_or(0.0)
        } else {
            stop.pos_pt
        };
        if position <= rel + 0.01 {
            continue;
        }
        // Strictly nearer only, so stops recorded at one position keep the declared one first:
        // `tab_stops` stable-sorts by position and appends the synthesized `auto` stop last.
        match nearest {
            Some((nearest_position, _)) if nearest_position <= position => {}
            _ => nearest = Some((position, stop)),
        }
    }
    match nearest {
        Some((position, &stop)) => (position, Some(stop)),
        None => (
            (rel / default_interval).floor() * default_interval + default_interval,
            None,
        ),
    }
}

/// `next_tab_at_inset` for a line that starts on its own origin, unmeasured by #898.
pub fn next_tab_at(tabs: &[TabStop], rel: f32, default_interval: f32) -> (f32, Option<TabStop>) {
    next_tab_at_inset(tabs, rel, None, default_interval)
}

/// Current position `rel` (pt, relative to line start) -> next tab position. Explicit stops win,
/// falling back to the default grid interval.
pub fn next_tab(tabs: &[TabStop], rel: f32, default_interval: f32) -> f32 {
    next_tab_at(tabs, rel, default_interval).0
}

/// The x (relative to the same origin as `stop_pt`) at which a tab-following segment must
/// start so it lands on `stop_pt` according to `kind`.
///
/// - kind 0 (left): the segment starts at the stop, unchanged from before kind-aware placement.
/// - kind 1 (right): the segment ends at the stop.
/// - kind 2 (center): the segment is centered on the stop.
/// - kind 3 (decimal): `decimal_offset` (the width up to the first decimal separator) lands on
///   the stop; with no separator (`None`) this behaves like a right tab.
/// - any other kind: treated as left rather than dropping the tab.
pub fn tab_segment_offset(
    kind: u8,
    stop_pt: f32,
    segment_width: f32,
    decimal_offset: Option<f32>,
) -> f32 {
    match kind {
        1 => stop_pt - segment_width,
        2 => stop_pt - segment_width / 2.0,
        3 => stop_pt - decimal_offset.unwrap_or(segment_width),
        _ => stop_pt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// attr(4) + count=2, two tabs (100pt left, 200pt center).
    #[test]
    fn 탭_파싱() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&0u32.to_le_bytes()); // attr
        raw.extend_from_slice(&2u16.to_le_bytes()); // count
        raw.extend_from_slice(&0u16.to_le_bytes()); // reserved
        for (pos, ty) in [(20000i32, 0u8), (40000, 2)] {
            raw.extend_from_slice(&pos.to_le_bytes());
            raw.push(ty);
            raw.push(0); // fill
            raw.extend_from_slice(&0u16.to_le_bytes()); // reserved
        }
        let stops = parse_tab_stops(&raw);
        assert_eq!(
            stops,
            vec![
                TabStop {
                    pos_pt: 100.0,
                    kind: 0,
                    fill: 0,
                    auto: false,
                },
                TabStop {
                    pos_pt: 200.0,
                    kind: 2,
                    fill: 0,
                    auto: false,
                },
            ]
        ); // HWPUNIT/100 = pt
    }

    #[test]
    fn 빈_정의는_빈_스톱() {
        assert!(parse_tab_stops(&[]).is_empty());
        assert!(parse_tab_stops(&0u32.to_le_bytes()).is_empty()); // fewer than 8 bytes
    }

    #[test]
    fn next_tab_명시_우선_기본_폴백() {
        let tabs = [
            TabStop {
                pos_pt: 100.0,
                kind: 0,
                fill: 0,
                auto: false,
            },
            TabStop {
                pos_pt: 200.0,
                kind: 0,
                fill: 0,
                auto: false,
            },
        ];
        assert_eq!(next_tab(&tabs, 50.0, 40.0), 100.0); // next explicit stop
        assert_eq!(next_tab(&tabs, 150.0, 40.0), 200.0);
        // Past the last stop -> default interval.
        assert_eq!(next_tab(&tabs, 250.0, 40.0), 280.0); // floor(250/40)*40+40
        // No explicit stops -> default interval throughout.
        assert_eq!(next_tab(&[], 10.0, 40.0), 40.0);
    }

    /// Only a left stop is measured from the column edge (#898); a right, centre or decimal stop
    /// keeps its position from the line start, its origin before that issue.
    #[test]
    fn non_left_stop_keeps_the_line_start_origin() {
        let left = TabStop {
            pos_pt: 300.0,
            kind: 0,
            fill: 0,
            auto: false,
        };
        let center = TabStop {
            pos_pt: 120.0,
            kind: 2,
            fill: 0,
            auto: false,
        };
        // A 60 pt inset measures the left stop from the column edge: 240 pt from the line start.
        assert_eq!(next_tab_at_inset(&[left], 10.0, Some(60.0), 40.0).0, 240.0);
        // The centre stop keeps its 120 pt position from the line start.
        let (position, stop) = next_tab_at_inset(&[center, left], 10.0, Some(60.0), 40.0);
        assert_eq!(position, 120.0);
        assert_eq!(stop, Some(center));
    }

    /// The inset moves only a left stop's origin, so a non-left stop keeps its own position even
    /// when that position is at or before the inset: the nearest stop past `rel` wins, not the
    /// first one left over after subtracting the inset from every kind.
    #[test]
    fn edge_inset_does_not_hide_a_non_left_stop() {
        let right = TabStop {
            pos_pt: 50.0,
            kind: 1,
            fill: 0,
            auto: false,
        };
        let left = TabStop {
            pos_pt: 300.0,
            kind: 0,
            fill: 0,
            auto: false,
        };
        // right@50 sits before the 60 pt inset but 50 pt into the line, so it is the nearer stop
        // and the one the line start origin gives, ahead of the left stop 240 pt from the start.
        assert_eq!(
            next_tab_at_inset(&[right, left], 0.0, Some(60.0), 40.0),
            (50.0, Some(right))
        );
    }

    /// The stop `autoTabLeft` synthesizes belongs to the line measured from the column edge
    /// (#898); a line keeping the line start skips it and lands on the default grid, its origin
    /// before the stop was synthesized.
    #[test]
    fn automatic_left_stop_is_skipped_on_a_line_start_origin() {
        let auto = TabStop {
            pos_pt: 160.0,
            kind: 0,
            fill: 0,
            auto: true,
        };
        // The measured first line, 80 pt past the edge: the stop sits 80 pt from its start.
        let (position, stop) = next_tab_at_inset(&[auto], 10.0, Some(80.0), 40.0);
        assert_eq!(position, 80.0);
        assert_eq!(stop, Some(auto));
        // Any other line: the grid, as if the stop did not exist.
        assert_eq!(next_tab_at_inset(&[auto], 10.0, None, 40.0), (40.0, None));
        assert_eq!(next_tab(&[auto], 10.0, 40.0), 40.0);
    }

    /// A measured line can start exactly on the column edge: a hanging paragraph with no left
    /// margin gives `margin_left - indent` = 60 pt as the automatic stop, and an inset of zero on
    /// its first line. Measured-ness is not the distance, so the stop still applies and the tab
    /// lands on it rather than on the 40 pt grid.
    #[test]
    fn automatic_left_stop_lands_on_a_measured_line_with_zero_inset() {
        let auto = TabStop {
            pos_pt: 60.0,
            kind: 0,
            fill: 0,
            auto: true,
        };
        assert_eq!(
            next_tab_at_inset(&[auto], 0.0, Some(0.0), 40.0),
            (60.0, Some(auto))
        );
    }

    /// An HWPX-origin document (semantic tab_stops populated, tab_defs never touched) yields
    /// its stops, kind and fill straight from the semantic model.
    #[test]
    fn hwpx_origin_tab_stops_are_read_from_the_semantic_model() {
        let mut doc = Document::default();
        doc.header.para_shapes.push(hwp_model::ParaShape::default());
        doc.header.tab_stops.push(hwp_model::TabDef {
            attr: 0,
            items: vec![
                hwp_model::TabItem {
                    pos: 10000,
                    kind: 1,
                    fill: 2,
                },
                hwp_model::TabItem {
                    pos: 20000,
                    kind: 0,
                    fill: 0,
                },
            ],
        });
        // tab_defs (hwp5-only raw) stays empty - the hwpx reader never populates it.
        let para = Paragraph::default();

        assert_eq!(
            tab_stops(&doc, &para),
            vec![
                TabStop {
                    pos_pt: 100.0,
                    kind: 1,
                    fill: 2,
                    auto: false,
                },
                TabStop {
                    pos_pt: 200.0,
                    kind: 0,
                    fill: 0,
                    auto: false,
                },
            ]
        );
    }

    /// An hwp5-origin document whose semantic parse failed (empty TabDef pushed to keep
    /// tab_stops/tab_defs aligned) still yields its stops from the raw tab_defs bytes. Also
    /// pins the DoS bound (T-1-06): a declared count wildly exceeding the actual data yields
    /// only the entries the bytes actually contain, never panicking or over-allocating.
    #[test]
    fn hwp5_origin_falls_back_to_raw_tab_defs_when_semantic_is_empty() {
        let mut doc = Document::default();
        doc.header.para_shapes.push(hwp_model::ParaShape::default());
        doc.header.tab_stops.push(hwp_model::TabDef::default());

        let mut raw = Vec::new();
        raw.extend_from_slice(&0u32.to_le_bytes()); // attr
        raw.extend_from_slice(&u16::MAX.to_le_bytes()); // count far exceeds the real data
        raw.extend_from_slice(&0u16.to_le_bytes()); // reserved
        for (pos, kind, fill) in [(10000i32, 0u8, 0u8), (30000, 1, 3)] {
            raw.extend_from_slice(&pos.to_le_bytes());
            raw.push(kind);
            raw.push(fill);
            raw.extend_from_slice(&0u16.to_le_bytes());
        }
        doc.header.tab_defs.push(hwp_model::RawEntry {
            data: raw,
            children: Vec::new(),
        });
        let para = Paragraph::default();

        assert_eq!(
            tab_stops(&doc, &para),
            vec![
                TabStop {
                    pos_pt: 50.0,
                    kind: 0,
                    fill: 0,
                    auto: false,
                },
                TabStop {
                    pos_pt: 150.0,
                    kind: 1,
                    fill: 3,
                    auto: false,
                },
            ]
        );
    }

    /// Landing exactly on a stop does not select it - the next stop strictly greater wins,
    /// falling back to the next stop or the default grid.
    #[test]
    fn tab_stop_exactly_at_current_x_is_not_selected() {
        let stops = [
            TabStop {
                pos_pt: 100.0,
                kind: 0,
                fill: 0,
                auto: false,
            },
            TabStop {
                pos_pt: 150.0,
                kind: 1,
                fill: 2,
                auto: false,
            },
        ];
        let (position, stop) = next_tab_at(&stops, 100.0, 40.0);
        assert_eq!(position, 150.0);
        assert_eq!(
            stop,
            Some(TabStop {
                pos_pt: 150.0,
                kind: 1,
                fill: 2,
                auto: false,
            })
        );

        // With no further stop past it, falls through to the default grid.
        let (position, stop) = next_tab_at(&stops[..1], 100.0, 40.0);
        assert_eq!(position, 120.0); // floor(100/40)*40+40
        assert!(stop.is_none());
    }

    /// A paragraph whose tab_def_id names no definition (in either tab_stops or tab_defs)
    /// returns no explicit stops, so every tab falls back to the default grid.
    #[test]
    fn empty_tab_definition_uses_the_default_interval() {
        let mut doc = Document::default();
        doc.header.para_shapes.push(hwp_model::ParaShape {
            tab_def_id: 5, // no definition at index 5 in either table
            ..Default::default()
        });
        let para = Paragraph::default();

        let stops = tab_stops(&doc, &para);
        assert!(stops.is_empty());

        let (position, stop) = next_tab_at(&stops, 10.0, 40.0);
        assert_eq!(position, 40.0);
        assert!(stop.is_none());
    }

    /// Two stops declared at the same position keep document order (stable sort, not
    /// sort_unstable), and the one landed on is the first-declared.
    #[test]
    fn equal_position_tab_stops_keep_document_order() {
        let mut doc = Document::default();
        doc.header.para_shapes.push(hwp_model::ParaShape::default());
        doc.header.tab_stops.push(hwp_model::TabDef {
            attr: 0,
            items: vec![
                hwp_model::TabItem {
                    pos: 10000,
                    kind: 0,
                    fill: 0,
                },
                hwp_model::TabItem {
                    pos: 10000,
                    kind: 2,
                    fill: 2,
                },
            ],
        });
        let para = Paragraph::default();

        let stops = tab_stops(&doc, &para);
        assert_eq!(
            stops,
            vec![
                TabStop {
                    pos_pt: 100.0,
                    kind: 0,
                    fill: 0,
                    auto: false,
                },
                TabStop {
                    pos_pt: 100.0,
                    kind: 2,
                    fill: 2,
                    auto: false,
                },
            ]
        );

        // Landing before the shared position selects the first-declared stop.
        let (position, stop) = next_tab_at(&stops, 50.0, 40.0);
        assert_eq!(position, 100.0);
        assert_eq!(
            stop,
            Some(TabStop {
                pos_pt: 100.0,
                kind: 0,
                fill: 0,
                auto: false,
            })
        );
    }
}
