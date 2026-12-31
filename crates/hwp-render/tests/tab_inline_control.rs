//! Check cached HWP5 tabs against measured native rules and renderer advances (#902).
use hwp_model::{
    Caption, CaptionDirection, CaptionSide, Control, Document, GenericControl, HwpChar, Paragraph,
    ParagraphList, TabDef, TabItem,
};
use hwp_render::{
    FontStore, RenderIssueAccumulator,
    display::{Item, PathCmd},
    layout::layout_document,
    lineseg::{self, BodyFlow, NativeBodyCache},
};

fn tab() -> HwpChar {
    HwpChar::InlineCtrl {
        code: 9,
        payload: vec![0; 12],
    }
}

fn body(kind: u8) -> Document {
    let mut doc = hwp_convert::from_markdown("A12.4");
    doc.header.tab_defs.clear();
    doc.header.tab_stops = vec![TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 18_000,
            kind,
            fill: 3,
        }],
    }];
    let para = &mut doc.sections[0].paragraphs[0];
    let at = para
        .chars
        .iter()
        .position(|ch| *ch == HwpChar::Text('A'))
        .unwrap();
    para.chars.insert(at + 1, tab());
    doc
}

fn payloads(para: &Paragraph) -> Vec<&[u8]> {
    assert!(
        !para.line_segs.is_empty(),
        "expected a synthesized line cache"
    );
    para.chars
        .iter()
        .filter_map(|ch| match ch {
            HwpChar::InlineCtrl { code: 9, payload } => Some(payload.as_slice()),
            _ => None,
        })
        .collect()
}

fn check(para: &Paragraph, advance: f32, kind: u8) {
    let entries = payloads(para);
    assert_eq!(entries.len(), 1);
    let bytes = entries[0];
    assert_eq!(
        &bytes[4..],
        &[3, kind + 1, 32, 0, 32, 0, 32, 0],
        "leader, kind and padding"
    );
    let width = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    assert!(
        width.abs_diff((advance * 100.0).round() as u32) <= 1,
        "cached {width} HWPUNIT, layout advance {advance} pt"
    );
}

// The leader spans the actual gap, including alignment of the following number.
// No installed font or particular glyph advance is assumed.
fn leader_width(doc: &Document, fonts: &mut FontStore) -> f32 {
    let display = layout_document(doc, fonts, &mut RenderIssueAccumulator::new());
    display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .find_map(|item| match item {
            Item::Path { commands, .. } => match commands.as_slice() {
                [PathCmd::MoveTo(x, y), PathCmd::LineTo(end, y2)] if y == y2 => Some(end - x),
                _ => None,
            },
            _ => None,
        })
        .expect("rendered tab leader")
}

#[test]
fn body_uses_the_placed_gap_for_all_four_kinds() {
    let mut fonts = FontStore::new();
    for kind in [1, 2, 3, 0] {
        let mut doc = body(kind);
        let expected = leader_width(&doc, &mut fonts);
        lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
        check(&doc.sections[0].paragraphs[0], expected, kind);
    }
}

#[derive(Clone, Copy)]
enum Container {
    Cell,
    Caption,
    TextBox,
}

