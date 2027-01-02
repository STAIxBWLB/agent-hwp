//! Cache synthesis and temporary table-cell geometry must share stable flow contracts.

#[path = "../../hwp-cli/tests/common/fixture_skip.rs"]
mod fixture_skip;

use hwp_model::{
    BorderFill, BorderFillId, Cell, Control, Document, GsoPlacement, HwpUnit, Paragraph, Table,
};
use hwp_render::display::{DisplayList, Item};
use hwp_render::{FontStore, RenderIssueAccumulator};

fn paragraph(doc: &Document) -> Paragraph {
    let mut para = doc.sections[0].paragraphs[0].clone();
    para.controls.clear();
    para.line_segs.clear();
    para
}

fn add_fill(doc: &mut Document, color: u32) -> BorderFillId {
    doc.header.border_fills.push(BorderFill {
        bg_color: Some(color),
        ..Default::default()
    });
    BorderFillId(doc.header.border_fills.len() as u16)
}

fn table(paragraphs: Vec<Paragraph>, fill: BorderFillId, height: i32) -> Table {
    Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: Some(GsoPlacement {
            treat_as_char: false,
            vert_rel_to: 2,
            horz_rel_to: 3,
            ..Default::default()
        }),
        attr: 1,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [100; 4],
        row_cell_counts: vec![1],
        border_fill: fill,
        table_tail: Vec::new(),
        cells: vec![Cell {
            origin: Default::default(),
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: HwpUnit(20000),
            height: HwpUnit(height),
            margins: [100; 4],
            border_fill: fill,
            header_tail: Vec::new(),
            paragraphs,
        }],
        caption: None,
        extras: Vec::new(),
    }
}

fn synthesize(doc: &mut Document) {
    // No host font is needed: the assertions concern caches and row geometry,
    // and every source paragraph still has one line when no font resolves.
    let mut store = FontStore::new_isolated();
    let mut issues = RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(doc, &mut store, &mut issues);
}

fn layout(doc: &Document) -> DisplayList {
    let mut store = FontStore::new_isolated();
    let mut issues = RenderIssueAccumulator::new();
    hwp_render::layout::layout_document(doc, &mut store, &mut issues)
}

/// The same layout with the host's fonts, for the one assertion that needs a drawn list marker.
/// Every other assertion in this file is geometry-only and stays font-free.
fn layout_with_fonts(doc: &Document) -> DisplayList {
    let mut store = FontStore::new();
    let mut issues = RenderIssueAccumulator::new();
    hwp_render::layout::layout_document(doc, &mut store, &mut issues)
}

fn rectangles(list: &DisplayList, color: u32) -> Vec<(f32, f32, f32, f32)> {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Rect { x, y, w, h, fill } if *fill == color => Some((*x, *y, *w, *h)),
            _ => None,
        })
        .collect()
}

const CACHELESS_FRAGMENT_FILL: u32 = 0x0074_1209;

fn over_height_cacheless_cell() -> Document {
    let mut doc = hwp_convert::from_markdown("Anchor");
    let fill = add_fill(&mut doc, CACHELESS_FRAGMENT_FILL);
    let mut cell_line = paragraph(&doc);
    cell_line.chars = vec![hwp_model::HwpChar::Text('X')];
    let shape = &mut doc.header.para_shapes[cell_line.para_shape.0 as usize];
    shape.spacing_top = 600;
    shape.spacing_bottom = 300;
    let mut floating = table(vec![cell_line; 65], fill, 2100);
    floating.attr = 2; // CELL page breaks.
    let host = &mut doc.sections[0].paragraphs[0];
    host.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"tbl ",
        payload: vec![0; 12],
        ctrl_index: Some(host.controls.len() as u32),
    });
    host.controls.push(Control::Table(floating));
    doc
}

#[test]
fn cacheless_single_cell_row_splits_at_rendered_line_boundaries() {
    let doc = over_height_cacheless_cell();
    let mut store = FontStore::new_isolated();
    let mut issues = RenderIssueAccumulator::new();
    let display = hwp_render::layout::layout_document(&doc, &mut store, &mut issues);
    let fragment_pages = display
        .pages
        .iter()
        .enumerate()
        .filter(|(_, page)| {
            page.items.iter().any(|item| {
                matches!(
                    item,
                    Item::Rect {
                        fill: CACHELESS_FRAGMENT_FILL,
                        ..
                    }
                )
            })
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    assert!(
        fragment_pages.len() > 1,
        "the over-height cacheless cell must draw a fragment on more than one page: {fragment_pages:?}"
    );
    assert!(issues.finish().issues.iter().all(|issue| !matches!(
        issue.code,
        hwp_render::RenderIssueCode::TableCellFragmentationIncomplete
            | hwp_render::RenderIssueCode::TableRowTooTallClipped
    )));
}

#[test]
fn cacheless_cell_with_a_list_marker_retains_fragmentation_diagnostics() {
    use hwp_render::RenderIssueCode;

    for head_type in 1..=3 {
        let mut doc = over_height_cacheless_cell();
        let Some(Control::Table(table)) = doc.sections[0].paragraphs[0].controls.last_mut() else {
            panic!("floating CELL table");
        };
        let para = &mut table.cells[0].paragraphs[32];
        let mut shape = doc.header.para_shapes[para.para_shape.0 as usize].clone();
        shape.attr1 = (shape.attr1 & !(3 << 23)) | (head_type << 23);
        para.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
        doc.header.para_shapes.push(shape);

        let mut issues = RenderIssueAccumulator::new();
        let mut fonts = FontStore::new_isolated();
        hwp_render::layout::layout_document(&doc, &mut fonts, &mut issues);
        let report = issues.finish();
        for expected in [
            RenderIssueCode::TableCellFragmentationIncomplete,
            RenderIssueCode::TableRowTooTallClipped,
        ] {
            assert!(
                report.issues.iter().any(|issue| issue.code == expected),
                "head type {head_type} must preserve {expected:?}"
            );
        }
    }
}

#[test]
fn floating_table_in_another_section_does_not_change_inline_caches() {
    let mut source = hwp_convert::from_markdown("Anchor\n\nFollowing paragraph\n");
    let fill = add_fill(&mut source, 0x0012_3456);
    let cell_para = paragraph(&source);
    let mut inline = table(vec![cell_para], fill, 1000);
    inline.placement.as_mut().unwrap().treat_as_char = true;
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(inline));
    let mut extended = source.clone();
    let mut appended = source.sections[0].clone();
    for control in &mut appended.paragraphs[0].controls {
        if let Control::Table(table) = control {
            table.placement.as_mut().unwrap().treat_as_char = false;
        }
    }
    extended.sections.push(appended);

    synthesize(&mut source);
    synthesize(&mut extended);
    for (original, with_other_section) in source.sections[0]
        .paragraphs
        .iter()
        .zip(&extended.sections[0].paragraphs)
    {
        assert_eq!(
            original.line_segs, with_other_section.line_segs,
            "a floating table in another section must not change inline-table advance"
        );
    }
}

#[test]
fn synthesized_and_uncached_cells_follow_the_measured_spacing_rule() {
    let mut source = hwp_convert::from_markdown("Anchor\n");
    let fill_color = 0x0034_5678;
    let fill = add_fill(&mut source, fill_color);
    let mut cell_para = paragraph(&source);
    let shape_id = cell_para.para_shape.0 as usize;
    let shape = &mut source.header.para_shapes[shape_id];
    shape.margin_left = 2000; // 10pt, serialized at twice HWPUNIT.
    shape.margin_right = 4000; // 20pt.
    shape.spacing_top = 1000; // 5pt.
    shape.spacing_bottom = 1400; // 7pt.
    shape.line_spacing_type = 0;
    shape.line_spacing = 160;
    cell_para.line_segs.clear();
    let outer = table(vec![cell_para.clone(), cell_para], fill, 1);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(outer));

    let uncached = rectangles(&layout(&source), fill_color);
    let mut cached = source.clone();
    synthesize(&mut cached);
    let outer = cached.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        outer.cells[0].height.0, 1,
        "cache synthesis must preserve the authored cell minimum for native output"
    );
    let first = &outer.cells[0].paragraphs[0].line_segs[0];
    let second = &outer.cells[0].paragraphs[1].line_segs[0];
    assert_eq!(first.col_start, 1000, "left paragraph margin must survive");
    assert_eq!(
        first.seg_width, 16800,
        "both paragraph margins come off the cell's inner width 19800 (#912)"
    );
    assert_eq!(
        (first.v_pos, second.v_pos),
        (500, 500 + 1600 + 700 + 500),
        "both spaces before and the first space after contribute (#912, #933)"
    );
    assert_eq!(uncached.len(), 1);
    assert!(
        (uncached[0].3 - 45.0).abs() < 0.01,
        "33 pt to the second line, 10 pt of text and 2 pt of cell margins: {uncached:?}"
    );
    let synthesized = rectangles(&layout(&cached), fill_color);
    assert_eq!(synthesized.len(), 1);
    // The last 7 pt space-after contributes to neither height (#933).
    assert!(
        (synthesized[0].3 - uncached[0].3).abs() < 0.01,
        "cached {synthesized:?}, uncached {uncached:?}"
    );
}

