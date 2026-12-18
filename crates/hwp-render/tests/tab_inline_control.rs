//! Check cached HWP5 tab advances against the renderer's leader endpoints (#902).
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