fn nested(which: Container) {
    let mut fonts = FontStore::new();
    let mut doc = body(2);
    let expected = leader_width(&doc, &mut fonts);
    let mut content = doc.sections[0].paragraphs[0].clone();
    content.controls.clear();
    content
        .chars
        .retain(|ch| !matches!(ch, HwpChar::ExtCtrl { .. }));
    let mut table_doc = hwp_convert::from_markdown("| header |\n| --- |\n| value |");
    let mut table = table_doc
        .sections
        .remove(0)
        .paragraphs
        .into_iter()
        .flat_map(|p| p.controls)
        .find_map(|c| {
            if let Control::Table(t) = c {
                Some(t)
            } else {
                None
            }
        })
        .unwrap();
    table.cells[0].width.0 = 36_000;
    table.cells[0].paragraphs = vec![content.clone()];
    table.caption = Some(Caption {
        side: CaptionSide::Bottom,
        direction: CaptionDirection::Horizontal,
        gap: 200,
        width: Some(36_000),
        last_width: 36_000,
        paragraphs: vec![content.clone()],
    });
    let para = &mut doc.sections[0].paragraphs[0];
    let i = para.controls.len();
    para.controls.push(Control::Table(table));
    para.controls.push(Control::Generic(GenericControl {
        ctrl_id: *b"gso ",
        data: vec![],
        extras: vec![],
        raw_children: vec![],
        gso_shapes: vec![],
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
        paragraph_lists: vec![ParagraphList {
            header_data: vec![],
            paragraphs: vec![content],
        }],
    }));
    lineseg::synthesize_linesegs_seeded(
        &mut doc,
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
        &BodyFlow::default(),
    );
    let controls = &doc.sections[0].paragraphs[0].controls;
    let Control::Table(table) = &controls[i] else {
        panic!()
    };
    let Control::Generic(shape) = &controls[i + 1] else {
        panic!()
    };
    let paragraph = match which {
        Container::Cell => &table.cells[0].paragraphs[0],
        Container::Caption => &table.caption.as_ref().unwrap().paragraphs[0],
        Container::TextBox => &shape.paragraph_lists[0].paragraphs[0],
    };
    check(paragraph, expected, 2);
}

#[test]
fn cell_tab() {
    nested(Container::Cell);
}
#[test]
fn caption_tab() {
    nested(Container::Caption);
}
#[test]
fn text_box_tab() {
    nested(Container::TextBox);
}

#[test]
fn consecutive_tabs_advance_to_the_default_grid_and_a_break_resets_the_pen() {
    let mut doc = body(0);
    // The stop at the pen is skipped. A tab's ordinal does not select its stop.
    doc.header.tab_stops[0].items.insert(
        0,
        TabItem {
            pos: 0,
            kind: 2,
            fill: 1,
        },
    );
    let p = &mut doc.sections[0].paragraphs[0];
    p.chars = vec![tab(), tab(), HwpChar::CharCtrl(10), tab()];
    lineseg::synthesize_linesegs(
        &mut doc,
        &mut FontStore::new_isolated(),
        &mut RenderIssueAccumulator::new(),
    );
    let first = [80, 70, 0, 0, 3, 1, 32, 0, 32, 0, 32, 0]; // 18000
    let grid = [208, 7, 0, 0, 0, 1, 32, 0, 32, 0, 32, 0]; // 20000 - 18000
    assert_eq!(
        payloads(&doc.sections[0].paragraphs[0]),
        [first, grid, first]
    );
}

#[test]
fn native_edit_keeps_the_saved_prefix_and_refreshes_the_changed_paragraph() {
    let mut doc = body(1);
    doc.meta.source_format = "hwp5".into();
    let mut fonts = FontStore::new();
    let expected = leader_width(&doc, &mut fonts);
    let mut issues = RenderIssueAccumulator::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut issues);
    let mut saved = doc.sections[0].paragraphs[0].clone();
    for ch in &mut saved.chars {
        if let HwpChar::InlineCtrl { code: 9, payload } = ch {
            payload.fill(77);
        }
    }
    doc.sections[0].paragraphs = vec![saved.clone(), saved.clone()];
    let source = |unchanged| NativeBodyCache {
        original: Some(&saved),
        unchanged,
        floating_original: None,
        successor_v_pos: None,
    };
    let kept = lineseg::synthesize_native_linesegs_seeded(
        &mut doc,
        &mut fonts,
        &mut issues,
        &BodyFlow::default(),
        &[vec![source(true), source(false)]],
    );
    assert_eq!(kept, [(0, 0)], "retain only the native prefix");
    let paras = &doc.sections[0].paragraphs;
    assert_eq!(payloads(&paras[0]), [[77u8; 12]]);
    check(&paras[1], expected, 1);
}