/// An empty paragraph inside a wholly cacheless cell list advances the renderer's flow by the
/// one line synthesis writes for it, not by a fixed height of its own (#422): the row the two
/// passes measure must agree, so following cell content does not move once the cache exists.
#[test]
fn cacheless_empty_cell_paragraph_advances_like_its_synthesized_line() {
    let mut source = hwp_convert::from_markdown("Anchor\n");
    let fill_color = 0x0034_5679;
    let fill = add_fill(&mut source, fill_color);
    let mut text = paragraph(&source);
    text.line_segs.clear();
    let mut empty = text.clone();
    empty.chars.clear();
    let cell = table(vec![text.clone(), empty, text], fill, 1);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(cell));

    let uncached = rectangles(&layout(&source), fill_color);
    let mut cached = source.clone();
    synthesize(&mut cached);
    let cell = cached.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Table(table) => Some(&table.cells[0]),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        cell.paragraphs[1].line_segs.len(),
        1,
        "synthesis writes one line for the empty paragraph, so the flow cannot skip it"
    );
    let after_first = cell.paragraphs[0].line_segs[0]
        .v_pos
        .saturating_add(cell.paragraphs[0].line_segs[0].line_height);
    assert!(
        cell.paragraphs[1].line_segs[0].v_pos >= after_first,
        "the empty paragraph's line starts at the previous line's advance, not a fixed height"
    );
    let synthesized = rectangles(&layout(&cached), fill_color);
    assert_eq!(uncached.len(), 1);
    assert_eq!(synthesized.len(), 1);
    assert!(
        uncached[0].3 > 28.0,
        "the empty paragraph adds its own line to the two text lines: {uncached:?}"
    );
    assert!(
        (uncached[0].3 - synthesized[0].3).abs() < 0.01,
        "cacheless and synthesized cell geometry must agree: cacheless {uncached:?}, synthesized {synthesized:?}"
    );
}

/// The empty paragraph's line has to reach the measured row even when nothing follows it: a
/// trailing blank must not collapse the cell back to its single text line (#422 review P2).
#[test]
fn trailing_empty_cell_paragraph_contributes_its_line_to_the_row() {
    let mut source = hwp_convert::from_markdown("Anchor\n");
    let fill_color = 0x0034_567A;
    let fill = add_fill(&mut source, fill_color);
    let mut text = paragraph(&source);
    text.line_segs.clear();
    let mut empty = text.clone();
    empty.chars.clear();
    let cell = table(vec![text, empty], fill, 1);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(cell));

    let uncached = rectangles(&layout(&source), fill_color);
    let mut cached = source.clone();
    synthesize(&mut cached);
    let synthesized = rectangles(&layout(&cached), fill_color);
    assert_eq!(uncached.len(), 1);
    assert_eq!(synthesized.len(), 1);
    // One text line alone is 12.0pt here, so anything above it is the blank's own line.
    assert!(
        uncached[0].3 > 12.0,
        "the trailing empty paragraph keeps the row above the one text line: {uncached:?}"
    );
    assert!(
        synthesized[0].3 > 12.0,
        "a cached trailing blank contributes its line too: {synthesized:?}"
    );
    assert!(
        (uncached[0].3 - synthesized[0].3).abs() < 0.01,
        "cacheless and synthesized rows must agree: cacheless {uncached:?}, synthesized {synthesized:?}"
    );
}

/// A cell holding only an empty paragraph still owns that paragraph's one line: neither pass may
/// collapse the row to its margins and authored minimum (#422 review P2).
#[test]
fn empty_only_cell_paragraph_keeps_its_line_in_the_row() {
    let mut source = hwp_convert::from_markdown("Anchor\n");
    let fill_color = 0x0034_567C;
    let fill = add_fill(&mut source, fill_color);
    let mut empty = paragraph(&source);
    empty.chars.clear();
    let cell = table(vec![empty], fill, 1);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(cell));

    let uncached = rectangles(&layout(&source), fill_color);
    let mut cached = source.clone();
    synthesize(&mut cached);
    let synthesized = rectangles(&layout(&cached), fill_color);
    assert_eq!(uncached.len(), 1);
    assert_eq!(synthesized.len(), 1);
    // 2.0pt is the cell's own margins; the line adds the 10.0pt text line on top of it.
    assert!(
        uncached[0].3 > 2.0,
        "the only paragraph's line keeps the row above the bare margins: {uncached:?}"
    );
    assert!(
        synthesized[0].3 > 2.0,
        "a cached lone blank contributes its line too: {synthesized:?}"
    );
    assert!(
        (uncached[0].3 - synthesized[0].3).abs() < 0.01,
        "cacheless and synthesized rows must agree: cacheless {uncached:?}, synthesized {synthesized:?}"
    );
}

fn glyph_texts(list: &DisplayList) -> Vec<String> {
    list.pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Glyphs { run, .. } => Some(run.text.clone()),
            _ => None,
        })
        .collect()
}

/// An empty paragraph in a numbered, wholly cache-less cell list must not consume a number: the
/// visible items keep `1.` and `2.` instead of skipping to `3.` (#422 review P2).
#[test]
fn empty_cell_paragraph_does_not_consume_a_list_number() {
    let mut source = hwp_convert::from_markdown("Anchor\n");
    let fill_color = 0x0034_567B;
    let fill = add_fill(&mut source, fill_color);
    // The converter's ordering list carries its own numbering definition, so the marker text is
    // the list's own `1.` rather than a guessed shape.
    let numbering = hwp_convert::from_markdown("1. First\n");
    let numbered = numbering.sections[0]
        .paragraphs
        .iter()
        .find(|para| {
            numbering
                .header
                .para_shapes
                .get(para.para_shape.0 as usize)
                .is_some_and(|shape| shape.head_type() == 2)
        })
        .expect("the ordering list has a numbered paragraph")
        .clone();
    let mut text = paragraph(&source);
    text.para_shape = numbered.para_shape;
    text.line_segs.clear();
    if let Some(shape) = numbering
        .header
        .para_shapes
        .get(numbered.para_shape.0 as usize)
    {
        let index = source.header.para_shapes.len();
        source.header.para_shapes.push(shape.clone());
        text.para_shape = hwp_model::ParaShapeId(index as u16);
    }
    for numbering_list in &numbering.header.numberings {
        source.header.numberings.push(numbering_list.clone());
    }
    let mut empty = text.clone();
    empty.chars.clear();
    let cell = table(vec![text.clone(), empty, text], fill, 1);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(cell));

    let texts = glyph_texts(&layout_with_fonts(&source));
    if texts.is_empty() {
        fixture_skip::resource_unavailable(
            "host font for the cell list-marker precondition",
            "install a system font with digit glyphs",
        );
        return;
    }
    assert!(
        texts.iter().any(|text| text == "1."),
        "the first visible item keeps its number: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text == "2."),
        "the empty paragraph must not consume the second number: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text == "3."),
        "no visible item reaches the third number: {texts:?}"
    );
}

#[test]
fn successive_uncached_nested_tables_keep_distinct_measured_heights() {
    let mut doc = hwp_convert::from_markdown("Anchor\n");
    // Isolate address-based height reuse from paragraph spacing (covered above).
    for shape in &mut doc.header.para_shapes {
        shape.spacing_top = 0;
        shape.spacing_bottom = 0;
    }
    let outer_fill = add_fill(&mut doc, 0x0056_789A);
    let short_color = 0x0067_89AB;
    let tall_color = 0x0078_9ABC;
    let short_fill = add_fill(&mut doc, short_color);
    let tall_fill = add_fill(&mut doc, tall_color);
    let leaf_fill = add_fill(&mut doc, 0x0089_ABCD);
    let mut paras = Vec::new();
    for (fill, height) in [(short_fill, 2000), (tall_fill, 7000)] {
        let mut inner_para = paragraph(&doc);
        inner_para
            .controls
            .push(Control::Table(table(Vec::new(), leaf_fill, height)));
        let inner = table(vec![inner_para], fill, 1);
        let mut outer_para = paragraph(&doc);
        outer_para.controls.push(Control::Table(inner));
        paras.push(outer_para);
    }
    let outer = table(paras, outer_fill, 1);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(outer));

    // Each layout measures and then draws both nested trees. The cell-address
    // memo must refer to those original trees throughout both passes.
    for _ in 0..3 {
        let display = layout(&doc);
        let short = rectangles(&display, short_color);
        let tall = rectangles(&display, tall_color);
        assert_eq!(short.len(), 1);
        assert_eq!(tall.len(), 1);
        assert!(
            (short[0].3 - 22.0).abs() < 0.01,
            "short nested table: {short:?}"
        );
        assert!(
            (tall[0].3 - 72.0).abs() < 0.01,
            "tall nested table: {tall:?}"
        );
        assert!(
            tall[0].1 >= short[0].1 + short[0].3,
            "successive nested tables must not overlap: {short:?}, {tall:?}"
        );
    }
}

#[test]
fn saved_cache_keeps_row_height_and_following_row_origin() {
    let mut doc = hwp_convert::from_markdown("Anchor\n");
    let color = 0x0001_2345;
    let fill = add_fill(&mut doc, color);
    let mut para = paragraph(&doc);
    doc.header.para_shapes[para.para_shape.0 as usize].spacing_bottom = 1400;
    para.line_segs = vec![hwp_model::LineSeg {
        text_start: 0,
        v_pos: 0,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing: 600,
        col_start: 0,
        seg_width: 19800,
        flags: 0x0006_0000,
    }];
    let mut saved = table(vec![para], fill, 1200);
    saved.rows = 2;
    saved.row_cell_counts = vec![1, 1];
    let mut second = saved.cells[0].clone();
    second.row = 1;
    saved.cells.push(second);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(saved));
    let rows = rectangles(&layout(&doc), color);
    assert_eq!(rows.len(), 2);
    assert!(
        (rows[0].3 - 12.0).abs() < 0.01,
        "saved first row stays 12pt: {rows:?}"
    );
    assert!(
        (rows[1].3 - 12.0).abs() < 0.01,
        "saved second row stays 12pt: {rows:?}"
    );
    assert!(
        (rows[1].1 - rows[0].1 - 12.0).abs() < 0.01,
        "after-spacing must not move the following saved-cache row: {rows:?}"
    );
}

#[test]
fn first_line_pushed_after_floating_table_uses_resolved_page_anchor() {
    let mut source = hwp_convert::from_markdown("Anchor\n\nFollowing\n");
    for control in &mut source.sections[0].paragraphs[0].controls {
        if let Control::SectionDef(definition) = control {
            let page = definition.page.as_mut().unwrap();
            page.margin_header = HwpUnit(0);
            page.margin_footer = HwpUnit(0);
        }
    }
    let page = source.sections[0].section_def().unwrap().page.unwrap();
    let content_height = page.height.0 - page.margin_top.0 - page.margin_bottom.0;
    let fill = add_fill(&mut source, 0x0001_3456);
    // The row leaves 12pt: a 10pt cache line fits, but the fallback line's
    // baseline plus descent requires 16pt and must move to the next page.
    let floating = table(vec![Paragraph::default()], fill, content_height - 1200);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(floating));
    let address = hwp_render::segment_id::SegmentPath {
        section: 0,
        indices: vec![1],
    };
    let id = hwp_render::segment_id::paragraph_id(&address, &source.sections[0].paragraphs[1]);
    let mut store = FontStore::new();
    let mut issues = RenderIssueAccumulator::new();
    let following = &source.sections[0].paragraphs[1];
    let shaped = hwp_render::shape::shape_range(
        &mut store,
        &source,
        following,
        (0, following.wchar_len()),
        &mut issues,
    );
    if !shaped.iter().any(
        |item| matches!(item, hwp_render::shape::InlineItem::Run(run) if !run.glyphs.is_empty()),
    ) {
        fixture_skip::resource_unavailable(
            "host ASCII font for first-line pagination precondition",
            "install a system font with ASCII glyphs",
        );
        return;
    }
    let (_, source_map) =
        hwp_render::layout::layout_document_with_segments(&source, &mut store, &mut issues);
    let source_pages: Vec<_> = source_map
        .rows
        .iter()
        .filter(|row| row.id == id)
        .map(|row| row.page)
        .collect();
    assert_eq!(
        source_pages,
        vec![1],
        "fixture's first line must move to a new page"
    );

    let mut cached = source.clone();
    hwp_render::lineseg::synthesize_linesegs(&mut cached, &mut store, &mut issues);
    let anchor = &cached.sections[0].paragraphs[1].line_segs[0];
    assert_eq!(
        anchor.v_pos, 0,
        "synthesized anchor must use the resolved first-line top, not the near-bottom entry cursor"
    );
    assert_ne!(
        anchor.flags & 1,
        0,
        "resolved first-line page break must be explicit in the cache"
    );
    let (_, cached_map) =
        hwp_render::layout::layout_document_with_segments(&cached, &mut store, &mut issues);
    let cached_pages: Vec<_> = cached_map
        .rows
        .iter()
        .filter(|row| row.id == id)
        .map(|row| row.page)
        .collect();
    assert_eq!(
        cached_pages, source_pages,
        "conversion must retain the resolved page anchor"
    );
}