fn generic(ctrl_id: [u8; 4]) -> GenericControl {
    GenericControl {
        ctrl_id,
        data: vec![0; 12],
        paragraph_lists: vec![],
        extras: vec![],
        raw_children: vec![],
        gso_shapes: vec![],
        equation: None,
        column_def: None,
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    }
}

fn anchor(para: &mut Paragraph, code: u16, control: Control) -> HwpChar {
    let ctrl_id = control.ctrl_id();
    let ctrl_index = Some(para.controls.len() as u32);
    para.controls.push(control);
    HwpChar::ExtCtrl {
        code,
        ctrl_id,
        payload: vec![0; 12],
        ctrl_index,
    }
}

fn page_line(
    host: &[u8; 4],
    kind: u8,
    start: u16,
    sizes: &[i32],
    before: &str,
    after: &str,
) -> (Document, usize) {
    let mut doc = body(kind);
    doc.header.properties.start_numbers[0] = start;
    let mut line = Paragraph {
        chars: vec![tab()],
        char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
        ..Default::default()
    };
    line.chars.extend(before.chars().map(HwpChar::Text));
    for &size in sizes {
        let mut shape = doc.header.char_shapes[0].clone();
        shape.base_size = size;
        let id = hwp_model::CharShapeId(doc.header.char_shapes.len() as u16);
        doc.header.char_shapes.push(shape);
        line.char_shape_runs.push((line.wchar_len(), id));
        let number = anchor(&mut line, 18, Control::Generic(generic(*b"atno")));
        line.chars.push(number);
    }
    line.char_shape_runs
        .push((line.wchar_len(), hwp_model::CharShapeId(0)));
    line.chars.extend(after.chars().map(HwpChar::Text));
    let first = &mut doc.sections[0].paragraphs[0];
    first
        .chars
        .retain(|ch| matches!(ch, HwpChar::ExtCtrl { .. }));
    let index = first.controls.len();
    if host == b"body" {
        doc.sections[0].paragraphs.push(line);
    } else {
        let mut furniture = generic(*host);
        furniture.paragraph_lists.push(ParagraphList {
            header_data: vec![],
            paragraphs: vec![line],
        });
        first.controls.push(Control::Generic(furniture));
    }
    (doc, index)
}

fn page_gap(doc: &mut Document, index: usize, fonts: &mut FontStore) -> u32 {
    lineseg::synthesize_linesegs(doc, fonts, &mut RenderIssueAccumulator::new());
    let paras = &doc.sections[0].paragraphs;
    let line = if let Some(Control::Generic(g)) = paras[0].controls.get(index) {
        &g.paragraph_lists[0].paragraphs[0]
    } else {
        &paras[1]
    };
    u32::from_le_bytes(payloads(line)[0][..4].try_into().unwrap())
}

fn check_number_em(host: &[u8; 4]) {
    let mut fonts = FontStore::new();
    for kind in [1, 2, 3] {
        for start in [100, 1] {
            for sizes in [&[1000][..], &[1800], &[1000, 1800]] {
                let (mut doc, index) = page_line(host, kind, start, sizes, "", "");
                let em = sizes.iter().sum::<i32>() as u32;
                let gap = page_gap(&mut doc, index, &mut fonts);
                assert_eq!(
                    gap,
                    18_000 - if kind == 2 { em / 2 } else { em },
                    "one em per page number, host {host:?}, kind {kind}, page {start}, sizes {sizes:?}"
                );
            }
        }
    }
}

#[test]
fn body_page_numbers_use_one_em_per_control() {
    check_number_em(b"body");
}

#[test]
fn header_page_numbers_use_one_em_per_control() {
    check_number_em(b"head");
}

#[test]
fn footer_page_numbers_use_one_em_per_control() {
    check_number_em(b"foot");
}