#[test]
fn explicit_break_follows_a_page_started_by_a_cached_line() {
    const FIRST: u32 = 0x0023_4567;
    const CACHED: u32 = 0x0034_5678;
    const EXPLICIT: u32 = 0x0045_6789;

    for later_line in [false, true] {
        for page_start_flag in [false, true] {
            let mut doc = hwp_convert::from_markdown("First\n\nCached\n\nExplicit\n");
            for (index, color) in [FIRST, CACHED, EXPLICIT].into_iter().enumerate() {
                let fill = add_fill(&mut doc, color);
                let para = &mut doc.sections[0].paragraphs[index];
                let mut shape = doc.header.para_shapes[para.para_shape.0 as usize].clone();
                shape.border_fill_id = fill.0;
                para.para_shape = hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
                doc.header.para_shapes.push(shape);
            }

            let cached_line = |text_start, v_pos, flags| hwp_model::LineSeg {
                text_start,
                v_pos,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 200,
                col_start: 0,
                seg_width: 40000,
                flags,
            };
            let paras = &mut doc.sections[0].paragraphs;
            paras[0].header.break_type |= 0x04;
            paras[0].line_segs = vec![cached_line(0, 12000, 0)];
            if later_line {
                paras[1].line_segs = vec![cached_line(0, 14000, 0)];
            }
            // With the flag, use an increasing position so the flag alone opens the page.
            let start = if page_start_flag { 16000 } else { 300 };
            paras[1].line_segs.push(cached_line(
                if later_line { 3 } else { 0 },
                start,
                u32::from(page_start_flag),
            ));
            paras[2].header.break_type |= 0x04;
            paras[2].line_segs = vec![cached_line(0, start, 0)];

            let display = layout(&doc);
            let pages_with = |color| {
                display
                    .pages
                    .iter()
                    .enumerate()
                    .filter(|(_, page)| {
                        page.items
                            .iter()
                            .any(|item| matches!(item, Item::Rect { fill, .. } if *fill == color))
                    })
                    .map(|(page, _)| page)
                    .collect::<Vec<_>>()
            };
            assert_eq!(pages_with(FIRST), [0], "an empty page must not break");
            let expected_cached_pages: &[usize] = if later_line { &[0, 1] } else { &[1] };
            assert_eq!(pages_with(CACHED), expected_cached_pages);
            assert_eq!(
                pages_with(EXPLICIT),
                [2],
                "the explicit paragraph must start after the page opened by the cache (later_line={later_line}, page_start_flag={page_start_flag})"
            );
        }
    }
}

#[test]
fn explicit_break_uses_half_unit_space_before_in_both_section_paths() {
    // #540 G1: both paths retain half the serialized space-before.
    for floating in [false, true] {
        let mut source = hwp_convert::from_markdown("Anchor\n\nHeading\n");
        let mut heading_shape = source.header.para_shapes
            [source.sections[0].paragraphs[1].para_shape.0 as usize]
            .clone();
        heading_shape.spacing_top = 2400;
        source.header.para_shapes.push(heading_shape);
        source.sections[0].paragraphs[1].para_shape =
            hwp_model::ParaShapeId((source.header.para_shapes.len() - 1) as u16);
        source.sections[0].paragraphs[1].header.break_type |= 0x04;
        let fill = add_fill(&mut source, 0x0002_3456);
        let mut object = table(Vec::new(), fill, 1200);
        object.placement.as_mut().unwrap().treat_as_char = !floating;
        source.sections[0].paragraphs[0]
            .controls
            .push(Control::Table(object));
        let mut zero_before = source.clone();
        zero_before
            .header
            .para_shapes
            .last_mut()
            .unwrap()
            .spacing_top = 0;
        synthesize(&mut zero_before);
        assert_eq!(
            zero_before.sections[0].paragraphs[1].line_segs[0].v_pos, 0,
            "zero space-before control starts at the reset cursor (floating={floating})"
        );
        synthesize(&mut source);
        assert_eq!(
            source.sections[0].paragraphs[1].line_segs[0].v_pos, 1200,
            "explicit break resets the cursor and retains half-unit space-before (floating={floating})"
        );
    }
}

// #570 confirms omission for paragraph-anchored floating tables, not absolute host placement.
#[test]
fn floating_table_host_section_start_omits_space_before() {
    let mut source = hwp_convert::from_markdown("First\n\nFollowing\n");
    let mut first_shape =
        source.header.para_shapes[source.sections[0].paragraphs[0].para_shape.0 as usize].clone();
    first_shape.spacing_top = 2400;
    source.header.para_shapes.push(first_shape);
    source.sections[0].paragraphs[0].para_shape =
        hwp_model::ParaShapeId((source.header.para_shapes.len() - 1) as u16);
    let fill = add_fill(&mut source, 0x0003_4567);
    source.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table(Vec::new(), fill, 1200)));
    source.sections.push(source.sections[0].clone());
    for mut store in [FontStore::new_isolated(), FontStore::new()] {
        let mut cached = source.clone();
        let mut issues = RenderIssueAccumulator::new();
        hwp_render::lineseg::synthesize_linesegs(&mut cached, &mut store, &mut issues);
        for section in &cached.sections {
            assert_eq!(
                section.paragraphs[0].line_segs[0].v_pos, 0,
                "this fixture keeps its host anchor without adding section-start space-before"
            );
        }
    }
}

#[test]
fn native_floating_edit_restarts_the_base_cursor_at_an_explicit_break() {
    let mut doc = hwp_convert::from_markdown("First\n\nEdited\n");
    doc.meta.source_format = "hwp5".into();
    for shape in &mut doc.header.char_shapes {
        shape.base_size = 1000;
    }
    for shape in &mut doc.header.para_shapes {
        shape.spacing_top = 0;
        shape.spacing_bottom = 0;
        shape.line_spacing_type = 0;
        shape.line_spacing = 160;
        shape.line_spacing_old = 160;
    }
    for (index, para) in doc.sections[0].paragraphs.iter_mut().enumerate() {
        para.line_segs = vec![hwp_model::LineSeg {
            text_start: 0,
            v_pos: if index == 0 { 0 } else { 1766 },
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: 20000,
            flags: 0x0006_0000,
        }];
    }
    let fill = add_fill(&mut doc, 0x0004_5678);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table(
            vec![Paragraph::default()],
            fill,
            1200,
        )));
    let changed = &mut doc.sections[0].paragraphs[1];
    changed.chars.insert(0, hwp_model::HwpChar::Text('X'));
    changed.header.break_type |= 0x04;
    changed.line_segs.clear();
    synthesize(&mut doc);
    // Genuine Hangul-saved HWP5 files (#420, 07-hangul-compat-rules J1): a body paragraph that
    // carries the break bit starts its first line at v_pos 0 (or its space-before), also after
    // a floating table, and sets no page-start flag. The earlier expectation of the running
    // cursor (1766) had no byte evidence behind it.
    assert_eq!(
        doc.sections[0].paragraphs[1].line_segs[0].v_pos, 0,
        "native edits restart the cursor at an explicit break, like genuine caches"
    );
    assert_eq!(
        doc.sections[0].paragraphs[1].line_segs[0].flags & 1,
        0,
        "the native base path sets no cacheless page-start flag"
    );
}

// ---------------------------------------------------------------------------------------------
// #509 finding 5: the body walk must carry the advance `compute_linesegs` actually committed.
//
// A committed line serializes `line_spacing = max(advance - base, 0)`, so reading the cursor back
// out of the segs (`v_pos + line_height + line_spacing`) yields `max(base, advance)`. For FIXED
// spacing below the base line, and for FIXED 0, that is not the advance the synthesizer used, and
// every following paragraph moves. Unseeded synthesis (HWPX/markdown -> HWP) must stay exactly as
// it was, so each case below pins the positions the pre-change walk produced; the numbers were
// read off the unseeded synthesis of the same documents on the change's base `a9f1571`.
// ---------------------------------------------------------------------------------------------

/// One body line of 1000 HWPUNIT whose FIXED line spacing is `value / 2`, as `line_advance_hu`
/// reads FIXED mode, so `value` 600 is an advance of 300 below the base line and 0 an advance of 0.
fn fix_line_spacing(doc: &mut Document, value: i32) {
    for shape in &mut doc.header.char_shapes {
        shape.base_size = 1000;
    }
    for shape in &mut doc.header.para_shapes {
        shape.spacing_top = 0;
        shape.spacing_bottom = 0;
        shape.line_spacing_type = 1;
        shape.line_spacing = value;
        shape.line_spacing_old = value;
    }
}