#[test]
fn page_number_tab_counts_text_and_leading_space_but_ignores_trailing_space() {
    let mut fonts = FontStore::new();
    let gap = |fonts: &mut FontStore, before: &str, after: &str| {
        let (mut doc, index) = page_line(b"body", 1, 100, &[1000], before, after);
        page_gap(&mut doc, index, fonts)
    };
    assert_eq!(gap(&mut fonts, "", " "), 17_000, "ignore trailing space");
    let plain = |fonts: &mut FontStore, text: &str| {
        let (mut doc, index) = page_line(b"body", 1, 100, &[], text, "");
        page_gap(&mut doc, index, fonts)
    };
    let x = plain(&mut fonts, "X");
    let space = x - plain(&mut fonts, " X");
    assert!(space > 0);
    assert_eq!(plain(&mut fonts, "X "), x, "plain trailing space");
    // The two independently rounded text widths may differ by one HWPUNIT.
    assert!(
        gap(&mut fonts, " ", "").abs_diff(17_000 - space) <= 1,
        "leading space"
    );
    assert_eq!(gap(&mut fonts, "X", ""), x - 1000, "text before the number");
    assert_eq!(gap(&mut fonts, "", "X"), x - 1000, "text after the number");
}

fn aligned_object(kind: u8, object: Control) {
    let mut doc = body(kind);
    let para = &mut doc.sections[0].paragraphs[0];
    let ch = anchor(para, 11, object);
    // A decimal tab without a leading number uses the whole segment.
    let at = para.chars.iter().position(|ch| *ch == tab()).unwrap();
    para.chars.truncate(at + 1);
    para.chars.extend([ch, HwpChar::Text('B')]);
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let expected = leader_width(&doc, &mut fonts);
    check(&doc.sections[0].paragraphs[0], expected, kind);
}

#[test]
fn centered_tab_uses_the_renderer_width_for_an_unsized_inline_equation() {
    // Hangul sizes the script independently on load. This checks the
    // renderer's own advance, not agreement with Hangul's equation metrics.
    let mut equation = generic(*b"eqed");
    equation.equation = Some(Box::new(hwp_model::Equation {
        script: "x+y".into(),
        inline: true,
        width: 0,
        height: 0,
        ..hwp_model::Equation::authored()
    }));
    aligned_object(2, Control::Generic(equation));
}

fn inline_table() -> hwp_model::Table {
    let mut source = hwp_convert::from_markdown("| A |\n| --- |\n| B |");
    let mut table = source
        .sections
        .remove(0)
        .paragraphs
        .into_iter()
        .flat_map(|p| p.controls)
        .find_map(|c| {
            if let Control::Table(t) = c {
                Some(t)
            } else {
                None
            }
        })
        .unwrap();
    table.rows = 1;
    table.row_cell_counts.truncate(1);
    table.cells.truncate(1);
    table.cells[0].paragraphs.clear();
    table.cells[0].width.0 = 3500;
    table.cells[0].height.0 = 500;
    table.inner_margins = [0; 4];
    table.cells[0].margins = [0; 4];
    table.placement = Some(hwp_model::GsoPlacement {
        treat_as_char: true,
        height: 500,
        ..Default::default()
    });
    table
}

#[test]
fn decimal_tab_measures_the_eligible_inline_table() {
    aligned_object(3, Control::Table(inline_table()));
}