/// Zero-margin page of `height_hu`: the body box is the whole page, so pagination follows flow
/// geometry alone (no font, no header band).
fn set_body_height(doc: &mut Document, height_hu: i32) {
    for control in &mut doc.sections[0].paragraphs[0].controls {
        let Control::SectionDef(definition) = control else {
            continue;
        };
        let page = definition
            .page
            .as_mut()
            .expect("from_markdown defines a page");
        page.height = HwpUnit(height_hu);
        page.margin_top = HwpUnit(0);
        page.margin_bottom = HwpUnit(0);
        page.margin_header = HwpUnit(0);
        page.margin_footer = HwpUnit(0);
        page.margin_left = HwpUnit(0);
        page.margin_right = HwpUnit(0);
    }
}

/// Each body paragraph's first-line `v_pos`, the walk's published cursor chain.
fn body_v_pos(doc: &Document) -> Vec<i32> {
    doc.sections[0]
        .paragraphs
        .iter()
        .map(|para| {
            para.line_segs
                .first()
                .unwrap_or_else(|| panic!("paragraph has no synthesized line"))
                .v_pos
        })
        .collect()
}

/// FIXED spacing below the base line: main advanced 300 per paragraph, and re-deriving the cursor
/// from the segs (base 1000 + serialized 0) would advance 1000 instead.
#[test]
fn unseeded_synthesis_keeps_a_fixed_advance_below_the_base_line() {
    let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n");
    fix_line_spacing(&mut doc, 600);
    synthesize(&mut doc);
    assert_eq!(body_v_pos(&doc), vec![0, 300, 600]);

    let last = doc.sections[0].paragraphs[0].line_segs[0];
    assert_eq!(
        last.line_spacing, 0,
        "fixture: a sub-base FIXED advance serializes as zero spacing, which is why the segs \
         cannot carry the cursor"
    );
}

/// FIXED 0 spacing: main advanced nothing, so every paragraph starts at the same position.
#[test]
fn unseeded_synthesis_keeps_a_zero_fixed_advance() {
    let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n");
    fix_line_spacing(&mut doc, 0);
    synthesize(&mut doc);
    assert_eq!(body_v_pos(&doc), vec![0, 0, 0]);
}

/// A page that overflows: the reset to the page top happens inside `compute_linesegs`, and the
/// sub-base advance still has to be carried across it.
#[test]
fn unseeded_synthesis_keeps_a_sub_base_advance_across_a_page_break() {
    let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n\nD\n\nE\n\nF\n");
    fix_line_spacing(&mut doc, 600);
    set_body_height(&mut doc, 2400);
    synthesize(&mut doc);
    assert_eq!(body_v_pos(&doc), vec![0, 300, 600, 900, 1200, 0]);
}

/// An explicit page break restarts the cursor; the paragraph after it still advances by the
/// committed 300, not by the base line.
#[test]
fn unseeded_synthesis_keeps_a_sub_base_advance_after_an_explicit_break() {
    let mut doc = hwp_convert::from_markdown("A\n\nB\n\nC\n");
    fix_line_spacing(&mut doc, 600);
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    synthesize(&mut doc);
    assert_eq!(body_v_pos(&doc), vec![0, 0, 300]);
}

/// A floating table makes the section read prepass anchors. The anchors are measured before the
/// walk, so this case pins that the anchored path still publishes the anchor's own position: a
/// walk that fed the re-derived cursor back into the flow would move it.
#[test]
fn unseeded_synthesis_keeps_its_anchors_under_a_floating_prepass() {
    let mut doc = hwp_convert::from_markdown("First\n\nFollowing\n");
    fix_line_spacing(&mut doc, 600);
    let fill = add_fill(&mut doc, 0x0005_6789);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(table(
            vec![Paragraph::default()],
            fill,
            1200,
        )));
    synthesize(&mut doc);
    assert_eq!(body_v_pos(&doc), vec![0, 1600]);
}

// ---------------------------------------------------------------------------------------------
// #509 finding 5 (round 3): the three cache switches must not leak into default synthesis.
//
// Which paragraphs keep their own cache, what a descendant table cell does, and whether a kept
// cache moves the list cursor are separate decisions. Unedited synthesis keeps a caption or
// generic-list paragraph's cache **without** moving the cursor, and always recomputes the cells of
// a table nested inside either. The source-aware edit path is the only caller that measures a
// retained prefix.
// ---------------------------------------------------------------------------------------------

/// A saved list line at `v_pos` with 1000 of line height and `line_spacing` serialized beside it.
fn saved_line(v_pos: i32, line_spacing: i32) -> hwp_model::LineSeg {
    hwp_model::LineSeg {
        text_start: 0,
        v_pos,
        line_height: 1000,
        text_height: 1000,
        baseline_gap: 850,
        line_spacing,
        col_start: 0,
        seg_width: 20000,
        flags: 0x0006_0000,
    }
}

/// A caption holding one paragraph that already carries a saved line and one that does not.
fn mixed_caption(doc: &Document) -> hwp_model::Caption {
    let mut cached = paragraph(doc);
    cached.line_segs = vec![saved_line(0, 600)];
    let cacheless = paragraph(doc);
    hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 200,
        width: Some(15000),
        last_width: 15000,
        paragraphs: vec![cached, cacheless],
    }
}

/// A generic paragraph list holding the same pair.
fn generic_list(doc: &Document) -> hwp_model::GenericControl {
    let mut cached = paragraph(doc);
    cached.line_segs = vec![saved_line(0, 600)];
    let cacheless = paragraph(doc);
    hwp_model::GenericControl {
        ctrl_id: *b"gso ",
        data: Vec::new(),
        paragraph_lists: vec![hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![cached, cacheless],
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
    }
}

/// A cached caption paragraph followed by a cacheless one: the unedited convention publishes the
/// second at 0, because a kept cache does not move the list cursor. Reading the cursor back out of
/// the kept line (`v_pos + line_height + line_spacing`) would publish 1600 instead.
#[test]
fn unseeded_synthesis_does_not_advance_past_a_kept_caption_cache() {
    let mut doc = hwp_convert::from_markdown("Anchor\n");
    fix_line_spacing(&mut doc, 600);
    let caption = mixed_caption(&doc);
    let fill = add_fill(&mut doc, 0x0006_789A);
    let mut host = table(vec![paragraph(&doc)], fill, 1200);
    host.caption = Some(caption);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(host));
    synthesize(&mut doc);

    let caption = doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Table(table) => table.caption.as_ref(),
            _ => None,
        })
        .expect("table caption");
    assert_eq!(
        caption.paragraphs[0].line_segs,
        vec![saved_line(0, 600)],
        "the caption paragraph with a cache keeps it unchanged"
    );
    assert_eq!(
        caption.paragraphs[1].line_segs[0].v_pos, 0,
        "the cacheless caption paragraph starts where the list cursor still is"
    );
}

/// The same pair in a generic paragraph list.
#[test]
fn unseeded_synthesis_does_not_advance_past_a_kept_generic_list_cache() {
    let mut doc = hwp_convert::from_markdown("Anchor\n");
    fix_line_spacing(&mut doc, 600);
    let list = generic_list(&doc);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(list));
    synthesize(&mut doc);

    let list = doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Generic(generic) => generic.paragraph_lists.first(),
            _ => None,
        })
        .expect("generic paragraph list");
    assert_eq!(
        list.paragraphs[0].line_segs,
        vec![saved_line(0, 600)],
        "the list paragraph with a cache keeps it unchanged"
    );
    assert_eq!(
        list.paragraphs[1].line_segs[0].v_pos, 0,
        "the cacheless list paragraph starts where the list cursor still is"
    );
}