#[test]
fn body_tab_counts_the_table_width_and_both_outer_margins() {
    // Subtract a text-only control so the label and any following text
    // have the same font metrics in both measurements (#902, probe 4).
    let mut fonts = FontStore::new();
    let mut gap = |kind, table: Option<hwp_model::Table>, suffix| {
        let mut doc = body(kind);
        let para = &mut doc.sections[0].paragraphs[0];
        let at = para.chars.iter().position(|ch| *ch == tab()).unwrap();
        para.chars.truncate(at + 1);
        if let Some(t) = table {
            let ch = anchor(para, 11, Control::Table(t));
            para.chars.push(ch);
        }
        if suffix {
            para.chars.push(HwpChar::Text('1'));
        }
        lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
        let bytes = payloads(&doc.sections[0].paragraphs[0])[0];
        u32::from_le_bytes(bytes[..4].try_into().unwrap())
    };
    for kind in [1, 2, 3] {
        for suffix in [false, true] {
            let reference = gap(kind, None, suffix);
            for (left, right) in [(283, 283), (0, 0), (100, 0), (0, 200)] {
                let mut table = inline_table();
                table.cells[0].width.0 = 4252;
                let placement = table.placement.as_mut().unwrap();
                placement.width = 4252;
                placement.out_margins = [left, right, 0, 0];
                let width = 4252 + u32::from(left) + u32::from(right);
                let expected = reference - if kind == 2 { width / 2 } else { width };
                for raw in [false, true] {
                    let mut t = table.clone();
                    if raw {
                        t.common_data = hwp5::write::synthesized_table_common_data(&t);
                        t.placement = None;
                    }
                    let actual = gap(kind, Some(t), suffix);
                    assert!(
                        actual.abs_diff(expected) <= 1,
                        "kind {kind}, suffix {suffix}, raw {raw}, margins {left}/{right}: cached {actual}, expected {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn mixed_page_number_and_equation_use_the_placed_gap_only_for_their_segment() {
    // The first right tab contains both a plain page number and an unsized
    // equation. The next segment has only a measured page-number field,
    // either on the same line or after a hard break.
    for hard_break in [false, true] {
        let (mut doc, _) = page_line(b"body", 1, 100, &[1000], "", "");
        doc.header.tab_stops[0].items.push(TabItem {
            pos: 36_000,
            kind: 1,
            fill: 3,
        });
        let line = &mut doc.sections[0].paragraphs[1];
        // Left alignment avoids expanding the first line to the full measure.
        let attr = &mut doc.header.para_shapes[usize::from(line.para_shape.0)].attr1;
        *attr = (*attr & !(7 << 2)) | (1 << 2);
        let page_shape = line.char_shape_runs[1].1;
        let mut equation = generic(*b"eqed");
        equation.equation = Some(Box::new(hwp_model::Equation {
            script: "x+y".into(),
            inline: true,
            width: 0,
            height: 0,
            ..hwp_model::Equation::authored()
        }));
        let ch = anchor(line, 11, Control::Generic(equation));
        line.chars.push(ch);
        if hard_break {
            line.chars.push(HwpChar::CharCtrl(10));
        }
        line.chars.push(tab());
        line.char_shape_runs.push((line.wchar_len(), page_shape));
        let number = anchor(line, 18, Control::Generic(generic(*b"atno")));
        line.chars.push(number);
        let mut fonts = FontStore::new();
        lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
        let expected = (leader_width(&doc, &mut fonts) * 100.0).round() as u32;
        let entries = payloads(&doc.sections[0].paragraphs[1]);
        let mixed = u32::from_le_bytes(entries[0][..4].try_into().unwrap());
        assert!(
            mixed.abs_diff(expected) <= 1,
            "mixed segment stored {mixed}, drawn {expected}"
        );
        assert_eq!(
            u32::from_le_bytes(entries[1][..4].try_into().unwrap()),
            17_000,
            "keep one em for the separate plain segment, hard break {hard_break}"
        );
    }
}

#[test]
fn decimal_in_the_leading_run_precedes_a_page_number() {
    let mut fonts = FontStore::new();
    let (mut text, index) = page_line(b"body", 3, 100, &[], "12.4", "");
    let plain = page_gap(&mut text, index, &mut fonts);
    let (mut numbered, index) = page_line(b"body", 3, 100, &[1000], "12.4", "");
    assert_eq!(
        page_gap(&mut numbered, index, &mut fonts),
        plain,
        "a following field must not displace the decimal separator"
    );
}

/// A closed field around `12` ends the run in the middle of 12.5 (#1009). The separator still
/// stands at the stop.
#[test]
fn a_field_inside_a_number_keeps_the_separator_at_the_stop() {
    let mut fonts = FontStore::new();
    let (mut plain, index) = page_line(b"body", 3, 100, &[], "12.5", "");
    let expected = page_gap(&mut plain, index, &mut fonts);
    let (mut linked, index) = page_line(b"body", 3, 100, &[], "12.5", "");
    let line = &mut linked.sections[0].paragraphs[1];
    let start = anchor(line, 3, Control::Generic(generic(*b"%hlk")));
    line.chars.insert(1, start);
    let end = HwpChar::InlineCtrl {
        code: 4,
        payload: vec![0; 12],
    };
    line.chars.insert(4, end);
    assert_eq!(line.chars[5], HwpChar::Text('.'));
    assert_eq!(page_gap(&mut linked, index, &mut fonts), expected);
}

/// The number goes on across a change of style, with or without a field around its first part
/// (#1009): a 12 pt `12` and a 10 pt `.5` still put the separator at the stop, in the saved gap
/// and in the preview. A style change after a word ends the search as before.
#[test]
fn a_style_change_inside_a_number_keeps_the_separator_at_the_stop() {
    /// Where the separator is drawn, before any gap is saved.
    fn dot_x(doc: &Document, fonts: &mut FontStore) -> f32 {
        let list =
            hwp_render::layout::layout_document(doc, fonts, &mut RenderIssueAccumulator::new());
        list.pages[0]
            .items
            .iter()
            .find_map(|item| match item {
                hwp_render::display::Item::Glyphs { x, run, .. } => {
                    let dot = run.text.find('.')?;
                    Some(x + run.glyphs[..dot].iter().map(|g| g.x_advance).sum::<f32>())
                }
                _ => None,
            })
            .expect("the separator is drawn")
    }
    let mut fonts = FontStore::new();
    let mut line = |text: &str, styled: bool, field: bool| {
        let (mut doc, index) = page_line(b"body", 3, 100, &[], text, "");
        let mut large = doc.header.char_shapes[0].clone();
        large.base_size = 1200;
        doc.header.char_shapes[0].base_size = 1000;
        let id = hwp_model::CharShapeId(doc.header.char_shapes.len() as u16);
        doc.header.char_shapes.push(large);
        let para = &mut doc.sections[0].paragraphs[1];
        let mut dot = 1 + text.find('.').unwrap();
        if field {
            let start = anchor(para, 3, Control::Generic(generic(*b"%hlk")));
            para.chars.insert(1, start);
            let end = HwpChar::InlineCtrl {
                code: 4,
                payload: vec![0; 12],
            };
            para.chars.insert(dot + 1, end);
            dot += 2;
        }
        para.char_shape_runs = vec![(0, id)];
        if styled {
            let at = para.chars[..dot].iter().map(HwpChar::wchar_width).sum();
            para.char_shape_runs.push((at, hwp_model::CharShapeId(0)));
        }
        let preview = dot_x(&doc, &mut fonts);
        (page_gap(&mut doc, index, &mut fonts), preview)
    };
    let (gap, preview) = line("12.5", false, false);
    for field in [false, true] {
        let (styled_gap, styled_preview) = line("12.5", true, field);
        assert_eq!(styled_gap, gap, "saved gap, field: {field}");
        assert!(
            (styled_preview - preview).abs() < 0.01,
            "preview, field: {field}: {styled_preview} != {preview}"
        );
    }
    let (word_gap, _) = line("ab.5", true, false);
    let (whole_gap, _) = line("ab.5", false, false);
    assert!(word_gap < whole_gap, "{word_gap} {whole_gap}");
}

#[test]
fn centered_tab_looks_only_at_text_on_its_cached_line() {
    let mut doc = body(2);
    doc.header.tab_stops[0].items[0].pos = 39_685;
    let line = &mut doc.sections[0].paragraphs[0];
    line.chars
        .extend("ab ".repeat(100).chars().map(HwpChar::Text));
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let para = &doc.sections[0].paragraphs[0];
    assert!(para.line_segs.len() > 1, "the tab segment must wrap");
    let expected = leader_width(&doc, &mut fonts);
    check(para, expected, 2);
}

#[test]
fn overflowing_equation_reflow_keeps_tab_gaps_in_source_order() {
    // The overwide second line sends the entire body paragraph through
    // reflow. The last tab must still get its own (short equation) gap.
    // These advances are the renderer's, not Hangul equation metrics.
    let mut doc = body(1);
    let para = &mut doc.sections[0].paragraphs[0];
    for script in ["x+".repeat(160) + "y", "x+y".into()] {
        let mut equation = generic(*b"eqed");
        equation.equation = Some(Box::new(hwp_model::Equation {
            script,
            inline: true,
            width: 0,
            height: 0,
            ..hwp_model::Equation::authored()
        }));
        let ch = anchor(para, 11, Control::Generic(equation));
        para.chars.extend([HwpChar::CharCtrl(10), tab(), ch]);
    }
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let gaps: Vec<u32> = display
        .pages
        .iter()
        .flat_map(|page| &page.items)
        .filter_map(|item| match item {
            Item::Path {
                commands,
                stroke: Some(stroke),
                ..
            } if !stroke.dash.is_empty() => match commands.as_slice() {
                [PathCmd::MoveTo(x, y), PathCmd::LineTo(end, y2)] if y == y2 => {
                    Some(((end - x) * 100.0).round() as u32)
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(gaps.len(), 3, "one leader for each tab");
    assert!(
        gaps[1] < gaps[2],
        "the overwide equation must consume the available gap"
    );
    let entries = payloads(&doc.sections[0].paragraphs[0]);
    assert_eq!(entries.len(), gaps.len());
    for i in [1, 2] {
        let width = u32::from_le_bytes(entries[i][..4].try_into().unwrap());
        assert!(
            width.abs_diff(gaps[i]) <= 1,
            "reflow tab {i}: stored {width}, drawn {}",
            gaps[i]
        );
    }
}

fn left_tab_equation_and_right_tab() -> Document {
    let mut doc = body(0);
    // Only the second stop draws a leader. Its left end includes the
    // equation and the intervening text, neither of which ends at a stop.
    let stops = &mut doc.header.tab_stops[0].items;
    stops[0].fill = 0;
    stops.push(TabItem {
        pos: 36_000,
        kind: 1,
        fill: 3,
    });
    let para = &mut doc.sections[0].paragraphs[0];
    let mut equation = generic(*b"eqed");
    equation.equation = Some(Box::new(hwp_model::Equation {
        script: "x+y".into(),
        inline: true,
        width: 0,
        height: 0,
        ..hwp_model::Equation::authored()
    }));
    let ch = anchor(para, 11, Control::Generic(equation));
    let first = para.chars.iter().position(|c| *c == tab()).unwrap();
    para.chars.insert(first + 1, ch);
    para.chars.push(tab());
    doc
}

#[test]
fn next_tab_uses_the_pen_after_a_left_tab_and_unsized_equation() {
    let mut doc = left_tab_equation_and_right_tab();
    doc.sections[0].paragraphs[0].chars.push(HwpChar::Text('B'));
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let para = &doc.sections[0].paragraphs[0];
    assert_eq!(para.line_segs.len(), 1);
    let drawn = (leader_width(&doc, &mut fonts) * 100.0).round() as u32;
    let stored = u32::from_le_bytes(payloads(para)[1][..4].try_into().unwrap());
    assert!(
        stored.abs_diff(drawn) <= 1,
        "tab after equation: stored {stored}, drawn {drawn}"
    );
}

#[test]
fn next_tab_after_equation_reserves_one_em_for_a_plain_page_number() {
    let mut empty = left_tab_equation_and_right_tab();
    let mut numbered = empty.clone();
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut empty, &mut fonts, &mut RenderIssueAccumulator::new());
    let gap = (leader_width(&empty, &mut fonts) * 100.0).round() as u32;

    // Keep the actual starting pen but reserve one em, even on page 100.
    numbered.header.properties.start_numbers[0] = 100;
    let em = numbered.header.char_shapes[0].base_size as u32;
    let para = &mut numbered.sections[0].paragraphs[0];
    para.char_shape_runs
        .push((para.wchar_len(), hwp_model::CharShapeId(0)));
    let number = anchor(para, 18, Control::Generic(generic(*b"atno")));
    para.chars.push(number);
    lineseg::synthesize_linesegs(
        &mut numbered,
        &mut fonts,
        &mut RenderIssueAccumulator::new(),
    );
    let stored = u32::from_le_bytes(
        payloads(&numbered.sections[0].paragraphs[0])[1][..4]
            .try_into()
            .unwrap(),
    );
    assert!(
        (stored + em).abs_diff(gap) <= 1,
        "numbered tab after equation: stored {stored}, em {em}, empty gap {gap}"
    );
}

#[test]
fn third_tab_uses_the_drawn_gap_when_an_equation_skips_a_stop() {
    let mut doc = body(0);
    doc.header.tab_stops[0].items = [(10_000, 0), (20_000, 0), (40_000, 1)]
        .map(|(pos, kind)| TabItem { pos, kind, fill: 3 })
        .to_vec();
    let para = &mut doc.sections[0].paragraphs[0];
    // Leave room beyond the 400 pt stop and the following grid interval.
    let Control::SectionDef(section) = &mut para.controls[0] else {
        panic!("expected the body section definition");
    };
    section.page.as_mut().unwrap().width.0 = 75_000;
    let first = para.chars.iter().position(|c| *c == tab()).unwrap();
    para.chars.truncate(first + 1);
    let mut equation = generic(*b"eqed");
    equation.equation = Some(Box::new(hwp_model::Equation {
        script: "x+".repeat(12) + "y",
        inline: true,
        width: 0,
        height: 0,
        ..hwp_model::Equation::authored()
    }));
    let ch = anchor(para, 11, Control::Generic(equation));
    para.chars
        .extend([ch, tab(), HwpChar::Text('B'), tab(), HwpChar::Text('C')]);
    let mut fonts = FontStore::new();
    lineseg::synthesize_linesegs(&mut doc, &mut fonts, &mut RenderIssueAccumulator::new());
    let display = layout_document(&doc, &mut fonts, &mut RenderIssueAccumulator::new());
    // The second tab reaches the right stop. The third has no leader on
    // the default grid, so read its gap between the two placed labels.
    let label = |text: &str| {
        display
            .pages
            .iter()
            .flat_map(|p| &p.items)
            .find_map(|item| match item {
                Item::Glyphs { x, y, run } if run.text == text => Some((*x, *y, run.width_pt)),
                _ => None,
            })
            .expect("placed label")
    };
    let (x, y, width) = label("B");
    let (next_x, next_y, _) = label("C");
    assert_eq!(y, next_y, "the labels must share a line");
    let drawn = ((next_x - x - width) * 100.0).round() as u32;
    let entries = payloads(&doc.sections[0].paragraphs[0]);
    let stored = u32::from_le_bytes(entries[2][..4].try_into().unwrap());
    assert!(
        stored.abs_diff(drawn) <= 1,
        "third tab after a skipped stop: stored {stored}, drawn {drawn}"
    );
    assert_eq!(
        &entries[1][4..6],
        &[3, 2],
        "second tab reached the right stop"
    );
    assert_eq!(
        &entries[2][4..6],
        &[0, 1],
        "third tab reached the default grid"
    );
}