/// A table nested inside a caption: unedited synthesis always recomputes its cells, so a cell cache
/// carrying an outsized line height is replaced rather than measured.
#[test]
fn unseeded_synthesis_recomputes_a_cell_of_a_table_nested_in_a_caption() {
    let mut doc = hwp_convert::from_markdown("Anchor\n");
    fix_line_spacing(&mut doc, 600);
    let fill = add_fill(&mut doc, 0x0006_789B);

    let mut tall = paragraph(&doc);
    tall.line_segs = vec![hwp_model::LineSeg {
        line_height: 12000,
        text_height: 12000,
        ..saved_line(0, 0)
    }];
    let inner = table(vec![tall], fill, 1200);

    let mut host_paragraph = paragraph(&doc);
    host_paragraph.controls.push(Control::Table(inner));
    let mut host = table(vec![paragraph(&doc)], fill, 1200);
    host.caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 200,
        width: Some(15000),
        last_width: 15000,
        paragraphs: vec![host_paragraph],
    });
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Table(host));
    synthesize(&mut doc);

    let cell = doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            Control::Table(table) => table.caption.as_ref(),
            _ => None,
        })
        .and_then(|caption| caption.paragraphs.first())
        .and_then(|caption_paragraph| {
            caption_paragraph
                .controls
                .iter()
                .find_map(|control| match control {
                    Control::Table(inner) => inner.cells.first(),
                    _ => None,
                })
        })
        .expect("table nested in the caption");
    assert_eq!(
        cell.paragraphs[0].line_segs[0].line_height, 1000,
        "a nested table's cell is recomputed, not measured from the cache it arrived with"
    );
}

/// #570 / #540 G1: one-line body measurements saved by Hangul 12.30.0 build 6544.
/// No external fixture or host font is needed: shape height is 1000 HU and line advance 1600 HU.
fn g1_spacing_document(floating: bool) -> Document {
    let mut doc = hwp_convert::from_markdown("S1\n\nS2\n\nS3\n\nS4\n\nS5\n\nS6\n");
    for shape in &mut doc.header.char_shapes {
        shape.base_size = 1000;
    }
    for (i, (top, bottom)) in [
        (2000, 1000),
        (0, 0),
        (4000, 2000),
        (4000, 2000),
        (2400, 0),
        (0, 600),
    ]
    .into_iter()
    .enumerate()
    {
        let mut shape =
            doc.header.para_shapes[doc.sections[0].paragraphs[i].para_shape.0 as usize].clone();
        shape.spacing_top = top;
        shape.spacing_bottom = bottom;
        shape.line_spacing_type = 0;
        shape.line_spacing = 160;
        shape.line_spacing_old = 160;
        doc.sections[0].paragraphs[i].para_shape =
            hwp_model::ParaShapeId(doc.header.para_shapes.len() as u16);
        doc.header.para_shapes.push(shape);
        doc.sections[0].paragraphs[i].line_segs.clear();
    }
    doc.sections[0].paragraphs[4].header.break_type |= 0x04;
    if floating {
        // A later floating table activates the section prepass without changing the six
        // measured paragraphs or their line metrics.
        let fill = add_fill(&mut doc, 0x0005_6789);
        let mut anchor = paragraph(&doc);
        anchor
            .controls
            .push(Control::Table(table(Vec::new(), fill, 1200)));
        doc.sections[0].paragraphs.push(anchor);
    }
    doc
}

#[test]
fn g1_inline_body_spacing_matches_all_six_hangul_saved_positions() {
    let mut doc = g1_spacing_document(false);
    synthesize(&mut doc);
    let actual: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .take(6)
        .map(|p| {
            assert_eq!(p.line_segs.len(), 1);
            assert_eq!(p.line_segs[0].line_height, 1000);
            assert_eq!(p.line_segs[0].line_spacing, 600);
            p.line_segs[0].v_pos
        })
        .collect();
    assert_eq!(
        actual,
        [1000, 3100, 6700, 11300, 1200, 2800],
        "G1 saved body v_pos, raw ParaShape spacing is twice HU"
    );
}

#[test]
fn g1_floating_anchor_prepass_matches_the_same_body_spacing_rule() {
    let mut doc = g1_spacing_document(true);
    synthesize(&mut doc);
    let actual: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .take(6)
        .map(|p| p.line_segs[0].v_pos)
        .collect();
    assert_eq!(
        actual,
        [1000, 3100, 6700, 11300, 1200, 2800],
        "G1 body anchors must agree with inline synthesis"
    );
}

#[test]
fn g1_native_edit_synthesis_matches_hangul_half_unit_spacing() {
    let mut doc = g1_spacing_document(false);
    doc.meta.source_format = "hwp5".into();
    synthesize(&mut doc);
    let actual: Vec<_> = doc.sections[0]
        .paragraphs
        .iter()
        .take(6)
        .map(|p| p.line_segs[0].v_pos)
        .collect();
    assert_eq!(
        actual,
        [1000, 3100, 6700, 11300, 1200, 2800],
        "#584 applies the measured G1 half-unit rule to native body synthesis"
    );
}

#[test]
fn g1_zero_space_before_still_starts_at_zero_in_both_paths() {
    for floating in [false, true] {
        let mut doc = g1_spacing_document(floating);
        let first_shape = doc.sections[0].paragraphs[0].para_shape.0 as usize;
        doc.header.para_shapes[first_shape].spacing_top = 0;
        synthesize(&mut doc);
        assert_eq!(
            doc.sections[0].paragraphs[0].line_segs[0].v_pos, 0,
            "B5 zero-top control"
        );
    }
}

/// #590 measured body positions, with an explicit line break replacing font-dependent wrapping.
fn native_floating_edit(grow: bool, successor: u8) -> (Document, Document) {
    use hwp_model::LineSeg;
    use hwp_render::lineseg::{BodyFlow, NativeBodyCache, synthesize_native_linesegs_seeded};

    let mut source =
        hwp_convert::from_markdown("Edited\n\nBefore\n\nHost\n\nAfter\n\nTail one\n\nTail two\n");
    source.meta.source_format = "hwp5".into();
    for shape in &mut source.header.char_shapes {
        shape.base_size = 1000;
    }
    for shape in &mut source.header.para_shapes {
        shape.spacing_top = 0;
        shape.spacing_bottom = 600;
        shape.line_spacing_type = 0;
        shape.line_spacing = 160;
        shape.line_spacing_old = 160;
    }
    let fill = add_fill(&mut source, 0x0012_3456);
    let cell = paragraph(&source);
    let mut floating = table(vec![cell], fill, 1000);
    floating.rows = 150;
    floating.row_cell_counts = vec![1; 150];
    let template = floating.cells[0].clone();
    floating.cells = (0..150)
        .map(|row| {
            let mut cell = template.clone();
            cell.row = row;
            cell
        })
        .collect();
    source.sections[0].paragraphs[2]
        .controls
        .push(Control::Table(floating));
    for (index, (para, y)) in source.sections[0]
        .paragraphs
        .iter_mut()
        .zip([0, 1900, 3800, 4412, 6312, 8212])
        .enumerate()
    {
        para.header.instance_id = index as u32 + 1;
        para.line_segs = vec![LineSeg {
            text_start: 0,
            v_pos: y,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width: if index == 2 { 0 } else { 42520 },
            flags: 0x0006_0000,
        }];
    }
    if successor == 3 {
        source.sections[0].paragraphs.truncate(3);
    }
    let mut edited = source.clone();
    assert_eq!(
        hwp_convert::replace_text(
            &mut edited,
            "Edited",
            if grow { "Edited\nAdded" } else { "Changed" },
            false
        )
        .unwrap(),
        1
    );
    if successor == 1 {
        assert_eq!(
            hwp_convert::replace_text(&mut edited, "After", "After\nAdded", false).unwrap(),
            1
        );
    } else if successor == 2 {
        edited.sections[0].paragraphs.insert(3, paragraph(&source));
    } else if successor == 3 {
        edited.sections[0].paragraphs.push(paragraph(&source));
    }
    let matching = vec![
        edited.sections[0]
            .paragraphs
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let original = if successor == 2 && i >= 3 {
                    None
                } else {
                    source.sections[0].paragraphs.get(i)
                };
                NativeBodyCache {
                    original,
                    floating_original: None,
                    unchanged: original.is_some() && i != 0 && !(successor == 1 && i == 3),
                    successor_v_pos: source.sections[0]
                        .paragraphs
                        .get(i + 1)
                        .and_then(|p| p.line_segs.first())
                        .map(|line| line.v_pos),
                }
            })
            .collect(),
    ];
    let mut fonts = FontStore::new_isolated();
    let mut issues = RenderIssueAccumulator::new();
    synthesize_native_linesegs_seeded(
        &mut edited,
        &mut fonts,
        &mut issues,
        &BodyFlow::default(),
        &matching,
    );
    (source, edited)
}

#[test]
fn native_growing_edit_keeps_floating_table_host_at_the_body_cursor() {
    let (source, edited) = native_floating_edit(true, 0);
    let paras = &edited.sections[0].paragraphs;
    assert_eq!(paras[0].line_segs.len(), 2, "height-changing premise");
    assert_eq!(
        paras[1].line_segs[0].v_pos, 3500,
        "preceding body flow premise"
    );
    assert_eq!(
        paras[2].line_segs[0].v_pos, 5400,
        "floating host continues from the prior body paragraph"
    );
    assert_eq!(
        paras[2].line_segs[0].seg_width, 0,
        "saved floating host remains a zero-width anchor"
    );
    assert_eq!(
        paras
            .iter()
            .map(|p| p.line_segs[0].v_pos)
            .collect::<Vec<_>>(),
        [0, 3500, 5400, 6012, 7912, 9812]
    );
    for (before, after) in source.sections[0].paragraphs.iter().zip(paras).skip(2) {
        let mut translated = before.line_segs.clone();
        for line in &mut translated {
            line.v_pos += 1600;
        }
        assert_eq!(
            translated, after.line_segs,
            "source cache changes only by the host delta"
        );
    }
}

#[test]
fn native_neutral_edit_keeps_floating_host_and_successor_caches_verbatim() {
    let (source, edited) = native_floating_edit(false, 0);
    for (before, after) in source.sections[0]
        .paragraphs
        .iter()
        .zip(&edited.sections[0].paragraphs)
        .skip(1)
    {
        assert_eq!(before.line_segs, after.line_segs);
    }
}

#[test]
fn native_changed_successor_starts_at_the_source_floating_host_offset() {
    let (_, edited) = native_floating_edit(true, 1);
    let paras = &edited.sections[0].paragraphs;
    assert_eq!(paras[2].line_segs[0].v_pos, 5400);
    assert_eq!(
        paras[3]
            .line_segs
            .iter()
            .map(|s| s.v_pos)
            .collect::<Vec<_>>(),
        [6012, 7612]
    );
    assert_eq!(
        paras[4].line_segs[0].v_pos, 9512,
        "changed successor resumes ordinary flow"
    );
}

#[test]
fn native_new_successor_starts_at_the_source_floating_host_offset() {
    let (_, edited) = native_floating_edit(true, 2);
    assert_eq!(edited.sections[0].paragraphs[2].line_segs[0].v_pos, 5400);
    assert_eq!(edited.sections[0].paragraphs[3].line_segs[0].v_pos, 6012);
    assert_eq!(edited.sections[0].paragraphs[4].line_segs[0].v_pos, 7912);
}

#[test]
fn native_new_successor_without_a_source_offset_uses_the_host_line_advance() {
    let (_, edited) = native_floating_edit(true, 3);
    assert_eq!(edited.sections[0].paragraphs[2].line_segs[0].v_pos, 5400);
    assert_eq!(
        edited.sections[0].paragraphs[3].line_segs[0].v_pos, 7300,
        "host5400 plus stored line advance1600 and raw bottom600/2"
    );
}

fn native_grow_before_source_boundary(source: &Document) -> Document {
    use hwp_render::lineseg::{BodyFlow, NativeBodyCache, synthesize_native_linesegs_seeded};
    let mut edited = source.clone();
    assert_eq!(
        hwp_convert::replace_text(&mut edited, "Edited", "Edited\nAdded", false).unwrap(),
        1
    );
    let matching = vec![
        source.sections[0]
            .paragraphs
            .iter()
            .enumerate()
            .map(|(i, p)| NativeBodyCache {
                original: Some(p),
                floating_original: None,
                unchanged: i != 0,
                successor_v_pos: source.sections[0]
                    .paragraphs
                    .get(i + 1)
                    .and_then(|p| p.line_segs.first())
                    .map(|line| line.v_pos),
            })
            .collect(),
    ];
    let mut fonts = FontStore::new_isolated();
    let mut issues = RenderIssueAccumulator::new();
    synthesize_native_linesegs_seeded(
        &mut edited,
        &mut fonts,
        &mut issues,
        &BodyFlow::default(),
        &matching,
    );
    edited
}

#[test]
fn native_floating_translation_stops_at_a_source_page_start() {
    let (mut source, _) = native_floating_edit(false, 0);
    source.sections[0].paragraphs[4].header.break_type |= 4;
    source.sections[0].paragraphs[4].line_segs[0].v_pos = 0;
    source.sections[0].paragraphs[4].line_segs[0].flags |= 1;
    source.sections[0].paragraphs[5].line_segs[0].v_pos = 1900;
    let edited = native_grow_before_source_boundary(&source);
    assert_eq!(
        edited.sections[0].paragraphs[3].line_segs[0].v_pos, 6012,
        "same-page successor still carries the host delta"
    );
    assert_eq!(
        edited.sections[0].paragraphs[4].line_segs[0].v_pos, 0,
        "the host delta must not move the source next-page start down"
    );
    assert_eq!(
        edited.sections[0].paragraphs[5].line_segs[0].v_pos, 1900,
        "translation stays disabled after the page boundary"
    );
}

#[test]
fn native_floating_translation_stops_at_page_or_column_flags_without_a_backstep() {
    for flag in [1, 2] {
        let (mut source, _) = native_floating_edit(false, 0);
        source.sections[0].paragraphs[4].line_segs[0].flags |= flag;
        source.sections[0].paragraphs[5].line_segs[0].v_pos = 20000;
        let edited = native_grow_before_source_boundary(&source);
        assert_eq!(edited.sections[0].paragraphs[3].line_segs[0].v_pos, 6012);
        assert_eq!(
            edited.sections[0].paragraphs[5].line_segs[0].v_pos, 9812,
            "flag {flag} ends translation even with increasing stored positions"
        );
    }
}

#[test]
fn native_floating_translation_stops_at_an_unflagged_source_backstep() {
    let (mut source, _) = native_floating_edit(false, 0);
    source.sections[0].paragraphs[4].line_segs[0].v_pos = 3000;
    source.sections[0].paragraphs[5].line_segs[0].v_pos = 4900;
    let edited = native_grow_before_source_boundary(&source);
    assert_eq!(edited.sections[0].paragraphs[4].line_segs[0].v_pos, 7912);
    assert_eq!(edited.sections[0].paragraphs[5].line_segs[0].v_pos, 9812);
}

#[test]
fn native_floating_translation_reflows_a_whole_paragraph_with_an_internal_boundary() {
    let (mut source, _) = native_floating_edit(false, 0);
    let mut second = source.sections[0].paragraphs[4].line_segs[0];
    assert_eq!(
        hwp_convert::replace_text(&mut source, "Tail one", "Tail one\nNext", false).unwrap(),
        1
    );
    let mut first = second;
    first.v_pos = 6312;
    second.text_start = 9;
    second.v_pos = 0;
    second.flags |= 1;
    source.sections[0].paragraphs[4].line_segs = vec![first, second];
    source.sections[0].paragraphs[5].line_segs[0].v_pos = 1900;
    let edited = native_grow_before_source_boundary(&source);
    assert_eq!(
        edited.sections[0].paragraphs[4]
            .line_segs
            .iter()
            .map(|s| s.v_pos)
            .collect::<Vec<_>>(),
        [7912, 9512],
        "a later source page start rejects the entire paragraph's cache"
    );
    assert_eq!(edited.sections[0].paragraphs[5].line_segs[0].v_pos, 11412);
}

#[test]
fn native_floating_translation_reflows_when_a_line_would_leave_the_body() {
    let (mut source, _) = native_floating_edit(false, 0);
    set_body_height(&mut source, 8000);
    source.sections[0].paragraphs[5].line_segs[0].v_pos = 0;
    source.sections[0].paragraphs[5].line_segs[0].flags |= 1;
    let edited = native_grow_before_source_boundary(&source);
    assert_eq!(edited.sections[0].paragraphs[3].line_segs[0].v_pos, 6012);
    assert_eq!(
        edited.sections[0].paragraphs[4].line_segs[0].v_pos, 0,
        "source6312 + delta1600 + height1000 exceeds body8000; ordinary flow starts a page"
    );
    assert_eq!(edited.sections[0].paragraphs[5].line_segs[0].v_pos, 1900);
}

#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

// #950: the test face contains A. The body holds no A, so only the
// paragraph list being compared contributes to these positions.
fn compare_unsaved_list(id: [u8; 4], fixed: bool, blank: bool) {
    let mut doc = hwp_convert::from_markdown("AA\n");
    let family = "HWP Layout Fixture";
    let file = temp_path::TempPath::new(
        "spacing",
        &format!("{}-{fixed}-{blank}.ttf", String::from_utf8_lossy(&id)),
    );
    std::fs::write(&file, font::weight_font(family, 400)).unwrap();
    let mut fonts = FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    for slot in &mut doc.header.fonts {
        for face in slot {
            face.name = family.into();
        }
    }
    let p = paragraph(&doc);
    let shape = &mut doc.header.para_shapes[p.para_shape.0 as usize];
    shape.spacing_top = 1000;
    shape.spacing_bottom = if fixed { 0 } else { 600 };
    shape.line_spacing_type = u8::from(fixed);
    shape.line_spacing = if fixed { 600 } else { 160 };
    shape.margin_left = 2000;
    shape.margin_right = 1200;
    let fill_color = 0x0009_5000;
    let fill = add_fill(&mut doc, fill_color);
    let mut paras = vec![p.clone(), p];
    if blank {
        let mut empty = paras[0].clone();
        empty.chars.clear();
        paras.insert(1, empty);
    }
    let ctrl = if id == *b"cell" {
        // After cell margins only 2103 remain. Rounding and the two
        // paragraph margins leave 500, so #912 starts the line at zero.
        let mut t = table(paras, fill, 1);
        if fixed {
            t.cells[0].height = HwpUnit(6000);
        }
        t.cells[0].width = HwpUnit(2303);
        Control::Table(t)
    } else {
        let mut g = generic_list(&doc);
        g.ctrl_id = id;
        g.paragraph_lists[0].paragraphs = paras;
        Control::Generic(g)
    };
    let body = &mut doc.sections[0].paragraphs[0];
    body.chars.clear();
    body.controls.push(ctrl);
    let draw = |doc: &Document, fonts: &mut FontStore| {
        let list = hwp_render::layout::layout_document(doc, fonts, &mut Default::default());
        let points: Vec<_> = list
            .pages
            .iter()
            .flat_map(|page| &page.items)
            .filter_map(|item| match item {
                Item::Glyphs { x, y, run } if run.text.contains('A') => {
                    Some(((x * 100.).round() as i32, (y * 100.).round() as i32))
                }
                _ => None,
            })
            .collect();
        (points, rectangles(&list, fill_color))
    };
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut Default::default());
    let cached = draw(&doc, &mut fonts);
    // Vary just the nested cache. Keep the host paragraph at its saved position.
    let list = match doc.sections[0].paragraphs[0].controls.last_mut().unwrap() {
        Control::Table(t) => &mut t.cells[0].paragraphs,
        Control::Generic(g) => &mut g.paragraph_lists[0].paragraphs,
        _ => unreachable!(),
    };
    for p in list {
        p.line_segs.clear();
    }
    let uncached = draw(&doc, &mut fonts);
    assert_eq!(cached.0.len(), 2, "two fixture lines");
    if id == *b"cell" {
        assert_eq!(cached.1.len(), 1);
        assert_eq!(uncached.1, cached.1, "cell rectangles");
    }
    assert_eq!(
        uncached.0, cached.0,
        "line origins with and without saved lines"
    );
    assert_eq!(
        cached.0[1].1 - cached.0[0].1,
        if fixed {
            if blank { 2000 } else { 1000 }
        } else {
            1600 + 300 + 500
        },
        "line positions include spacing and respect the painted floor"
    );
}

#[test]
fn cacheless_narrow_cell_matches_synthesized_positions() {
    compare_unsaved_list(*b"cell", false, false);
}

#[test]
fn cacheless_header_matches_synthesized_positions() {
    compare_unsaved_list(*b"head", false, false);
}

#[test]
fn cacheless_footer_matches_synthesized_positions() {
    compare_unsaved_list(*b"foot", false, false);
}

#[test]
fn short_fixed_cell_advance_keeps_the_same_floor() {
    for blank in [false, true] {
        compare_unsaved_list(*b"cell", true, blank);
    }
}

#[test]
fn short_fixed_head_advance_keeps_the_same_floor() {
    for blank in [false, true] {
        compare_unsaved_list(*b"head", true, blank);
    }
}

#[test]
fn short_fixed_foot_advance_keeps_the_same_floor() {
    for blank in [false, true] {
        compare_unsaved_list(*b"foot", true, blank);
    }
}

// Hangul 12.30, s912-b: four lines in the middle paragraph.
#[test]
fn measured_band_starts_include_both_paragraph_spacings() {
    for id in [*b"head", *b"foot"] {
        let mut doc = hwp_convert::from_markdown("A\n");
        let p = paragraph(&doc);
        let shape = &mut doc.header.para_shapes[p.para_shape.0 as usize];
        shape.spacing_top = 1000;
        shape.spacing_bottom = 600;
        shape.line_spacing_type = 0;
        shape.line_spacing = 160;
        let mut middle = p.clone();
        middle.chars = vec![hwp_model::HwpChar::CharCtrl(10); 3];
        middle.chars.extend(p.chars.clone());
        let mut g = generic_list(&doc);
        g.ctrl_id = id;
        g.paragraph_lists[0].paragraphs = vec![p.clone(), middle, p];
        doc.sections[0].paragraphs[0]
            .controls
            .push(Control::Generic(g));
        hwp_render::lineseg::synthesize_linesegs(
            &mut doc,
            &mut FontStore::new_isolated(),
            &mut Default::default(),
        );
        let Control::Generic(g) = doc.sections[0].paragraphs[0].controls.last().unwrap() else {
            unreachable!()
        };
        let starts: Vec<_> = g.paragraph_lists[0]
            .paragraphs
            .iter()
            .map(|p| p.line_segs[0].v_pos)
            .collect();
        assert_eq!(starts, [500, 2900, 10100], "{id:?}");
    }
}
