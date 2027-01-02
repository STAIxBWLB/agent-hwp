//! Rendering smoke tests.
//!
//! Pixel golden comparisons depend on font availability (CI font pinning is M7).
//! These tests check structural invariants: page count and dimensions, dark pixels
//! in the text region, and white pixels outside the body.

use std::path::PathBuf;

use hwp_render::{RenderOptions, render_document, render_document_pages};

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel)
}

#[path = "../../hwp-cli/tests/common/fixture_skip.rs"]
mod fixture_skip;
#[path = "support/font.rs"]
mod font;
#[path = "../../hwp-cli/tests/common/temp_path.rs"]
mod temp_path;

/// Fixture documents are not in the repository (local only - fixtures/README.md), so a missing
/// one is skipped, and the skip is counted (#275).
#[track_caller]
fn fixture_or_skip(rel: &str) -> Option<PathBuf> {
    let p = fixture(rel);
    (!fixture_skip::fixture_missing(&p)).then_some(p)
}

/// [`fixture_or_skip`] for a ground-truth set fixtures/README.md lists as not currently held
/// (multicol, equation): still counted, but `HWP_REQUIRE_FIXTURES=1` does not fail it.
#[track_caller]
fn optional_fixture_or_skip(rel: &str) -> Option<PathBuf> {
    let p = fixture(rel);
    (!fixture_skip::optional_fixture_missing(&p)).then_some(p)
}

/// Count dark pixels representing text.
fn dark_pixels(pixmap: &tiny_skia::Pixmap) -> usize {
    pixmap
        .pixels()
        .iter()
        .filter(|p| p.red() < 128 && p.green() < 128 && p.blue() < 128)
        .count()
}

#[test]
fn selected_page_render_reports_total_without_rasterizing_other_pages() {
    let mut doc = hwp_convert::from_markdown("첫 쪽\n\n둘째 쪽\n\n셋째 쪽\n");
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[2].header.break_type |= 0x04;
    let out = render_document_pages(
        &doc,
        &RenderOptions {
            dpi: 36.0,
            font_dirs: Vec::new(),
        },
        Some(&[2]),
    )
    .unwrap();
    assert_eq!(out.total_pages, 3);
    assert_eq!(out.pages.len(), 1);
}

#[test]
fn hello_world_렌더() {
    let Some(path) = fixture_or_skip("hwp5/hello_world.hwp") else {
        return;
    };
    let doc = hwp5::read_document(&path).unwrap().document;
    let out = render_document(
        &doc,
        &RenderOptions {
            dpi: 96.0,
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(out.pages.len(), 1);
    let page = &out.pages[0];
    // A4 @96dpi: 59528/7200*96 ≈ 793.7 → 794
    assert_eq!(page.width(), 794);
    assert_eq!(page.height(), 1123);

    // Verify that "Hello World!" was drawn when any system font is available.
    let dark = dark_pixels(page);
    assert!(dark > 100, "텍스트 픽셀이 너무 적음: {dark}");

    // The margin outside the body must stay white: check the top-left corner.
    let corner = page.pixel(5, 5).unwrap();
    assert_eq!(
        (corner.red(), corner.green(), corner.blue()),
        (255, 255, 255)
    );
}

#[test]
fn hwpx_폴백_렌더() {
    // Most minimal.hwpx paragraphs have no line segments; exercise fallback layout.
    let Some(path) = fixture_or_skip("hwpx/minimal.hwpx") else {
        return;
    };
    let doc = hwpx::read_document(&path).unwrap().document;
    let out = render_document(&doc, &RenderOptions::default()).unwrap();
    assert_eq!(out.pages.len(), 1);
    assert!(
        dark_pixels(&out.pages[0]) > 500,
        "세 문단이 모두 그려져야 한다"
    );
}

#[test]
fn 다단_2단_렌더() {
    // The genuine multicol.hwp/.hwpx fixtures contain two-column Korean body text.
    // Column transitions must yield three pages rather than five, with both columns side by side.
    for rel in ["hwp5/multicol.hwp", "hwpx/multicol.hwpx"] {
        let Some(path) = optional_fixture_or_skip(rel) else {
            continue;
        };
        let doc = if rel.ends_with(".hwp") {
            hwp5::read_document(&path).unwrap().document
        } else {
            hwpx::read_document(&path).unwrap().document
        };
        let out = render_document(
            &doc,
            &RenderOptions {
                dpi: 96.0,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            out.pages.len(),
            3,
            "{rel}: 2단이면 3쪽(단 넘김≠페이지 넘김)"
        );
        // Both halves of page 1 must contain dark pixels, showing adjacent columns.
        let p = &out.pages[0];
        let (w, hh) = (p.width(), p.height());
        let dark_in = |x0: u32, x1: u32| {
            let mut n = 0usize;
            for y in 0..hh {
                for x in x0..x1 {
                    if p.pixel(x, y).unwrap().red() < 128 {
                        n += 1;
                    }
                }
            }
            n
        };
        assert!(dark_in(0, w / 2) > 500, "{rel}: 좌 단 내용 부족");
        assert!(dark_in(w / 2, w) > 500, "{rel}: 우 단 내용 부족");
    }
}

#[test]
fn 표_렌더() {
    let Some(path) = fixture_or_skip("hwp5/work_report.hwp") else {
        return;
    };
    let doc = hwp5::read_document(&path).unwrap().document;
    let out = render_document(&doc, &RenderOptions::default()).unwrap();
    assert_eq!(out.pages.len(), 1);
    let page = &out.pages[0];

    // Table borders and cell text must provide enough dark pixels.
    assert!(
        dark_pixels(page) > 5_000,
        "표 선·텍스트: {}",
        dark_pixels(page)
    );

    // Tables and headers/footers are supported; only one text box remains unsupported.
    let skipped: Vec<_> = out
        .report
        .issues
        .iter()
        .filter(|issue| issue.code == hwp_render::RenderIssueCode::UnsupportedControlOmitted)
        .collect();
    assert!(
        skipped.iter().all(|issue| issue.count == 1),
        "표/머리말이 미지원으로 집계됨: {skipped:?}"
    );
}

/// Synthesized multipage body caches must reset v_pos on each page (page-relative).
/// Accumulating across a section can exceed the page body height, unlike genuine caches,
/// and make Hangul report corruption (commit 29014b0).
/// Exercise pagination without fonts, using one line per paragraph.
#[test]
fn 멀티페이지_lineseg_페이지_상대_v_pos() {
    let md: String = (1..=120)
        .map(|i| format!("{i}번째 문단입니다. 페이지를 넘기기 위한 본문.\n\n"))
        .collect();
    let mut doc = hwp_convert::from_markdown(&md);

    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    let content_h = page.height.0 - page.margin_top.0 - page.margin_bottom.0;

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);

    let vs: Vec<i32> = doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|p| p.line_segs.iter().map(|s| s.v_pos))
        .collect();

    assert!(
        vs.len() >= 120,
        "문단마다 줄 배치가 합성되어야: {}",
        vs.len()
    );
    let maxv = *vs.iter().max().unwrap();
    assert!(
        maxv <= content_h,
        "모든 v_pos 는 페이지 본문 높이({content_h}) 이내여야 한다(페이지 상대) — 최댓값 {maxv}"
    );
    let resets = vs.windows(2).filter(|w| w[1] < w[0]).count();
    assert!(
        resets >= 1,
        "한 페이지를 넘기는 문서는 v_pos 리셋이 있어야 한다 — 리셋 {resets}회"
    );
}

/// Hancom-saved linesegs declare boundaries with bit0 (first line of a page)
/// and bit1 (first line of a column). Flags must win when they conflict with
/// the v_pos-reset heuristic.
#[test]
fn lineseg_flags가_v_pos_휴리스틱에_우선() {
    let mut doc = hwp_convert::from_markdown("첫 문단\n\n둘째 문단\n\n셋째 문단\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);

    // Keep v_pos monotonic to disable the heuristic and put bit0 only on the
    // second paragraph.
    for (i, p) in doc.sections[0].paragraphs.iter_mut().enumerate() {
        assert_eq!(p.line_segs.len(), 1, "문단당 1줄 가정");
        p.line_segs[0].v_pos = (i as i32) * 2000;
        p.line_segs[0].flags = if i == 1 { 0x0006_0001 } else { 0x0006_0000 };
    }

    let out = render_document(
        &doc,
        &RenderOptions {
            dpi: 36.0,
            font_dirs: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(
        out.pages.len(),
        2,
        "flags bit0(페이지 첫 줄)은 v_pos 증가와 무관하게 페이지를 넘겨야 한다"
    );
}

#[test]
fn authoritative_page_flags_preserve_an_empty_page_without_a_leading_page() {
    let mut doc = hwp_convert::from_markdown("first\n\nblank\n\nthird\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);

    assert_eq!(doc.sections[0].paragraphs.len(), 3);
    doc.sections[0].paragraphs[1].chars = vec![hwp_model::HwpChar::CharCtrl(
        hwp_model::ctrl_char::PARA_BREAK,
    )];
    for paragraph in &mut doc.sections[0].paragraphs {
        assert_eq!(paragraph.line_segs.len(), 1);
        paragraph.line_segs[0].v_pos = 0;
        paragraph.line_segs[0].flags = 0x0006_0001;
    }

    let out = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert_eq!(
        out.pages.len(),
        3,
        "the initial bit0 must not add a leading page"
    );
    assert!(!out.pages[0].items.is_empty());
    assert_eq!(
        out.pages[1].items.len(),
        0,
        "the empty flow band must survive"
    );
}

#[test]
fn authoritative_column_flags_preserve_an_empty_first_column() {
    use hwp_model::{ColumnDef, Control, GenericControl, HwpChar};

    let mut doc = hwp_convert::from_markdown("blank\n\nright column\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);

    assert_eq!(doc.sections[0].paragraphs.len(), 2);
    doc.sections[0].paragraphs[0].chars = vec![HwpChar::CharCtrl(hwp_model::ctrl_char::PARA_BREAK)];
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"cold",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: Some(ColumnDef {
                count: 2,
                kind: 0,
                direction: 0,
                same_width: true,
                gap: 1000,
                widths: Vec::new(),
                gaps: Vec::new(),
                divider: None,
            }),
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));
    for paragraph in &mut doc.sections[0].paragraphs {
        assert_eq!(paragraph.line_segs.len(), 1);
        paragraph.line_segs[0].v_pos = 0;
        paragraph.line_segs[0].flags = 0x0006_0002;
    }

    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert_eq!(list.pages.len(), 1);
    let page = &list.pages[0];
    assert!(page.items.iter().any(|item| matches!(
        item,
        hwp_render::display::Item::Glyphs { x, .. } if *x > page.width_pt / 2.0
    )));
    assert!(!page.items.iter().any(|item| matches!(
        item,
        hwp_render::display::Item::Glyphs { x, .. } if *x < page.width_pt / 2.0
    )));
}

/// Expand HWPX container children relative to container_box into Item::Path.
/// Do not report supported container geometry as unsupported_control_omitted.
#[test]
fn hwpx_container_children_render_at_container_origin() {
    use hwp_model::{ContainerBox, Control, GenericControl, ShapeGeom, ShapeKind};

    let mut doc = hwp_convert::from_markdown("container host paragraph\n");
    let shape = |kind, x, y, w, h| ShapeGeom {
        placement: None,
        kind,
        x,
        y,
        w,
        h,
        points: Vec::new(),
        fill: 0xFFFF_FFFF,
        fill_gradient: None,
        border_color: 0,
        border_width: 40,
        round_ratio: 0,
        border_style: 0,
        arrow_start: 0,
        arrow_end: 0,
        anchored: false,
        description: None,
        image_fill_dropped: false,
        text_margins: None,
        text_vert_align: None,
    };
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"cont",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![
                shape(ShapeKind::Rect, 1000, 2000, 5000, 3000),
                shape(ShapeKind::Ellipse, 3000, 4000, 2000, 1000),
            ],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: Some(ContainerBox {
                x: 10000,
                y: 20000,
                w: 6000,
                h: 2400,
                anchored: false,
                skipped_objects: 0,
                text_boxes: Vec::new(),
                text_owners: Vec::new(),
                authored: false,
                description: None,
            }),
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    // Both child shapes must become Paths translated by the container origin (10000, 20000).
    // The rectangle at (11000, 22000) HWPUNIT begins with MoveTo(110.0, 220.0) pt.
    let page = &list.pages[0];
    let rect_path = page.items.iter().find_map(|item| match item {
        hwp_render::display::Item::Path { commands, .. } => commands.first(),
        _ => None,
    });
    assert!(
        matches!(
            rect_path,
            Some(hwp_render::display::PathCmd::MoveTo(px, py))
                if (*px - 110.0).abs() < 0.01 && (*py - 220.0).abs() < 0.01
        ),
        "컨테이너 자식 rect가 원점 기준 절대좌표로 전개돼야 한다: {rect_path:?}"
    );
    let path_count = page
        .items
        .iter()
        .filter(|item| matches!(item, hwp_render::display::Item::Path { .. }))
        .count();
    assert!(path_count >= 2, "자식 도형 2개가 Path로 나와야 한다");
    let report = warns.finish();
    assert!(
        report
            .issues
            .iter()
            .all(|issue| issue.code != hwp_render::RenderIssueCode::UnsupportedControlOmitted),
        "container는 unsupported_control_omitted 대상이 아니다: {:?}",
        report.issues
    );

    // Coordinates a file may state but no page can hold must not overflow (#879).
    let text = hwp_convert::from_markdown("a\n").sections.remove(0);
    let Some(Control::Generic(group)) = doc.sections[0].paragraphs[0].controls.last_mut() else {
        panic!("group control");
    };
    group.gso_shapes = vec![
        shape(ShapeKind::Polygon, i32::MAX, i32::MAX, 5000, 3000),
        shape(ShapeKind::Arc, i32::MAX, i32::MAX, 5000, 3000),
    ];
    for child in &mut group.gso_shapes {
        child.points = vec![(i32::MAX, i32::MAX), (0, 0), (5000, 3000)];
    }
    let frame = group.container_box.as_mut().expect("container box");
    (frame.x, frame.y) = (i32::MAX, i32::MAX);
    frame.text_boxes = vec![Some([i32::MAX, i32::MAX, 5000, 3000])];
    group.paragraph_lists = vec![hwp_model::ParagraphList {
        header_data: Vec::new(),
        paragraphs: text.paragraphs,
    }];
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert!(!list.pages.is_empty());
}

/// An unparsed visible container child (skipped_objects > 0) must produce a typed
/// UnsupportedControlOmitted loss.
#[test]
fn hwpx_container_skipped_objects_raise_typed_loss() {
    use hwp_model::{ContainerBox, Control, GenericControl};

    let mut doc = hwp_convert::from_markdown("container host paragraph\n");
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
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
            container_box: Some(ContainerBox {
                x: 10000,
                y: 20000,
                w: 6000,
                h: 2400,
                anchored: false,
                skipped_objects: 2,
                text_boxes: Vec::new(),
                text_owners: Vec::new(),
                authored: false,
                description: None,
            }),
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);
    let _list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let report = warns.finish();
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::UnsupportedControlOmitted),
        "skipped_objects > 0이면 typed loss가 있어야 한다: {:?}",
        report.issues
    );
}

/// Lay out each child-owned subList in its shape text box, not the outer container.
/// The two shapes must therefore produce different text y positions.
#[test]
fn hwpx_container_child_text_layout_in_owning_boxes() {
    use hwp_model::{ContainerBox, Control, GenericControl, ParagraphList};

    let mut doc = hwp_convert::from_markdown("container host paragraph\n");
    let para_of = |text: &str| {
        hwp_convert::from_markdown(text)
            .sections
            .remove(0)
            .paragraphs
            .remove(0)
    };
    let list_of = |text: &str| ParagraphList {
        header_data: Vec::new(),
        paragraphs: vec![para_of(text)],
    };
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"cont",
            data: Vec::new(),
            paragraph_lists: vec![list_of("첫째 도형 텍스트\n"), list_of("둘째 도형 텍스트\n")],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: Some(ContainerBox {
                x: 10000,
                y: 10000,
                w: 8000,
                h: 6000,
                anchored: false,
                skipped_objects: 0,
                // The first list belongs to box (0, 0), the second to box (0, 4000).
                text_boxes: vec![Some([0, 0, 4000, 2000]), Some([0, 4000, 4000, 2000])],
                text_owners: Vec::new(),
                authored: false,
                description: None,
            }),
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    let y_of = |needle: &str| {
        list.pages[0].items.iter().find_map(|item| match item {
            hwp_render::display::Item::Glyphs { y, run, .. } if run.text.contains(needle) => {
                Some(*y)
            }
            _ => None,
        })
    };
    let (Some(y1), Some(y2)) = (y_of("첫째 도형"), y_of("둘째 도형")) else {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 글리프 미생성");
        return;
    };
    // The boxes are offset 0pt and 40pt from the container origin at y=100pt.
    assert!(
        (y1 - 100.0).abs() < 1.0,
        "첫째 텍스트는 첫째 상자(y=100pt)에: {y1}"
    );
    assert!(
        (y2 - 140.0).abs() < 1.0,
        "둘째 텍스트는 둘째 상자(y=140pt)에: {y2}"
    );
}

/// Serialized paragraph spacing must contribute half its value to synthesized v_pos.
/// G1 (#540/#570) establishes this for plain single-line body paragraphs.
/// from_markdown assigns headings raw spacing_top=600 and spacing_bottom=300.
#[test]
fn 문단_간격이_v_pos에_반영() {
    let mut doc = hwp_convert::from_markdown("# 제목\n\n본문 문단.\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);

    let paras = &doc.sections[0].paragraphs;
    let h = &paras[0].line_segs[0]; // Heading, one line.
    let b = &paras[1].line_segs[0]; // Body, one line.
    // The gap is heading advance plus half the serialized bottom spacing (300 / 2).
    let heading_advance = h.line_height + h.line_spacing;
    assert_eq!(
        h.v_pos,
        600 / 2,
        "plain section start retains half-unit top spacing"
    );
    assert_eq!(
        b.v_pos - h.v_pos,
        heading_advance + 300 / 2,
        "body gap must include half the serialized heading bottom spacing"
    );
}

#[test]
fn 빈_문서_렌더() {
    let Some(path) = fixture_or_skip("hwp5/bookmark.hwp") else {
        return;
    };
    let doc = hwp5::read_document(&path).unwrap().document;
    let out = render_document(&doc, &RenderOptions::default()).unwrap();
    assert_eq!(out.pages.len(), 1);
    assert_eq!(dark_pixels(&out.pages[0]), 0, "빈 문서는 흰 페이지");
}

/// Equation layout emits fraction bars as paths and scripts, radicals, and
/// symbols as glyphs. Fraction bars do not depend on font availability.
#[test]
fn 수식_조판_렌더() {
    use hwp_model::{Control, Equation, GenericControl};
    let mut doc = hwp_convert::from_markdown("수식:\n");
    let scripts = [
        "a over b",
        "x^2 + y_i",
        "sqrt {a+b}",
        "E=mc^2",
        "alpha + beta over 2",
    ];
    for (i, sc) in scripts.iter().enumerate() {
        doc.sections[0]
            .paragraphs
            .first_mut()
            .unwrap()
            .controls
            .push(Control::Generic(GenericControl {
                ctrl_id: *b"eqed",
                data: vec![],
                paragraph_lists: vec![],
                extras: vec![],
                raw_children: vec![],
                gso_shapes: vec![],
                equation: Some(Box::new(Equation {
                    script: sc.to_string(),
                    width: 12000,
                    height: 3500,
                    inline: false,
                    x: 8000,
                    y: 6000 + i as i32 * 5000,
                    ..Equation::default()
                })),
                column_def: None,
                caption: None,
                hwpx_raw_xml: None,
                chart: None,
                container_box: None,
            }));
    }
    let out = render_document(
        &doc,
        &RenderOptions {
            dpi: 120.0,
            ..Default::default()
        },
    )
    .unwrap();
    // Two `over` expressions produce at least two fraction paths plus glyph pixels.
    if std::env::var_os("HWP_EQ_PNG").is_some() {
        out.pages[0].save_png("/tmp/eq_test.png").ok();
    }
    assert!(
        dark_pixels(&out.pages[0]) > 200,
        "수식 글리프가 그려져야: {}",
        dark_pixels(&out.pages[0])
    );
}

/// Lay out genuine equation.hwp/.hwpx scripts (multiple lines, fractions, scripts, roots,
/// and Greek) in both formats: native eqed parsing and HWPX hp:equation capture.
/// Equivalent scripts should yield comparable ink coverage in both renderings.
#[test]
fn 수식_정답지_렌더() {
    let (Some(hp), Some(hx)) = (
        optional_fixture_or_skip("hwp5/equation.hwp"),
        optional_fixture_or_skip("hwpx/equation.hwpx"),
    ) else {
        return;
    };
    let d5 = hwp5::read_document(&hp).unwrap().document;
    let dx = hwpx::read_document(&hx).unwrap().document;
    let opt = RenderOptions {
        dpi: 120.0,
        ..Default::default()
    };
    let (o5, ox) = (
        render_document(&d5, &opt).unwrap(),
        render_document(&dx, &opt).unwrap(),
    );
    let (p5, px) = (dark_pixels(&o5.pages[0]), dark_pixels(&ox.pages[0]));
    assert!(p5 > 300, "hwp5 수식이 조판돼야(eqed 파싱): {p5}");
    assert!(px > 300, "hwpx 수식이 조판돼야: {px}");
    // The same script should produce ink counts within a factor of two.
    let ratio = p5.max(px) as f32 / p5.min(px).max(1) as f32;
    assert!(
        ratio < 2.0,
        "hwp5({p5})/hwpx({px}) 조판 불일치: 비 {ratio:.1}"
    );
}

/// Linked multicolumn text boxes in annual_report page 5 ("At a Glance") flow left to right.
/// Baselines must stay above the page bottom to catch drift and clipping regressions.
/// Body text must also reach the right column near x=300pt. Font-independent geometry
/// comes from cached v_pos and text-box positions.
#[test]
fn 글상자_연결_다단_배치() {
    let Some(path) = fixture_or_skip("hwp5/annual_report.hwp") else {
        return;
    };
    let doc = hwp5::read_document(&path).unwrap().document;
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert!(
        list.pages.len() >= 5,
        "annual_report 는 5쪽 이상: {}",
        list.pages.len()
    );

    let page = &list.pages[4]; // Page 5, indexed from zero.
    let glyphs: Vec<(f32, f32)> = page
        .items
        .iter()
        .filter_map(|it| match it {
            hwp_render::display::Item::Glyphs { x, y, .. } => Some((*x, *y)),
            _ => None,
        })
        .collect();
    assert!(!glyphs.is_empty(), "5쪽에 글자가 있어야 한다");

    // (1) No vertical overflow.
    let max_y = glyphs.iter().map(|(_, y)| *y).fold(0.0_f32, f32::max);
    assert!(
        max_y <= page.height_pt,
        "5쪽 글자 베이스라인({max_y:.1}pt)이 페이지 하단({:.1}pt)을 넘음 — 글상자 드리프트",
        page.height_pt
    );

    // (2) Linked text boxes place body text in the right column.
    let right_col = glyphs
        .iter()
        .any(|(x, y)| (280.0..330.0).contains(x) && (200.0..800.0).contains(y));
    assert!(
        right_col,
        "오른쪽 단(x≈300pt)에 본문이 없음 — 다단 글상자 미배치"
    );
}

/// The annual_report lines, rectangles, ellipses, arcs and polygons must produce Item::Path,
/// rather than unsupported-control omissions. The ring-chart page must include CubicTo
/// curves from ellipses/arcs. Geometry and matrices make these assertions font-independent.
#[test]
fn 도형_렌더_경로_생성() {
    use hwp_render::display::{Item, PathCmd};
    let Some(path) = fixture_or_skip("hwp5/annual_report.hwp") else {
        return;
    };
    let doc = hwp5::read_document(&path).unwrap().document;
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    let paths = list
        .pages
        .iter()
        .flat_map(|p| &p.items)
        .filter(|i| matches!(i, Item::Path { .. }))
        .count();
    // Invisible text-box frames are excluded; roughly 80 visible shapes remain.
    assert!(
        paths > 50,
        "도형 경로가 너무 적음: {paths} (선·사각형·타원 등 미렌더)"
    );

    // The ring-chart page must contain CubicTo curves from ellipses/arcs.
    let has_curve = list.pages.iter().flat_map(|p| &p.items).any(|i| {
        matches!(i, Item::Path { commands, .. }
            if commands.iter().any(|c| matches!(c, PathCmd::CubicTo(..))))
    });
    assert!(has_curve, "타원/호 유래 곡선 경로가 없음 (파이/원 미렌더)");

    // Shapes must no longer be counted as unsupported controls.
    let warn_report = warns.finish();
    let skipped = warn_report
        .issues
        .iter()
        .filter(|issue| issue.code == hwp_render::RenderIssueCode::UnsupportedControlOmitted)
        .count();
    assert_eq!(
        skipped, 0,
        "아직 미지원으로 집계되는 도형이 있음: {warn_report:?}"
    );
}

/// Backends must render a real gradient rather than a flat-color approximation.
/// Use a synthetic DisplayList because no shape fixture is held.
#[test]
fn 그러데이션_채움_백엔드() {
    use hwp_render::display::{DisplayList, Fill, Gradient, Item, PageList, PathCmd};
    let page = PageList {
        width_pt: 100.0,
        height_pt: 100.0,
        items: vec![Item::Path {
            commands: vec![
                PathCmd::MoveTo(10.0, 10.0),
                PathCmd::LineTo(90.0, 10.0),
                PathCmd::LineTo(90.0, 90.0),
                PathCmd::LineTo(10.0, 90.0),
                PathCmd::Close,
            ],
            fill: Some(Fill::Gradient(Gradient {
                radial: false,
                angle_deg: 0.0,                                      // Horizontal.
                stops: vec![(0.0, 0x0000_00FF), (1.0, 0x00FF_0000)], // Red to blue.
            })),
            stroke: None,
            rule: hwp_render::display::FillRule::NonZero,
        }],
    };
    let list = DisplayList { pages: vec![page] };

    // SVG must define a linearGradient and refer to its URL.
    let svg = hwp_render::svg::render_svg(&list).remove(0);
    assert!(svg.contains("<linearGradient"), "SVG 그러데이션 정의 없음");
    assert!(svg.contains("url(#grad0)"), "SVG fill url 참조 없음");

    // PNG left (red) and right (blue) must differ for a real gradient.
    let pngs = hwp_render::png::render_png(&list, 96.0).unwrap();
    let px = &pngs[0];
    let mid = px.height() / 2;
    let left = px.pixel(20, mid).unwrap();
    let right = px.pixel(px.width() - 20, mid).unwrap();
    assert!(
        left.red() > right.red() && left.blue() < right.blue(),
        "좌측은 빨강, 우측은 파랑이어야 — 좌({},{}) 우({},{})",
        left.red(),
        left.blue(),
        right.red(),
        right.blue()
    );

    // The ramp must span the path at any resolution: 288 dpi is 4 pixels a point (#879).
    let px = &hwp_render::png::render_png(&list, 288.0).unwrap()[0];
    for (x_pt, blue) in [(30, 64), (50, 128), (70, 191)] {
        let got = px.pixel(x_pt * 4, 200).unwrap().blue();
        assert!(
            got.abs_diff(blue) <= 3,
            "blue at {x_pt}pt: {got}, not {blue}"
        );
    }
}

/// GG-7: a synthetic display list verifies hatch rendering in all three backends.
#[test]
fn 무늬_채움_백엔드() {
    use hwp_render::display::{DisplayList, Fill, Item, PageList, PathCmd};
    let rect = || {
        vec![
            PathCmd::MoveTo(10.0, 10.0),
            PathCmd::LineTo(90.0, 10.0),
            PathCmd::LineTo(90.0, 90.0),
            PathCmd::LineTo(10.0, 90.0),
            PathCmd::Close,
        ]
    };
    let page = PageList {
        width_pt: 100.0,
        height_pt: 100.0,
        items: vec![Item::Path {
            commands: rect(),
            fill: Some(Fill::Hatch {
                fg: 0x0000_00FF, // Red hatch.
                bg: 0x00FF_FFFF, // White background in COLORREF BGR order.
                style: 1,        // Horizontal hatch.
            }),
            stroke: None,
            rule: hwp_render::display::FillRule::NonZero,
        }],
    };
    let list = DisplayList { pages: vec![page] };

    // SVG defines a pattern and references it by URL.
    let svg = hwp_render::svg::render_svg(&list).remove(0);
    assert!(svg.contains("<pattern"), "SVG 패턴 정의 없음: {svg}");
    assert!(
        svg.contains("url(#hatch0)"),
        "SVG fill url 참조 없음: {svg}"
    );

    // PNG contains both red hatch lines and a white background.
    let pngs = hwp_render::png::render_png(&list, 96.0).unwrap();
    let px = &pngs[0];
    let col = 50; // A column inside the fill region.
    let mut min_r = 255u8;
    let mut max_r = 0u8;
    for y in 15..115 {
        let p = px.pixel(col, y).unwrap();
        min_r = min_r.min(p.red());
        max_r = max_r.max(p.red());
    }
    assert!(max_r > 200, "배경(흰) 존재: max_r={max_r}");
    // Red hatch lines have low green and blue channels.
    let dark_rows = (15..115)
        .filter(|&y| {
            let p = px.pixel(col, y).unwrap();
            p.red() > 150 && p.green() < 150
        })
        .count();
    assert!(dark_rows >= 2, "가로 무늬 선 존재: {dark_rows}행");

    // PDF renders without panic and includes more than a simple rectangle fill.
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    let pdf = hwp_render::pdf::render_pdf(&list, &mut issues).unwrap();
    assert!(pdf.len() > 500, "PDF 생성: {}B", pdf.len());
}

/// GG-15: verifies that flip, rotation, crop, and brightness alter rendered pixels.
#[test]
fn 이미지_변환_보정_백엔드() {
    use hwp_render::display::{DisplayList, Item, PageList};
    use std::sync::Arc;

    // A 4x2 PNG has a red left half, blue right half, and 300x150 HWPUNIT natural size.
    let png_bytes = {
        let mut img = image::RgbaImage::new(4, 2);
        for y in 0..2 {
            for x in 0..4 {
                img.put_pixel(
                    x,
                    y,
                    if x < 2 {
                        image::Rgba([255, 0, 0, 255])
                    } else {
                        image::Rgba([0, 0, 255, 255])
                    },
                );
            }
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        buf.into_inner()
    };

    let render = |img: Item| -> tiny_skia::Pixmap {
        let list = DisplayList {
            pages: vec![PageList {
                width_pt: 120.0,
                height_pt: 70.0,
                items: vec![img],
            }],
        };
        hwp_render::png::render_png(&list, 96.0).unwrap().remove(0)
    };
    let base = |crop, flip, rotation_deg, brightness, contrast| Item::Image {
        x: 10.0,
        y: 10.0,
        w: 100.0,
        h: 50.0,
        data: Arc::new(png_bytes.clone()),
        crop,
        flip,
        rotation_deg,
        brightness,
        contrast,
    };
    // At 96 dpi, 1 pt = 4/3 px, placing the box near x=13..147 and y=13..80.
    let left_px = |px: &tiny_skia::Pixmap| px.pixel(20, 40).unwrap();
    let right_px = |px: &tiny_skia::Pixmap| px.pixel(140, 40).unwrap();

    // Baseline: red on the left and blue on the right.
    let px = render(base(None, 0, 0.0, 0, 0));
    assert!(left_px(&px).red() > 200 && right_px(&px).blue() > 200);

    // Horizontal flip: blue on the left and red on the right.
    let px = render(base(None, 1, 0.0, 0, 0));
    assert!(
        left_px(&px).blue() > 200 && right_px(&px).red() > 200,
        "가로 뒤집기: 좌={:?} 우={:?}",
        left_px(&px),
        right_px(&px)
    );

    // Clockwise 90-degree rotation moves the red left half to the top.
    let px = render(base(None, 0, 90.0, 0, 0));
    let top = px.pixel(80, 16).unwrap();
    let bottom = px.pixel(80, 76).unwrap();
    assert!(
        top.red() > 150 && bottom.blue() > 150,
        "90° 회전: 상={:?} 하={:?}",
        top,
        bottom
    );

    // Cropping to the left half fills the destination with red.
    let px = render(base(Some([0.0, 0.0, 150.0, 150.0]), 0, 0.0, 0, 0));
    assert!(
        right_px(&px).red() > 200,
        "자른 영역이 박스를 채움: {:?}",
        right_px(&px)
    );

    // Brightness +50 raises the green channel of red pixels.
    let px = render(base(None, 0, 0.0, 50, 0));
    let l = left_px(&px);
    assert!(l.red() > 200 && l.green() > 80, "밝기 보정: {l:?}");

    // SVG represents rotation with a matrix and crop with a clipPath.
    let list = DisplayList {
        pages: vec![PageList {
            width_pt: 120.0,
            height_pt: 70.0,
            items: vec![base(Some([0.0, 0.0, 150.0, 150.0]), 1, 30.0, 0, 0)],
        }],
    };
    let svg = hwp_render::svg::render_svg(&list).remove(0);
    assert!(
        svg.contains("transform=\"matrix("),
        "SVG 회전/뒤집기: {svg}"
    );
    assert!(svg.contains("<clipPath"), "SVG 자르기 클립: {svg}");
    // Zero adjustment preserves direct embedding without re-encoding.
    assert!(svg.contains("data:image/png;base64,"), "SVG 임베드: {svg}");

    // SVG brightness uses the PNG re-encoding path.
    let list = DisplayList {
        pages: vec![PageList {
            width_pt: 120.0,
            height_pt: 70.0,
            items: vec![base(None, 0, 0.0, 50, 0)],
        }],
    };
    let svg = hwp_render::svg::render_svg(&list).remove(0);
    assert!(
        svg.contains("data:image/png;base64,"),
        "SVG 재인코드: {svg}"
    );

    // PDF handles rotation, crop, and adjustment together without panic.
    let list = DisplayList {
        pages: vec![PageList {
            width_pt: 120.0,
            height_pt: 70.0,
            items: vec![base(Some([0.0, 0.0, 150.0, 150.0]), 2, 45.0, 10, 10)],
        }],
    };
    let mut issues = hwp_render::RenderIssueAccumulator::new();
    let pdf = hwp_render::pdf::render_pdf(&list, &mut issues).unwrap();
    assert!(pdf.len() > 300, "PDF 생성: {}B", pdf.len());
}

/// GC-8 hanging indent: the first line starts to the left of later lines.
/// Use fallback layout: this synthetic paragraph has no caches and wraps greedily.
/// Compare glyph x positions by line in DisplayList rather than using a pixel golden.
#[test]
fn 내어쓰기_첫줄이_왼쪽() {
    use hwp_render::display::Item;
    // One paragraph long enough to wrap across several lines.
    let mut doc = hwp_convert::from_markdown(&"가".repeat(400));
    // Set 60pt left margin and -40pt hanging indent; IR margins store twice HWPUNIT.
    let psid = doc.sections[0].paragraphs[0].para_shape.0 as usize;
    doc.header.para_shapes[psid].margin_left = 12000; // /200 = 60pt
    doc.header.para_shapes[psid].indent = -8000; // /200 = -40pt hanging indent.

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    // Collect glyphs as (baseline y, x).
    let glyphs: Vec<(f32, f32)> = list.pages[0]
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Glyphs { x, y, .. } => Some((*y, *x)),
            _ => None,
        })
        .collect();
    assert!(glyphs.len() >= 2, "여러 줄로 줄바꿈돼야: {}", glyphs.len());

    let min_y = glyphs.iter().map(|(y, _)| *y).fold(f32::INFINITY, f32::min);
    // Minimum x on the first line, identified by min_y.
    let first_x = glyphs
        .iter()
        .filter(|(y, _)| (*y - min_y).abs() < 0.5)
        .map(|(_, x)| *x)
        .fold(f32::INFINITY, f32::min);
    // Minimum x on later lines.
    let rest_x = glyphs
        .iter()
        .filter(|(y, _)| *y > min_y + 0.5)
        .map(|(_, x)| *x)
        .fold(f32::INFINITY, f32::min);
    assert!(rest_x.is_finite(), "둘째 줄이 있어야 한다(줄바꿈 발생)");
    assert!(
        first_x < rest_x - 1.0,
        "내어쓰기: 첫 줄 x({first_x:.1})이 나머지 줄 x({rest_x:.1})보다 왼쪽이어야"
    );
}

/// GC-9: a paragraph background spanning pages must emit a Rect fragment on each page.
/// Build multipage synthetic line segments instead of omitting the whole background.
/// Verify the fill-color Rect on both pages through DisplayList.
#[test]
fn 페이지_걸친_문단배경_조각() {
    use hwp_model::BorderFill;
    use hwp_render::display::{Item, PageList};

    // A paragraph long enough to span multiple pages.
    let mut doc = hwp_convert::from_markdown(&"가".repeat(4000));

    // Add a visible border fill and reference its one-based ID from the first paragraph shape.
    let fill_color = 0x00FF_EEDDu32;
    doc.header.border_fills.push(BorderFill {
        bg_color: Some(fill_color),
        fill_type: 1,
        ..BorderFill::default()
    });
    let bf_id = doc.header.border_fills.len() as u16;
    let psid = doc.sections[0].paragraphs[0].para_shape.0 as usize;
    doc.header.para_shapes[psid].border_fill_id = bf_id;

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    assert!(
        list.pages.len() >= 2,
        "문단이 페이지를 걸쳐야 한다: {}쪽",
        list.pages.len()
    );
    let has_bg = |p: &PageList| {
        p.items
            .iter()
            .any(|it| matches!(it, Item::Rect { fill, .. } if *fill == fill_color))
    };
    assert!(
        has_bg(&list.pages[0]),
        "1쪽에 배경 조각(Rect)이 있어야 한다"
    );
    assert!(
        has_bg(&list.pages[1]),
        "2쪽에도 배경 조각(Rect)이 있어야 한다 — 페이지 걸친 배경 통째 생략 금지"
    );
}

/// Inject genuine BF#7 (four solid black 0.4mm borders) into PAGE_BORDER_FILL BOTH.
/// Paper-relative gaps of 1417 (about 5mm) must inset four Lines from the paper edges.
/// Colors, widths and positions must match, behind text at the beginning of the item list.
/// Border ID 1 (no border) and an absent PAGE_BORDER record must emit nothing.
#[test]
fn 쪽_테두리_렌더() {
    use hwp_model::{BorderFill, BorderLine, Control, Document};
    use hwp_render::display::{Item, PageList, PathCmd};

    // Synthesize 14 bytes: attr u32, four gap u16 values (left/right/top/bottom), border ID u16.
    fn raw(attr: u32, gap: [u16; 4], id: u16) -> Vec<u8> {
        let mut v = Vec::with_capacity(14);
        v.extend_from_slice(&attr.to_le_bytes());
        for g in gap {
            v.extend_from_slice(&g.to_le_bytes());
        }
        v.extend_from_slice(&id.to_le_bytes());
        v
    }

    // Inject BOTH into the first SectionDef page_border_fills_raw (BOTH/EVEN/ODD order).
    fn inject(doc: &mut Document, data: Vec<u8>) {
        for para in &mut doc.sections[0].paragraphs {
            for c in &mut para.controls {
                if let Control::SectionDef(sd) = c {
                    sd.page_border_fills_raw.push(data);
                    return;
                }
            }
        }
        panic!("SectionDef 없음 — from_markdown 구조 변경?");
    }

    fn lines(page: &PageList) -> Vec<(f32, f32, f32, f32, u32, f32)> {
        page.items
            .iter()
            .flat_map(|it| match it {
                Item::Path {
                    commands,
                    stroke: Some(stroke),
                    ..
                } => match commands.as_slice() {
                    [PathCmd::MoveTo(x1, y1), PathCmd::LineTo(x2, y2)] => {
                        vec![(*x1, *y1, *x2, *y2, stroke.color, stroke.width)]
                    }
                    [
                        PathCmd::MoveTo(x1, y1),
                        PathCmd::LineTo(x2, y2),
                        PathCmd::LineTo(x3, y3),
                        PathCmd::LineTo(x4, y4),
                        PathCmd::Close,
                    ] => vec![
                        (*x1, *y1, *x2, *y2, stroke.color, stroke.width),
                        (*x2, *y2, *x3, *y3, stroke.color, stroke.width),
                        (*x3, *y3, *x4, *y4, stroke.color, stroke.width),
                        (*x4, *y4, *x1, *y1, stroke.color, stroke.width),
                    ],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            })
            .collect()
    }

    fn layout(doc: &Document) -> hwp_render::display::DisplayList {
        let mut store = hwp_render::FontStore::new();
        let mut warns = hwp_render::RenderIssueAccumulator::new();
        hwp_render::layout::layout_document(doc, &mut store, &mut warns)
    }

    // Default from_markdown A4 paper: 595.28 x 841.86 pt.
    const PAPER_W: f32 = 595.28;
    const PAPER_H: f32 = 841.86;
    const GAP_PT: f32 = 14.17; // 1417 HWPUNIT ≈ 5mm
    // Convert 0.4mm (width index 6) to points.
    let expect_w = 0.4 * 72.0 / 25.4;

    // Border fill ID 7 (index 6) is solid black 0.4mm on all sides; ID 1 has no border.
    let real_border = BorderFill {
        sides: [BorderLine {
            line_type: 1,
            width: 6,
            color: 0,
        }; 4],
        ..BorderFill::default()
    };

    // (A) BOTH with ID 7 emits four Lines inset by the specified paper-relative gap.
    {
        let mut doc = hwp_convert::from_markdown("본문 한 줄.\n");
        while doc.header.border_fills.len() < 6 {
            doc.header.border_fills.push(BorderFill::default());
        }
        doc.header.border_fills.push(real_border.clone());
        inject(&mut doc, raw(1, [1417; 4], 7)); // Attribute bit 0 = 1 means paper-relative.

        let list = layout(&doc);
        let page = &list.pages[0];
        let ls = lines(page);
        assert_eq!(ls.len(), 4, "4변(전 변 실선)이 그려져야: {}", ls.len());

        // The joined rectangle is prepended so it paints behind text.
        assert!(matches!(page.items.first(), Some(Item::Path { .. })));

        // Colors and widths.
        for &(_, _, _, _, color, width) in &ls {
            assert_eq!(color, 0, "테두리 색은 검정(0)");
            assert!((width - expect_w).abs() < 0.01, "굵기 {width} ≠ {expect_w}");
        }

        // The rectangle is inset from each paper edge by the gap.
        let minx = ls.iter().map(|l| l.0.min(l.2)).fold(f32::MAX, f32::min);
        let maxx = ls.iter().map(|l| l.0.max(l.2)).fold(f32::MIN, f32::max);
        let miny = ls.iter().map(|l| l.1.min(l.3)).fold(f32::MAX, f32::min);
        let maxy = ls.iter().map(|l| l.1.max(l.3)).fold(f32::MIN, f32::max);
        assert!((minx - GAP_PT).abs() < 0.1, "좌변 안쪽 gap: {minx}");
        assert!((miny - GAP_PT).abs() < 0.1, "상변 안쪽 gap: {miny}");
        assert!(
            (PAPER_W - maxx - GAP_PT).abs() < 0.1,
            "우변 안쪽 gap: {}",
            PAPER_W - maxx
        );
        assert!(
            (PAPER_H - maxy - GAP_PT).abs() < 0.1,
            "하변 안쪽 gap: {}",
            PAPER_H - maxy
        );
        // Each side must be horizontal or vertical.
        for &(x1, y1, x2, y2, ..) in &ls {
            let axis = (x1 - x2).abs() < 0.01 || (y1 - y2).abs() < 0.01;
            assert!(axis, "변은 축 정렬이어야: ({x1},{y1})-({x2},{y2})");
        }
    }

    // (B) Border ID 1 has no borders and must emit nothing.
    {
        let mut doc = hwp_convert::from_markdown("본문.\n");
        inject(&mut doc, raw(1, [1417; 4], 1));
        let list = layout(&doc);
        assert!(
            lines(&list.pages[0]).is_empty(),
            "id=1(무테두리)은 쪽 테두리를 그리지 않아야 한다"
        );
    }

    // (C) No PAGE_BORDER_FILL keeps the original rendering unchanged.
    {
        let doc = hwp_convert::from_markdown("본문.\n");
        let list = layout(&doc);
        assert!(
            lines(&list.pages[0]).is_empty(),
            "PAGE_BORDER_FILL 없는 기본 문서는 쪽 테두리 무출력"
        );
    }
}

/// List (bullet) paragraph: the hanging-indent space belongs to the marker and
/// lives inside the text area, so the marker sits at the paragraph's left edge
/// and the first line's text clears it. Hangul places the marker at `left`, never
/// left of the paragraph, which is what the oracle raster shows.
/// Depth 1 uses the ladder rung `□` (#125). Glyph presence depends on font
/// availability (AGENTS.md CI rule) — skip if none.
#[test]
fn 목록_마커_내어쓰기_배치() {
    use hwp_render::display::Item;
    let doc = hwp_convert::from_markdown("- 항목입니다\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let glyphs: Vec<(f32, &str)> = list.pages[0]
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Glyphs { x, run, .. } => Some((*x, run.text.as_str())),
            _ => None,
        })
        .collect();
    if glyphs.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 — 글리프 미생성");
        return;
    }
    let Some(marker_x) = glyphs
        .iter()
        .find(|(_, t)| t.contains('□'))
        .map(|(x, _)| *x)
    else {
        eprintln!("스킵: 사용 가능한 폰트에 □(U+25A1) 글리프 없음");
        return;
    };
    let text_x = glyphs
        .iter()
        .find(|(_, t)| t.contains('항'))
        .map(|(x, _)| *x)
        .expect("본문 첫 글자 글리프가 있어야");
    // ParaShape: margin_left=2000 (10pt), indent=-2000 (10pt hanging). Body left =
    // the from_markdown default page margin 8504HU = 85.04pt, so left = that + 10pt.
    let body_left = 85.04_f32;
    let left = body_left + 10.0;
    let hang = 10.0_f32;
    assert!(
        (marker_x - left).abs() < 0.5,
        "marker belongs at the paragraph left edge ({left}): {marker_x}"
    );
    assert!(
        text_x >= left + hang - 0.5,
        "first-line text must clear the hanging space ({}): {text_x}",
        left + hang
    );
}

/// A hanging indent shifts a cached line's text right, so the alignment shift and
/// the wrap width must be measured against the width left after the indent. Doing
/// it against the full segment pushed right-aligned and wrapped lines one hanging
/// width past the paragraph's right edge.
/// Glyph presence depends on font availability (AGENTS.md CI rule) — skip if none.
#[test]
fn 내어쓰기_문단의_줄은_우변을_넘지_않는다() {
    use hwp_model::{ParaShape, ParaShapeId};
    use hwp_render::display::Item;

    let body: String = "내어쓰기 문단의 오른쪽 끝을 확인하기 위한 긴 본문입니다. ".repeat(6);
    let mut doc = hwp_convert::from_markdown(&format!("{body}\n"));
    doc.header.para_shapes.push(ParaShape {
        attr1: 2 << 2, // Right alignment.
        indent: -2000, // 10pt hanging indent.
        ..ParaShape::default()
    });
    let shape = ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
    for para in &mut doc.sections[0].paragraphs {
        para.para_shape = shape;
    }

    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    let right_edge = (page.width.0 - page.margin_right.0) as f32 / 100.0;

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    hwp_render::lineseg::synthesize_linesegs(&mut doc, &mut store, &mut warns);
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    let mut lines = 0usize;
    let mut worst = f32::NEG_INFINITY;
    for item in &list.pages[0].items {
        if let Item::Glyphs { x, run, .. } = item {
            lines += 1;
            worst = worst.max(x + run.width_pt);
        }
    }
    if lines == 0 {
        eprintln!("스킵: 사용 가능한 폰트 없음 — 글리프 미생성");
        return;
    }
    assert!(
        worst <= right_edge + 0.5,
        "내어쓰기 줄이 본문 우변({right_edge})을 넘었다: {worst}"
    );
}

#[test]
fn 개요_번호_마커_렌더() {
    use hwp_model::{ParaShape, ParaShapeId, Paragraph};
    let mut doc = hwp_convert::from_markdown("첫째\n\n둘째\n\n셋째\n");
    // Add outline paragraph shapes for levels 1 and 2 and attach them to paragraphs.
    let base = doc.header.para_shapes.len() as u16;
    doc.header.para_shapes.push(ParaShape {
        attr1: (1 << 23) | (1 << 25),
        ..ParaShape::default()
    });
    doc.header.para_shapes.push(ParaShape {
        attr1: (1 << 23) | (2 << 25),
        ..ParaShape::default()
    });
    doc.sections[0].paragraphs[0].para_shape = ParaShapeId(base);
    doc.sections[0].paragraphs[1].para_shape = ParaShapeId(base);
    doc.sections[0].paragraphs[2].para_shape = ParaShapeId(base + 1);
    doc.sections[0].paragraphs.insert(
        0,
        Paragraph {
            para_shape: ParaShapeId(base),
            ..Paragraph::default()
        },
    );

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let texts = page_texts(&list.pages[0]);
    if texts.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 — 글리프 미생성");
        return;
    }
    assert!(texts.contains(&"1."), "개요 수준1 마커: {texts:?}");
    assert!(texts.contains(&"2."), "개요 수준1 두 번째 마커: {texts:?}");
    assert!(texts.contains(&"가."), "개요 수준2 마커: {texts:?}");
}

#[test]
fn 글상자_내부_개요_번호_마커_렌더() {
    use hwp_model::{
        Control, GenericControl, ParaShape, ParaShapeId, ParagraphList, ShapeGeom, ShapeKind,
    };

    let mut doc = hwp_convert::from_markdown("anchor\n");
    let outline_shape = doc.header.para_shapes.len() as u16;
    doc.header.para_shapes.push(ParaShape {
        attr1: (1 << 23) | (1 << 25),
        ..ParaShape::default()
    });
    let mut inner = hwp_convert::from_markdown("inside\n")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    inner.para_shape = ParaShapeId(outline_shape);
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists: vec![ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![inner],
            }],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![ShapeGeom {
                placement: None,
                kind: ShapeKind::Rect,
                x: 0,
                y: 0,
                w: 20_000,
                h: 5_000,
                points: Vec::new(),
                fill: 0xFFFF_FFFF,
                fill_gradient: None,
                border_color: 0xFFFF_FFFF,
                border_width: 0,
                round_ratio: 0,
                border_style: 0,
                arrow_start: 0,
                arrow_end: 0,
                anchored: true,
                description: None,
                image_fill_dropped: false,
                text_margins: None,
                text_vert_align: None,
            }],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let texts = page_texts(&list.pages[0]);
    if texts.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 글리프 미생성");
        return;
    }
    assert!(texts.contains(&"1."), "글상자 내부 개요 마커: {texts:?}");
}

/// Issue #255 / GG-26 (04.1-06-geometry-diagnosis.md group A3 page 1): a non-anchored
/// `Generic` shape's stored x/y is page-absolute at the top level but relative to the
/// *parent* shape's own origin when reached recursively - nested one level inside another
/// shape's own `paragraph_lists`. This is font-independent: neither shape carries text, so
/// no glyph shaping or font resolution is exercised.
#[test]
fn nested_non_anchored_shape_is_placed_at_parent_origin_plus_its_own_offset() {
    use hwp_model::{Control, GenericControl, ParagraphList, ShapeGeom, ShapeKind};

    let no_fill_no_border = |x: i32, y: i32, w: i32, h: i32| ShapeGeom {
        placement: None,
        kind: ShapeKind::Rect,
        x,
        y,
        w,
        h,
        points: Vec::new(),
        fill: 0xFFFF_FFFF,
        fill_gradient: None,
        border_color: 0xFFFF_FFFF,
        border_width: 0,
        round_ratio: 0,
        border_style: 0,
        arrow_start: 0,
        arrow_end: 0,
        anchored: false,
        description: None,
        image_fill_dropped: false,
        text_margins: None,
        text_vert_align: None,
    };

    // Inner shape (the A3-page-1 `id="25"` construct): stored at a small, deliberately
    // negative-y offset *relative to the outer shape's own origin* - a legitimate nested
    // coordinate, not itself out of range.
    let mut inner_shape = no_fill_no_border(500, -700, 1000, 500);
    inner_shape.border_width = 10; // Give it a stroke so `draw_ir_shapes` actually emits a Path.
    inner_shape.border_color = 0;

    let inner_para = hwp_model::Paragraph {
        controls: vec![Control::Generic(GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![inner_shape],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        })],
        ..hwp_model::Paragraph::default()
    };

    // Outer shape (the A3-page-1 `id="22"` attribution-box construct): a known,
    // non-anchored, page-absolute origin (100.0pt, 200.0pt). No fill/border of its own,
    // so it emits no Path and the test's single Path item is unambiguously the inner one.
    let outer_shape = no_fill_no_border(10_000, 20_000, 5_000, 3_000);

    let mut doc = hwp_convert::from_markdown("anchor\n");
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"rect",
            data: Vec::new(),
            paragraph_lists: vec![ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![inner_para],
            }],
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![outer_shape],
            equation: None,
            column_def: None,
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);

    let paths: Vec<_> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            hwp_render::display::Item::Path { commands, .. } => Some(commands.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        paths.len(),
        1,
        "only the bordered inner shape should draw a path: {paths:?}"
    );
    let hwp_render::display::PathCmd::MoveTo(x, y) = paths[0][0] else {
        panic!(
            "expected the inner shape's path to start with MoveTo: {:?}",
            paths[0][0]
        );
    };
    // Outer origin (100.0pt, 200.0pt) plus the inner shape's own relative offset
    // (5.0pt, -7.0pt) = (105.0pt, 193.0pt). The pre-fix renderer drew it at the raw
    // relative offset alone (5.0pt, -7.0pt), off the parent box and, in the real
    // document, off the page.
    assert!(
        (x - 105.0).abs() < 0.01 && (y - 193.0).abs() < 0.01,
        "nested non-anchored shape must be placed at the parent's own origin plus its \
         own relative offset, got ({x}, {y}), expected (105.0, 193.0)"
    );
}

fn generic_control(
    ctrl_id: [u8; 4],
    data: Vec<u8>,
    paragraph_lists: Vec<hwp_model::ParagraphList>,
) -> hwp_model::Control {
    hwp_model::Control::Generic(hwp_model::GenericControl {
        ctrl_id,
        data,
        paragraph_lists,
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

fn page_texts(page: &hwp_render::display::PageList) -> Vec<&str> {
    page.items
        .iter()
        .filter_map(|item| match item {
            hwp_render::display::Item::Glyphs { run, .. } => Some(run.text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn 쪽번호_시작_재시작_숨김() {
    let mut doc = hwp_convert::from_markdown_with(
        "첫 쪽\n\n둘째 쪽\n\n셋째 쪽\n",
        &hwp_convert::MarkdownImportOptions {
            base_dir: None,
            preset: Some(hwp_convert::OfficialPreset::Report),
            ..Default::default()
        },
    );
    doc.header.properties.start_numbers[0] = 3;
    let paras = &mut doc.sections[0].paragraphs;
    assert!(paras.len() >= 3);
    paras[1].header.break_type |= 0x04;
    let mut nwno = vec![0u8; 6];
    nwno[4..6].copy_from_slice(&10u16.to_le_bytes());
    paras[1]
        .controls
        .push(generic_control(*b"nwno", nwno, Vec::new()));
    paras[2].header.break_type |= 0x04;
    paras[2].controls.push(generic_control(
        *b"pghd",
        (1u32 << 5).to_le_bytes().to_vec(),
        Vec::new(),
    ));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let warnings = warnings.finish();
    if warnings
        .issues
        .iter()
        .any(|issue| issue.code == hwp_render::RenderIssueCode::PageNumberShapingOmitted)
    {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 쪽번호 글리프 미생성");
        return;
    }
    assert_eq!(list.pages.len(), 3);
    assert!(page_texts(&list.pages[0]).contains(&"- 3 -"));
    assert!(page_texts(&list.pages[1]).contains(&"- 10 -"));
    assert!(
        !page_texts(&list.pages[2])
            .iter()
            .any(|t| t.starts_with("- "))
    );
    assert!(
        warnings
            .issues
            .iter()
            .all(|issue| { issue.code != hwp_render::RenderIssueCode::UnsupportedControlOmitted }),
        "쪽번호 제어가 미지원으로 집계됨: {warnings:?}"
    );
}

#[test]
fn 머리말_atno는_페이지마다_현재_쪽번호로_치환() {
    let mut doc = hwp_convert::from_markdown("첫 쪽\n\n둘째 쪽\n\n셋째 쪽\n");
    doc.header.properties.start_numbers[0] = 5;
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[1].controls.push(generic_control(
        *b"pghd",
        (1u32 << 5).to_le_bytes().to_vec(),
        Vec::new(),
    ));
    doc.sections[0].paragraphs[2].header.break_type |= 0x04;

    let atno = generic_control(*b"atno", vec![0u8; 12], Vec::new());
    let header_para = hwp_model::Paragraph {
        chars: vec![hwp_model::HwpChar::ExtCtrl {
            code: 18,
            ctrl_id: *b"atno",
            payload: vec![0u8; 12],
            ctrl_index: Some(0),
        }],
        char_shape_runs: vec![(0, hwp_model::CharShapeId(0))],
        controls: vec![atno],
        ..hwp_model::Paragraph::default()
    };
    let header = generic_control(
        *b"head",
        vec![0u8; 8],
        vec![hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![header_para],
        }],
    );
    doc.sections[0].paragraphs[0].controls.push(header);

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let warnings = warnings.finish();
    if warnings.issues.iter().any(|issue| {
        matches!(
            issue.code,
            hwp_render::RenderIssueCode::ShapingFailed
                | hwp_render::RenderIssueCode::PageNumberShapingOmitted
        )
    }) {
        eprintln!("스킵: 사용 가능한 폰트 없음 - atno 글리프 미생성");
        return;
    }
    assert_eq!(list.pages.len(), 3);
    assert!(page_texts(&list.pages[0]).contains(&"5"));
    assert!(!page_texts(&list.pages[1]).contains(&"6"));
    assert!(page_texts(&list.pages[2]).contains(&"7"));
    assert!(
        warnings
            .issues
            .iter()
            .all(|issue| { issue.code != hwp_render::RenderIssueCode::UnsupportedControlOmitted }),
        "atno/head가 미지원으로 집계됨: {warnings:?}"
    );
}

// ---------- Table pagination (PDF parity PR 2) ----------

/// Builds a one-column table after `filler` empty paragraphs. Data and header
/// cells use distinct fills so the tests can identify their rectangles.
fn 표_분할_문서(
    attr: u32,
    rows: u16,
    row_h_pt: i32,
    header_rows: u16,
    treat_as_char: bool,
    filler: usize,
) -> hwp_model::Document {
    let mut doc = hwp_convert::from_markdown("앵커");
    // Account for converter-provided fills; BorderFillId is one-based.
    let fill_base = doc.header.border_fills.len() as u16;
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00C8_C8C8),
        ..Default::default()
    }); // fill_base + 1: data cells.
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x0055_5555),
        ..Default::default()
    }); // fill_base + 2: header cells.
    let cell = |row: u16, header: bool| hwp_model::Cell {
        list_attr: if header { 1 << 18 } else { 0 },
        col: 0,
        row,
        col_span: 1,
        row_span: 1,
        width: hwp_model::HwpUnit(5000),
        height: hwp_model::HwpUnit(row_h_pt * 100),
        margins: [0; 4],
        border_fill: hwp_model::BorderFillId(if header { fill_base + 2 } else { fill_base + 1 }),
        header_tail: Vec::new(),
        paragraphs: Vec::new(),
    };
    let table = hwp_model::Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: treat_as_char.then_some(hwp_model::GsoPlacement {
            treat_as_char: true,
            ..Default::default()
        }),
        attr,
        rows,
        cols: 1,
        cell_spacing: 0,
        // A table Hancom saved states its default padding, and a stated zero is
        // a zero (#893), so the fixture says the numbers instead of `[0; 4]`.
        inner_margins: hwp_model::control::DEFAULT_CELL_MARGINS,
        row_cell_counts: vec![1; rows as usize],
        border_fill: hwp_model::BorderFillId(fill_base + 1),
        table_tail: Vec::new(),
        cells: (0..rows).map(|r| cell(r, r < header_rows)).collect(),
        caption: None,
        extras: Vec::new(),
    };
    let anchor = &mut doc.sections[0].paragraphs[0];
    anchor.chars.clear(); // Empty paragraph: anchor the table at body top plus 16pt.
    anchor.controls.push(hwp_model::Control::Table(table));
    for _ in 0..filler {
        let mut p = doc.sections[0].paragraphs[0].clone();
        p.controls.clear();
        doc.sections[0].paragraphs.insert(0, p);
    }
    doc
}

/// Returns the body top and bottom in points, matching `layout.rs`.
fn 본문_기하(doc: &hwp_model::Document) -> (f32, f32) {
    let p = doc.sections[0].section_def().unwrap().page.unwrap();
    let h = p.height.0 as f32 / 100.0;
    let top = (p.margin_top.0 + p.margin_header.0) as f32 / 100.0;
    let bottom = h - (p.margin_bottom.0 + p.margin_footer.0) as f32 / 100.0;
    (top, bottom)
}

/// Returns page fill rectangles as `(y, h, fill)` tuples.
fn 채움_사각형(list: &hwp_render::display::DisplayList, page: usize) -> Vec<(f32, f32, u32)> {
    list.pages[page]
        .items
        .iter()
        .filter_map(|it| match it {
            hwp_render::display::Item::Rect { y, h, fill, .. } => Some((*y, *h, *fill)),
            _ => None,
        })
        .collect()
}

fn 표_레이아웃(
    doc: &hwp_model::Document,
) -> (
    hwp_render::display::DisplayList,
    hwp_render::RenderIssueReport,
) {
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(doc, &mut store, &mut warns);
    (list, warns.finish())
}

/// A stored row height is only a lower bound once the cell's own cache runs
/// past it: the cache is where Hancom drew the lines. Four paragraphs whose
/// cached `v_pos` all restart at 0 add up to 40pt of cached text in a row that
/// stores 20pt, so the row grows to hold them and nothing is reported as
/// overflow. A cache that fits its stored height while only the measurement
/// (an object, our own wrapping) exceeds it keeps the old contract, pinned by
/// `cell_paragraph_shift_is_clipped_at_the_cell_bottom`.
#[test]
fn 캐시가_저장_행높이를_넘으면_행이_캐시만큼_커진다() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(0, 1, 20, 0, false, 0);
    // Two characters fit the 50pt cell on one line, so the measurement agrees
    // with the cache and only the cache contradicts the stored height.
    let mut filler = hwp_convert::from_markdown("본문")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    filler.controls.clear();
    filler.line_segs = vec![hwp_model::LineSeg {
        text_start: 0,
        v_pos: 0,
        line_height: 1000,
        text_height: 900,
        baseline_gap: 800,
        line_spacing: 0,
        col_start: 0,
        seg_width: 4000,
        flags: 0x0006_0000,
    }];
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("표 앵커가 있어야");
    table.cells[0].paragraphs = vec![filler; 4];

    let (list, report) = 표_레이아웃(&doc);
    let heights: Vec<f32> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { h, .. } => Some(*h),
            _ => None,
        })
        .collect();
    // Default vertical cell margins are 141 HWPUNIT each (2.82pt together).
    assert!(
        heights.iter().any(|h| (h - 42.82).abs() < 0.5),
        "셀 배경은 캐시 4줄(40pt)+여백까지 커져야: {heights:?}"
    );
    let mut baselines: Vec<i32> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { y, .. } => Some((y * 100.0).round() as i32),
            _ => None,
        })
        .collect();
    baselines.sort_unstable();
    baselines.dedup();
    assert_eq!(
        baselines.len(),
        4,
        "네 문단이 서로 다른 높이에 그려져야: {baselines:?}"
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::TableCellContentOverflow),
        "커진 행 안의 내용은 넘침이 아니다: {:?}",
        report.issues
    );
}

/// A stored row height is only a lower bound once the cell's own cache runs
/// past it: an edit that re-synthesizes the cell keeps the pre-edit height
/// under a taller monotonic cache (#245). The row grows to the measured
/// content, every cached line is drawn and nothing is reported as overflow.
/// Geometry only: rect heights and distinct glyph baselines, no font metric.
#[test]
fn stale_stored_row_height_grows_to_a_monotonic_cache() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(0, 1, 20, 0, false, 0);
    // Five cached 10pt lines (v_pos 0..=4000) in a row that stores 20pt.
    셀_문단_설정(&mut doc, 0, vec![cached_cell_paragraph(5)]);

    let (list, report) = 표_레이아웃(&doc);
    // Default vertical cell margins are 141 HWPUNIT each (2.82pt together).
    let heights: Vec<f32> = 채움_사각형(&list, 0).iter().map(|(_, h, _)| *h).collect();
    assert!(
        heights.iter().any(|h| (h - 52.82).abs() < 0.5),
        "행은 캐시 5줄(50pt)+여백만큼 커져야: {heights:?}"
    );
    let mut baselines: Vec<i32> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { y, .. } => Some((y * 100.0).round() as i32),
            _ => None,
        })
        .collect();
    baselines.sort_unstable();
    baselines.dedup();
    assert_eq!(
        baselines.len(),
        5,
        "캐시 5줄이 모두 그려져야: {baselines:?}"
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::TableCellContentOverflow),
        "커진 행 안의 내용은 넘침이 아니다: {:?}",
        report.issues
    );
}

/// A cache that restarts `v_pos` is Hancom continuing the cell on a later page
/// (#233). Once the run before the restart proves the stored height wrong, the
/// row grows to the whole cached content and the continuation is drawn below
/// the first run, in document order, instead of being clipped.
#[test]
fn continuing_cache_grows_the_row_to_its_full_content() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(0, 2, 12, 0, false, 0);
    셀_문단_설정(
        &mut doc,
        0,
        vec![캐시_문단("가나", &[0, 1000]), 캐시_문단("다", &[0])],
    );
    셀_문단_설정(&mut doc, 1, vec![캐시_문단("라", &[0])]);

    let (list, report) = 표_레이아웃(&doc);
    let heights: Vec<f32> = 채움_사각형(&list, 0).iter().map(|(_, h, _)| *h).collect();
    assert!(
        heights.iter().any(|h| (h - 32.82).abs() < 0.5),
        "첫 행은 캐시 3줄(30pt)+여백까지 커져야: {heights:?}"
    );
    assert!(
        heights.iter().any(|h| (h - 12.0).abs() < 0.5),
        "둘째 행은 저장 높이 12pt를 유지해야: {heights:?}"
    );
    let 글자: Vec<(String, f32)> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { y, run, .. } => Some((run.text.clone(), *y)),
            _ => None,
        })
        .collect();
    let 위치 = |문자: &str| -> f32 {
        글자
            .iter()
            .find(|(text, _)| text.contains(문자))
            .map(|(_, y)| *y)
            .unwrap_or_else(|| panic!("{문자}는 그려져야: {글자:?}"))
    };
    let (가, 나, 다, 라) = (위치("가"), 위치("나"), 위치("다"), 위치("라"));
    assert!(
        가 < 나 && 나 < 다 && 다 < 라,
        "문서 순서대로 아래로: {가} {나} {다} {라}"
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::TableCellContentOverflow),
        "커진 행 안의 내용은 넘침이 아니다: {:?}",
        report.issues
    );
}

/// The restart may also sit inside one paragraph (a cell whose single
/// paragraph Hancom split across pages). Its second run follows the previous
/// line rather than being painted over the paragraph's first run.
#[test]
fn mid_paragraph_cache_restart_continues_below_the_previous_line() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(0, 1, 12, 0, false, 0);
    셀_문단_설정(
        &mut doc,
        0,
        vec![캐시_문단("가나다라", &[0, 1000, 0, 1000])],
    );

    let (list, report) = 표_레이아웃(&doc);
    let heights: Vec<f32> = 채움_사각형(&list, 0).iter().map(|(_, h, _)| *h).collect();
    assert!(
        heights.iter().any(|h| (h - 42.82).abs() < 0.5),
        "행은 두 조각 4줄(40pt)+여백까지 커져야: {heights:?}"
    );
    let mut baselines: Vec<i32> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { y, .. } => Some((y * 100.0).round() as i32),
            _ => None,
        })
        .collect();
    baselines.sort_unstable();
    baselines.dedup();
    assert_eq!(
        baselines.len(),
        4,
        "네 줄이 서로 다른 높이에 그려져야: {baselines:?}"
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::TableCellContentOverflow),
        "이어 그린 조각은 넘침이 아니다: {:?}",
        report.issues
    );
}

/// The edit-then-render shape of #245: a CELL table whose single row stores one
/// line while its re-synthesized cache holds a hundred. The grown row no longer
/// fits a page, so the table splits at cached line boundaries and every line is
/// drawn across the pages instead of the pre-edit page count being reported.
#[test]
fn stale_stored_row_height_splits_the_table_across_pages() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(2, 1, 20, 0, false, 0);
    셀_문단_설정(&mut doc, 0, vec![cached_cell_paragraph(100)]);

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert!(
        list.pages.len() > 1,
        "1000pt 캐시는 한 쪽에 들어가지 않으므로 쪽이 늘어야: {}",
        list.pages.len()
    );
    let mut lines = 0usize;
    for page in &list.pages {
        let mut baselines: Vec<i32> = page
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glyphs { y, .. } => Some((y * 100.0).round() as i32),
                _ => None,
            })
            .collect();
        baselines.sort_unstable();
        baselines.dedup();
        lines += baselines.len();
    }
    assert_eq!(lines, 100, "캐시 100줄이 쪽에 걸쳐 모두 그려져야");
}

/// One cached line is 10pt tall with an 8pt baseline gap, so a paragraph's
/// content bottom sits 2pt below its last baseline.
const 캐시_줄높이: i32 = 1000;
const 캐시_베이스라인_간격: i32 = 800;

/// Builds a one-row table whose single cell holds one paragraph per entry of
/// `paras`; each entry lists the cached `v_pos` of that paragraph's lines, one
/// character of text per line. An empty entry means a paragraph with no cached
/// line segments at all. `row_h_pt` is generous so overflow is never the
/// subject of the assertions.
fn 셀_문단_캐시_문서(row_h_pt: i32, paras: &[&[i32]]) -> hwp_model::Document {
    let mut doc = 표_분할_문서(0, 1, row_h_pt, 0, false, 0);
    let paragraphs: Vec<_> = paras
        .iter()
        .map(|v_positions| 캐시_문단("본문", v_positions))
        .collect();
    셀_문단_설정(&mut doc, 0, paragraphs);
    doc
}

/// One cached paragraph: `v_positions` are the cached `v_pos` of its lines,
/// one character of `text` per line.  An empty slice means a paragraph with no
/// cached line segments at all.
fn 캐시_문단(text: &str, v_positions: &[i32]) -> hwp_model::Paragraph {
    // The second paragraph, so the template carries no section/column control
    // characters and wchar index 0 is the first character of the text.
    let mut para = hwp_convert::from_markdown(&format!("앵커\n\n{text}"))
        .sections
        .remove(0)
        .paragraphs
        .remove(1);
    para.controls.clear();
    para.line_segs = v_positions
        .iter()
        .enumerate()
        .map(|(line, v_pos)| hwp_model::LineSeg {
            text_start: line as u32,
            v_pos: *v_pos,
            line_height: 캐시_줄높이,
            text_height: 900,
            baseline_gap: 캐시_베이스라인_간격,
            line_spacing: 0,
            col_start: 0,
            seg_width: 4000,
            flags: 0x0006_0000,
        })
        .collect();
    para
}

/// Replaces the paragraphs of one cell of the anchored table.
fn 셀_문단_설정(
    doc: &mut hwp_model::Document,
    cell_index: usize,
    paragraphs: Vec<hwp_model::Paragraph>,
) {
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("표 앵커가 있어야");
    table.cells[cell_index].paragraphs = paragraphs;
}

/// Vertical positions of the cell's glyph runs, in display-list order, with
/// consecutive duplicates collapsed so one line split into several runs counts
/// once. The anchor paragraph of `표_분할_문서` is empty, so every glyph on the
/// page belongs to the cell. Geometry only: no glyph shape, font metric or page
/// count is read.
fn 셀_글자_세로좌표(list: &hwp_render::display::DisplayList) -> Vec<f32> {
    let mut ys: Vec<f32> = Vec::new();
    for item in &list.pages[0].items {
        let hwp_render::display::Item::Glyphs { y, .. } = item else {
            continue;
        };
        if ys.last().is_some_and(|last| (last - y).abs() < 0.01) {
            continue;
        }
        ys.push(*y);
    }
    ys
}

/// Gaps between consecutive line positions, in points.
fn 줄_간격(ys: &[f32]) -> Vec<f32> {
    ys.windows(2).map(|w| w[1] - w[0]).collect()
}

/// #222: a cell whose paragraphs each cache their line at `v_pos: 0` (the
/// positions restart per paragraph instead of accumulating across the cell)
/// used to stack all four paragraphs on the same baseline, because the box
/// layout path fixes the paragraph origin for the whole cell and raised the
/// flow floor only in three special cases. The floor now advances at the end
/// of every paragraph, so the lines are distinct and ordered.
#[test]
fn cell_paragraphs_with_restarting_line_cache_do_not_overlap() {
    let doc = 셀_문단_캐시_문서(200, &[&[0], &[0], &[0], &[0]]);
    let (list, _) = 표_레이아웃(&doc);

    let ys = 셀_글자_세로좌표(&list);
    assert_eq!(
        ys.len(),
        4,
        "문단 4개는 서로 다른 줄 4개로 배치돼야: {ys:?}"
    );
    assert!(
        ys.windows(2).all(|w| w[1] > w[0]),
        "셀 문단은 순서대로 아래로 내려가야: {ys:?}"
    );
}

/// A paragraph pushed down by the flow floor keeps its own line spacing: the
/// whole paragraph moves by one offset instead of every line being clamped to
/// the floor, which would fold the paragraph onto a single baseline and
/// re-create the overlap of #222 inside the paragraph.
#[test]
fn cell_paragraph_pushed_below_the_floor_keeps_its_line_spacing() {
    let doc = 셀_문단_캐시_문서(200, &[&[0, 1000], &[0, 1000]]);
    let (list, _) = 표_레이아웃(&doc);

    let ys = 셀_글자_세로좌표(&list);
    assert_eq!(ys.len(), 4, "문단 2개 x 줄 2개: {ys:?}");
    let gaps = 줄_간격(&ys);
    assert!(
        gaps.iter().all(|gap| (gap - 10.0).abs() < 0.01),
        "줄 간격은 캐시 줄높이 10pt를 유지해야: {gaps:?} ({ys:?})"
    );
}

/// The floor raise is a lower bound, so it must not move a cell whose cached
/// positions accumulate across the cell - the convention genuine Hancom files
/// use. Covers cumulative positions with slack, positions that touch the
/// previous paragraph's content bottom exactly, a paragraph with no cached
/// lines at all, and a single-paragraph cell.
#[test]
fn well_formed_cell_line_caches_are_reproduced_exactly() {
    // Cumulative with slack: each paragraph starts 12pt below the previous one
    // while a line occupies 10pt, so the cache alone decides every position.
    let (list, _) = 표_레이아웃(&셀_문단_캐시_문서(
        200,
        &[&[0], &[1200], &[2400], &[3600]],
    ));
    let ys = 셀_글자_세로좌표(&list);
    assert_eq!(ys.len(), 4, "문단 4개: {ys:?}");
    let gaps = 줄_간격(&ys);
    assert!(
        gaps.iter().all(|gap| (gap - 12.0).abs() < 0.01),
        "캐시가 지정한 12pt 간격 그대로여야: {gaps:?}"
    );

    // Exactly touching: the second paragraph starts at the first one's content
    // bottom. The raise is a maximum, so it is neither pushed down nor pulled up.
    let (list, _) = 표_레이아웃(&셀_문단_캐시_문서(200, &[&[0], &[1000]]));
    let 맞닿은 = 셀_글자_세로좌표(&list);
    assert_eq!(맞닿은.len(), 2, "문단 2개: {맞닿은:?}");
    assert!(
        (맞닿은[1] - 맞닿은[0] - 10.0).abs() < 0.01,
        "맞닿은 문단은 캐시 자리 그대로: {맞닿은:?}"
    );

    // A paragraph with no cached line segments takes the measurement fallback.
    let (list, _) = 표_레이아웃(&셀_문단_캐시_문서(200, &[&[]]));
    assert!(
        !셀_글자_세로좌표(&list).is_empty(),
        "캐시 없는 문단도 폴백 경로로 글자가 배치돼야"
    );

    // A single-paragraph cell lands where a four-paragraph cell puts its first
    // paragraph: the raise only ever affects what comes after a paragraph.
    let (list, _) = 표_레이아웃(&셀_문단_캐시_문서(200, &[&[0]]));
    let 단일 = 셀_글자_세로좌표(&list);
    assert_eq!(단일.len(), 1, "문단 1개: {단일:?}");
    assert!(
        (단일[0] - ys[0]).abs() < 0.01,
        "단일 문단 좌표는 변하지 않아야: {단일:?} vs {ys:?}"
    );
}

/// A cell whose cache fits its stored row while the measured content does not:
/// two cached one-line paragraphs (20pt of cache, inside the 30pt row) around a
/// paragraph with no cache at all, which the fallback flow lays out at its own
/// height.  The stored height stays, so the row below must not be painted
/// over.  The floor raise moves the cache-less paragraph down inside the cell;
/// the third would land across the row boundary, so it is clipped at the cell
/// edge and the loss is reported.  Font independent: the assertions only
/// compare positions against the emitted row rectangles.
#[test]
fn cell_paragraph_shift_is_clipped_at_the_cell_bottom() {
    use hwp_render::display::Item;

    let mut doc = 표_분할_문서(0, 2, 30, 0, false, 0);
    셀_문단_설정(
        &mut doc,
        0,
        vec![
            캐시_문단("가", &[0]),
            캐시_문단("나", &[]),
            캐시_문단("다", &[0]),
        ],
    );
    셀_문단_설정(&mut doc, 1, vec![캐시_문단("라", &[0])]);

    let (list, report) = 표_레이아웃(&doc);
    let 셀_사각형: Vec<(f32, f32)> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect { y, h, .. } if (h - 30.0).abs() < 0.5 => Some((*y, *h)),
            _ => None,
        })
        .collect();
    assert_eq!(셀_사각형.len(), 2, "행 2개의 셀 배경: {셀_사각형:?}");
    let (윗행_위, 윗행_높이) = 셀_사각형[0];
    let 아랫행_위 = 셀_사각형[1].0;
    assert!(
        (아랫행_위 - (윗행_위 + 윗행_높이)).abs() < 0.5,
        "두 행은 맞닿아야: {셀_사각형:?}"
    );

    let 글자: Vec<(String, f32)> = list.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { y, run, .. } => Some((run.text.clone(), *y)),
            _ => None,
        })
        .collect();
    let 위치 = |문자: &str| -> Option<f32> {
        글자
            .iter()
            .find(|(text, _)| text.contains(문자))
            .map(|(_, y)| *y)
    };
    let 첫문단 = 위치("가").expect("첫 문단은 그려져야");
    let 둘째문단 = 위치("나").expect("둘째 문단은 셀 안에 들어가므로 그려져야");
    let 아랫행 = 위치("라").expect("아랫 행 문단은 그려져야");
    assert!(
        위치("다").is_none(),
        "셀을 벗어나는 셋째 문단은 잘려야: {글자:?}"
    );
    // A fallback (cache-less) line ends `0.4 * size` below its baseline
    // (`layout_box_para_iter`), 4pt for the 10pt char shape the template uses.
    let 폴백_줄_아래 = |baseline: f32| baseline + 4.0;
    assert!(
        첫문단 < 둘째문단 && 폴백_줄_아래(둘째문단) <= 아랫행_위 + 0.01,
        "밀린 문단도 윗행 안에 머물러야: {첫문단} {둘째문단} < {아랫행_위}"
    );
    assert!(
        아랫행 > 아랫행_위,
        "아랫 행 글자는 아랫 행 안에 있어야: {아랫행} vs {아랫행_위}"
    );
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::TableCellContentOverflow),
        "잘린 사실은 typed 이슈로 보고돼야"
    );
}

/// Genuine Hancom bytes. `report-tables.hwpx` holds 22 multi-paragraph cells;
/// 21 cache their positions cumulatively across the cell and are untouched by
/// the floor raise. The remaining one restarts its third paragraph at
/// `v_pos: 0`, and that paragraph used to be drawn exactly on top of the first
/// one (main), then 37pt below the row and past the page body bottom, then
/// clipped at the stored 15.65pt row (v0.17.0, #233).
///
/// The cell's first cached run (45 and 46, 44pt) already contradicts that
/// stored height, so the row grows to the whole cached content and the third
/// paragraph is drawn below the second, in document order, inside the body.
///
/// Lines are grouped by their vertical position and their text joined, because
/// a line is emitted as several glyph runs.
#[test]
fn report_tables_cell_paragraphs_keep_their_document_order() {
    use hwp_render::display::Item;

    let path = fixture("samples/report-tables.hwpx");
    let doc = hwpx::read_document(&path).unwrap().document;
    let (_, 본문_아래) = 본문_기하(&doc);
    let (list, _report) = 표_레이아웃(&doc);

    let mut lines: Vec<((usize, i32), String)> = Vec::new();
    for (page_index, page) in list.pages.iter().enumerate() {
        for item in &page.items {
            let Item::Glyphs { y, run, .. } = item else {
                continue;
            };
            let key = (page_index, (y * 100.0).round() as i32);
            match lines.iter_mut().find(|(seen, _)| *seen == key) {
                Some((_, text)) => text.push_str(&run.text),
                None => lines.push((key, run.text.clone())),
            }
        }
    }
    let 줄_위치 = |needle: &str| -> (usize, i32) {
        let hits: Vec<(usize, i32)> = lines
            .iter()
            .filter(|(_, text)| text.contains(needle))
            .map(|(key, _)| *key)
            .collect();
        assert_eq!(hits.len(), 1, "{needle}: 한 줄에만 있어야 {hits:?}");
        hits[0]
    };
    let 앞 = 줄_위치("문장 45");
    let 가운데 = 줄_위치("문장 46");
    let 뒤 = 줄_위치("문장 47");
    assert!(
        앞 < 가운데 && 가운데 < 뒤,
        "셀 문단은 문서 순서대로 아래로 내려가야: {앞:?} {가운데:?} {뒤:?}"
    );
    assert_eq!(앞.0, 뒤.0, "세 문단은 같은 쪽에 있어야");
    assert!(
        뒤.1 as f32 / 100.0 <= 본문_아래,
        "셀 글자는 본문 영역 안에 있어야: {뒤:?} vs {본문_아래}"
    );
}

/// Regime-A CELL tables use the cached line layout as the only trustworthy
/// internal page boundary.  This fixture keeps all assertions structural so
/// a font substitution cannot change the expected geometry.
#[test]
fn cached_cell_fragments_preserve_text_nested_object_and_continuation_borders() {
    // 650 pt fits on a fresh page, but the preceding paragraphs leave less
    // than the 600 pt cached text run on page 1. There is deliberately no
    // cached page flag/reset: the last fitting cached line boundary must be
    // selected from the actual remaining capacity.
    let mut doc = 표_분할_문서(2, 1, 650, 0, false, 8);
    let mut source = hwp_convert::from_markdown("x")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    let chars: Vec<_> = (0..60)
        .map(|index| hwp_model::HwpChar::Text(char::from(b'a' + (index % 26) as u8)))
        .collect();
    let line_segs: Vec<_> = (0..60)
        .map(|index| hwp_model::LineSeg {
            text_start: index,
            v_pos: index as i32 * 1000,
            line_height: 1000,
            text_height: 900,
            baseline_gap: 800,
            line_spacing: 0,
            col_start: 0,
            seg_width: 50000,
            flags: 0x0006_0000,
        })
        .collect();
    source.chars = chars.clone();
    source.line_segs = line_segs;
    source.controls.clear();

    let nested_fill = doc.header.border_fills.len() as u16 + 1;
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x0011_2233),
        ..Default::default()
    });
    let nested = hwp_model::Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: None,
        attr: 0,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: vec![1],
        border_fill: hwp_model::BorderFillId(nested_fill),
        table_tail: Vec::new(),
        cells: vec![hwp_model::Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: hwp_model::HwpUnit(1800),
            height: hwp_model::HwpUnit(1000),
            margins: [0; 4],
            border_fill: hwp_model::BorderFillId(nested_fill),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        }],
        caption: None,
        extras: Vec::new(),
    };
    source.controls.push(hwp_model::Control::Table(nested));

    let outer = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("outer table");
    outer.cells[0].height = hwp_model::HwpUnit(65000);
    outer.cells[0].paragraphs = vec![source];

    let (list, report) = 표_레이아웃(&doc);
    assert_eq!(
        list.pages.len(),
        2,
        "remaining-space line boundary creates one continuation page"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    let all_text =
        list.pages
            .iter()
            .flat_map(page_texts)
            .fold(String::new(), |mut text, fragment| {
                text.push_str(fragment);
                text
            });
    if all_text.is_empty() {
        eprintln!("skip text-order assertion: no usable font");
    } else {
        assert_eq!(all_text.matches("abcdefghijklmnopqrstuvwxyz").count(), 2);
        assert!(all_text.starts_with("abcdefghijklmnopqrstuvwxyz"));
    }
    let nested_rects = list
        .pages
        .iter()
        .flat_map(|page| page.items.iter())
        .filter(|item| {
            matches!(
                item,
                hwp_render::display::Item::Rect {
                    fill: 0x0011_2233,
                    ..
                }
            )
        })
        .count();
    assert_eq!(nested_rects, 1, "nested object must be emitted once");
    assert!(
        report
            .info
            .iter()
            .any(|issue| { issue.code == hwp_render::RenderIssueCode::TableSplitAcrossPages })
    );
    assert!(report.issues.iter().all(|issue| {
        issue.code != hwp_render::RenderIssueCode::TableCellFragmentationIncomplete
    }));
}

#[test]
fn cell_split_without_cached_boundary_is_incomplete() {
    let mut doc = 표_분할_문서(2, 1, 900, 0, false, 0);
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("outer table");
    table.cells[0].height = hwp_model::HwpUnit(90000);
    table.cells[0].paragraphs = vec![
        hwp_convert::from_markdown("uncached")
            .sections
            .remove(0)
            .paragraphs
            .remove(0),
    ];

    let (_list, report) = 표_레이아웃(&doc);
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.code == hwp_render::RenderIssueCode::TableCellFragmentationIncomplete)
        .expect("required CELL split must report missing cache");
    assert_eq!(issue.severity, hwp_render::RenderIssueSeverity::Incomplete);
    assert_eq!(issue.stage, hwp_render::RenderIssueStage::Layout);
}

/// A cell paragraph whose cached line layout places one character per 10 pt
/// line.  All assertions stay structural so a font substitution cannot
/// change the expected geometry.
fn cached_cell_paragraph(lines: usize) -> hwp_model::Paragraph {
    let mut para = hwp_convert::from_markdown("x")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    para.chars = (0..lines)
        .map(|index| hwp_model::HwpChar::Text(char::from(b'a' + (index % 26) as u8)))
        .collect();
    para.line_segs = (0..lines as u32)
        .map(|index| hwp_model::LineSeg {
            text_start: index,
            v_pos: index as i32 * 1000,
            line_height: 1000,
            text_height: 900,
            baseline_gap: 800,
            line_spacing: 0,
            col_start: 0,
            seg_width: 50000,
            flags: 0x0006_0000,
        })
        .collect();
    para.controls.clear();
    para
}

fn outer_table(doc: &mut hwp_model::Document) -> &mut hwp_model::Table {
    doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("outer table")
}

fn assert_no_fragment_issues(report: &hwp_render::RenderIssueReport) {
    assert!(
        report.issues.iter().all(|issue| {
            !matches!(
                issue.code,
                hwp_render::RenderIssueCode::TableCellFragmentationIncomplete
                    | hwp_render::RenderIssueCode::TableRowTooTallClipped
            )
        }),
        "over-height CELL row must split cleanly: {:?}",
        report.issues
    );
}

/// An over-height CELL row with cached line boundaries must paginate: the
/// text run splits at a cached boundary and the declared row-height remainder
/// becomes page-capacity continuation fragments.
#[test]
fn cached_cell_row_taller_than_body_splits_cleanly() {
    let mut doc = 표_분할_문서(2, 1, 900, 0, false, 0);
    let table = outer_table(&mut doc);
    table.cells[0].height = hwp_model::HwpUnit(90000);
    table.cells[0].paragraphs = vec![cached_cell_paragraph(80)];

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        2,
        "900 pt row over a smaller body paginates"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    let all_text =
        list.pages
            .iter()
            .flat_map(page_texts)
            .fold(String::new(), |mut text, fragment| {
                text.push_str(fragment);
                text
            });
    if all_text.is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        assert_eq!(
            all_text.chars().count(),
            80,
            "each cached line is emitted exactly once: {all_text:?}"
        );
    }
    assert!(
        report
            .info
            .iter()
            .any(|issue| { issue.code == hwp_render::RenderIssueCode::TableSplitAcrossPages })
    );
}

/// Declared row height beyond the cached content height is preserved as
/// page-capacity blank continuation fragments instead of inflating the last
/// text fragment past the page.
#[test]
fn declared_row_height_remainder_becomes_blank_continuation_fragments() {
    let mut doc = 표_분할_문서(2, 1, 900, 0, false, 0);
    let table = outer_table(&mut doc);
    table.cells[0].height = hwp_model::HwpUnit(90000);
    table.cells[0].paragraphs = vec![cached_cell_paragraph(5)];
    let (_, body_bottom) = 본문_기하(&doc);

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        2,
        "declared remainder continues on page 2"
    );
    let data_rects = |page: usize| -> Vec<(f32, f32)> {
        채움_사각형(&list, page)
            .into_iter()
            .filter(|&(_, _, fill)| fill == 0x00C8_C8C8)
            .map(|(y, h, _)| (y, h))
            .collect()
    };
    let first = data_rects(0);
    let second = data_rects(1);
    assert_eq!(first.len(), 1, "one text fragment on page 1: {first:?}");
    assert_eq!(second.len(), 1, "one blank fragment on page 2: {second:?}");
    assert!(
        (first[0].0 + first[0].1 - body_bottom).abs() <= 0.6,
        "text fragment fills the remaining page capacity: {first:?} bottom={body_bottom}"
    );
    let declared: f32 = first[0].1 + second[0].1;
    assert!(
        (declared - 900.0).abs() <= 0.6,
        "fragments preserve the declared row height: {declared}"
    );
    let second_page_text = page_texts(&list.pages[1]);
    if second_page_text.is_empty() && page_texts(&list.pages[0]).is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        assert!(
            second_page_text.is_empty(),
            "blank continuation replays no text: {second_page_text:?}"
        );
    }
}

/// A v_pos reset without an explicit page flag is a soft boundary: the run
/// after the reset is packed into the remaining page capacity at complete
/// cached line boundaries instead of forcing a fresh page.
#[test]
fn cached_cell_soft_v_pos_reset_packs_into_remaining_capacity() {
    // Three cached 10 pt line runs ('a' x50, 'b' x50, 'c' x20) with a v_pos
    // reset — and no page flag — before the 'b' and 'c' runs.  Declared row
    // height equals the cached content height, so no blank remainder applies.
    let mut doc = 표_분할_문서(2, 1, 1200, 0, false, 0);
    let mut para = hwp_convert::from_markdown("x")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    para.chars = Vec::new();
    para.line_segs = Vec::new();
    for (ch, lines) in [('a', 50usize), ('b', 50), ('c', 20)] {
        for index in 0..lines {
            para.chars.push(hwp_model::HwpChar::Text(ch));
            para.line_segs.push(hwp_model::LineSeg {
                text_start: (para.chars.len() - 1) as u32,
                v_pos: index as i32 * 1000,
                line_height: 1000,
                text_height: 900,
                baseline_gap: 800,
                line_spacing: 0,
                col_start: 0,
                seg_width: 50000,
                flags: 0x0006_0000,
            });
        }
    }
    para.controls.clear();
    let table = outer_table(&mut doc);
    table.cells[0].height = hwp_model::HwpUnit(120000);
    table.cells[0].paragraphs = vec![para];
    let (_, body_bottom) = 본문_기하(&doc);

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        2,
        "soft resets pack 1200 pt of cached runs into two pages"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    // Page 1 is filled to its capacity: complete lines from the run after the
    // reset moved up instead of the run forcing a new page.  A hard reset
    // would leave page 1 ending after the 500 pt 'a' run.
    let page1_bottom = 채움_사각형(&list, 0)
        .into_iter()
        .filter(|&(_, _, fill)| fill == 0x00C8_C8C8)
        .map(|(y, h, _)| y + h)
        .fold(0.0f32, f32::max);
    assert!(
        page1_bottom > body_bottom - 10.6 && page1_bottom <= body_bottom + 0.6,
        "page 1 filled to capacity by soft-reset packing: bottom={page1_bottom} body={body_bottom}"
    );
    let page_text = |page: usize| -> String {
        page_texts(&list.pages[page])
            .into_iter()
            .fold(String::new(), |mut text, fragment| {
                text.push_str(fragment);
                text
            })
    };
    let all_text: String = (0..list.pages.len()).map(page_text).collect();
    if all_text.is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        let page1 = page_text(0);
        assert!(
            page1.contains('b') && !page1.contains('c'),
            "page 1 packs complete 'b' lines after the reset: {page1:?}"
        );
        assert_eq!(all_text.matches('a').count(), 50);
        assert_eq!(all_text.matches('b').count(), 50);
        assert_eq!(all_text.matches('c').count(), 20);
    }
}

/// Builds a two-column CELL table document so row-span interaction with cell
/// fragmenting can be exercised.  Returns the doc and the data/span fill ids.
fn 이열_셀_표_문서() -> (hwp_model::Document, u16, u16) {
    let mut doc = 표_분할_문서(2, 1, 900, 0, false, 0);
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x00AA_AAAA),
        ..Default::default()
    });
    let data_fill = doc.header.border_fills.len() as u16;
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x0033_7777),
        ..Default::default()
    });
    let span_fill = doc.header.border_fills.len() as u16;
    (doc, data_fill, span_fill)
}

fn 이열_셀(row: u16, col: u16, row_span: u16, height_pt: i32, fill: u16) -> hwp_model::Cell {
    hwp_model::Cell {
        list_attr: 0,
        col,
        row,
        col_span: 1,
        row_span,
        width: hwp_model::HwpUnit(2500),
        height: hwp_model::HwpUnit(height_pt * 100),
        margins: [0; 4],
        border_fill: hwp_model::BorderFillId(fill),
        header_tail: Vec::new(),
        paragraphs: Vec::new(),
    }
}

/// A row-spanned cell that lives entirely after the fragmented row (and on a
/// single page) must not disable CELL fragmenting.
#[test]
fn row_span_outside_fragmented_row_keeps_cell_fragmenting() {
    let (mut doc, data_fill, span_fill) = 이열_셀_표_문서();
    let mut tall = 이열_셀(1, 0, 1, 900, data_fill);
    tall.paragraphs = vec![cached_cell_paragraph(5)];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 4;
    table.row_cell_counts = vec![2, 2, 2, 1];
    table.cells = vec![
        이열_셀(0, 0, 1, 20, data_fill),
        이열_셀(0, 1, 1, 20, data_fill),
        tall,
        이열_셀(1, 1, 1, 900, data_fill),
        이열_셀(2, 0, 2, 20, span_fill),
        이열_셀(2, 1, 1, 20, data_fill),
        이열_셀(3, 1, 1, 20, data_fill),
    ];

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(list.pages.len(), 2, "only the over-height row paginates");
    let span_rects: Vec<(f32, f32)> = 채움_사각형(&list, 1)
        .into_iter()
        .filter(|&(_, _, fill)| fill == 0x0033_7777)
        .map(|(y, h, _)| (y, h))
        .collect();
    assert_eq!(
        span_rects.len(),
        1,
        "span cell emitted once: {span_rects:?}"
    );
    assert!(
        (span_rects[0].1 - 40.0).abs() <= 0.6,
        "span cell covers both spanned rows: {span_rects:?}"
    );
}

/// A row-spanned cell intersecting the internally fragmented row stays
/// fail-closed: the CELL fragment path reports incomplete and yields to the
/// row-boundary planner.
#[test]
fn row_span_intersecting_fragmented_row_remains_fail_closed() {
    let (mut doc, data_fill, span_fill) = 이열_셀_표_문서();
    let mut tall = 이열_셀(1, 1, 1, 900, data_fill);
    tall.paragraphs = vec![cached_cell_paragraph(5)];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 3;
    table.row_cell_counts = vec![2, 2, 1];
    table.cells = vec![
        이열_셀(0, 0, 1, 20, data_fill),
        이열_셀(0, 1, 1, 20, data_fill),
        이열_셀(1, 0, 2, 20, span_fill),
        tall,
        이열_셀(2, 1, 1, 20, data_fill),
    ];

    let (_list, report) = 표_레이아웃(&doc);
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.code == hwp_render::RenderIssueCode::TableCellFragmentationIncomplete)
        .expect("row span crossing a cell fragment must stay fail-closed");
    assert_eq!(issue.severity, hwp_render::RenderIssueSeverity::Incomplete);
    assert_eq!(issue.stage, hwp_render::RenderIssueStage::Layout);
}

/// The declared row-height remainder is a row-level contract: only the plan
/// that owns the row height (largest cached fragment sum) is padded.  A short
/// cell in the same fragmented row must not manufacture its own blank
/// continuation fragments — that would misalign the per-fragment part heights
/// and create an extra nearly blank page.
#[test]
fn declared_remainder_pads_only_the_row_height_owner() {
    let (mut doc, data_fill, owner_fill) = 이열_셀_표_문서();
    // Short left cell: 3 cached lines (30 pt).  Tall right cell: two cached
    // 10 pt runs ('a' x50, soft v_pos reset, 'b' x60) = 1100 pt.  Both row-1
    // cells declare 1200 pt.
    let mut short_para = hwp_convert::from_markdown("x")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    short_para.chars = (0..3).map(|_| hwp_model::HwpChar::Text('L')).collect();
    short_para.line_segs = (0..3u32)
        .map(|index| hwp_model::LineSeg {
            text_start: index,
            v_pos: index as i32 * 1000,
            line_height: 1000,
            text_height: 900,
            baseline_gap: 800,
            line_spacing: 0,
            col_start: 0,
            seg_width: 50000,
            flags: 0x0006_0000,
        })
        .collect();
    short_para.controls.clear();
    let mut tall_para = hwp_convert::from_markdown("x")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    tall_para.chars = Vec::new();
    tall_para.line_segs = Vec::new();
    for (ch, lines) in [('a', 50usize), ('b', 60)] {
        for index in 0..lines {
            tall_para.chars.push(hwp_model::HwpChar::Text(ch));
            tall_para.line_segs.push(hwp_model::LineSeg {
                text_start: (tall_para.chars.len() - 1) as u32,
                v_pos: index as i32 * 1000,
                line_height: 1000,
                text_height: 900,
                baseline_gap: 800,
                line_spacing: 0,
                col_start: 0,
                seg_width: 50000,
                flags: 0x0006_0000,
            });
        }
    }
    tall_para.controls.clear();
    let mut short = 이열_셀(1, 0, 1, 1200, data_fill);
    short.paragraphs = vec![short_para];
    let mut tall = 이열_셀(1, 1, 1, 1200, owner_fill);
    tall.paragraphs = vec![tall_para];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 2;
    table.row_cell_counts = vec![2, 2];
    table.cells = vec![
        이열_셀(0, 0, 1, 20, data_fill),
        이열_셀(0, 1, 1, 20, data_fill),
        short,
        tall,
    ];

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        2,
        "short cell must not add an independent blank page"
    );
    // The row-level declared contract still holds: the owner cell's fragment
    // heights sum to the declared 1200 pt.
    let owner_h: f32 = (0..list.pages.len())
        .flat_map(|page| 채움_사각형(&list, page))
        .filter(|&(_, _, fill)| fill == 0x0033_7777)
        .map(|(_, h, _)| h)
        .sum();
    assert!(
        (owner_h - 1200.0).abs() <= 0.6,
        "owner fragments preserve the declared row height: {owner_h}"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    let page_text = |page: usize| -> String {
        page_texts(&list.pages[page])
            .into_iter()
            .fold(String::new(), |mut text, fragment| {
                text.push_str(fragment);
                text
            })
    };
    let all_text: String = (0..list.pages.len()).map(page_text).collect();
    if all_text.is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        assert!(
            page_text(0).contains('L'),
            "short cell text is drawn in the first fragment"
        );
        assert_eq!(all_text.matches('a').count(), 50);
        assert_eq!(all_text.matches('b').count(), 60);
        assert_eq!(all_text.matches('L').count(), 3);
    }
}

/// A row-spanned block following an over-height fragmented row: the span
/// fits a fresh page but not the current-page remainder.  The row must move
/// to a fresh page instead of tripping the row-span safety bail.
#[test]
fn row_span_after_fragmented_row_moves_to_fresh_page() {
    let (mut doc, data_fill, span_fill) = 이열_셀_표_문서();
    // Row 0 fragments across pages 1-2 (900 pt declared/cached).  Rows 1-2
    // form a 400 pt span block: it fits a fresh page but not the ~385 pt
    // remainder below the second fragment.
    let mut short = 이열_셀(0, 0, 1, 900, data_fill);
    short.paragraphs = vec![cached_cell_paragraph(3)];
    let mut tall = 이열_셀(0, 1, 1, 900, data_fill);
    tall.paragraphs = vec![cached_cell_paragraph(90)];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 3;
    table.row_cell_counts = vec![2, 2, 1];
    table.cells = vec![
        short,
        tall,
        이열_셀(1, 0, 2, 200, span_fill),
        이열_셀(1, 1, 1, 200, data_fill),
        이열_셀(2, 1, 1, 200, data_fill),
    ];

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        3,
        "fragmented row uses pages 1-2, span block moves to page 3"
    );
    let span_rects: Vec<(f32, f32)> = 채움_사각형(&list, 2)
        .into_iter()
        .filter(|&(_, _, fill)| fill == 0x0033_7777)
        .map(|(y, h, _)| (y, h))
        .collect();
    assert_eq!(
        span_rects.len(),
        1,
        "span cell emitted once on the fresh page: {span_rects:?}"
    );
    assert!(
        (span_rects[0].1 - 400.0).abs() <= 0.6,
        "span cell covers both spanned rows: {span_rects:?}"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    let all_text: String = (0..list.pages.len())
        .flat_map(|page| page_texts(&list.pages[page]))
        .fold(String::new(), |mut text, fragment| {
            text.push_str(fragment);
            text
        });
    if all_text.is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        assert_eq!(
            all_text.chars().count(),
            93,
            "each cached line is emitted exactly once"
        );
    }
}

/// A cell whose content fits one page must not force an incomplete render
/// merely because the fragmented row starts on a page-bottom sliver: with no
/// complete cached line fitting the sliver, the first fragment moves to a
/// fresh page where the whole-cell draw is contained.
#[test]
fn cell_needing_boundary_only_for_page_sliver_is_contained_in_first_fragment() {
    let (mut doc, data_fill, _span_fill) = 이열_셀_표_문서();
    // Row 0 (640 pt) leaves a ~1.6 pt sliver on page 1.  Row 1: a short
    // cached cell (3 lines) and a tall cached cell (90 lines = 900 pt).
    let mut short = 이열_셀(1, 0, 1, 900, data_fill);
    short.paragraphs = vec![cached_cell_paragraph(3)];
    let mut tall = 이열_셀(1, 1, 1, 900, data_fill);
    tall.paragraphs = vec![cached_cell_paragraph(90)];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 2;
    table.row_cell_counts = vec![2, 2];
    table.cells = vec![
        이열_셀(0, 0, 1, 640, data_fill),
        이열_셀(0, 1, 1, 640, data_fill),
        short,
        tall,
    ];

    let (list, report) = 표_레이아웃(&doc);
    assert_no_fragment_issues(&report);
    assert_eq!(
        list.pages.len(),
        3,
        "row 0 fills page 1; both fragments land on fresh pages"
    );
    for page in &list.pages {
        let rects = page
            .items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Rect { y, h, .. } => Some((*y, *h)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(
            rects
                .iter()
                .all(|(y, h)| *y >= 0.0 && *y + *h <= page.height_pt + 0.6),
            "fragment bounds exceed page: {rects:?}"
        );
    }
    let page_text = |page: usize| -> String {
        page_texts(&list.pages[page])
            .into_iter()
            .fold(String::new(), |mut text, fragment| {
                text.push_str(fragment);
                text
            })
    };
    let all_text: String = (0..list.pages.len()).map(page_text).collect();
    if all_text.is_empty() {
        eprintln!("skip text assertion: no usable font");
    } else {
        assert_eq!(all_text.chars().count(), 93);
        assert!(
            page_text(1).chars().count() > 63,
            "short cell content travels with the moved first fragment"
        );
    }
}

/// Two independently fragmented rows: the containment height for a
/// boundary-needing cell without a split plan must come only from its own
/// row's plans.  An earlier row's taller first fragment must not vouch for a
/// later row's unsplittable cell.
#[test]
fn uncached_cell_in_second_fragmented_row_stays_fail_closed() {
    let (mut doc, data_fill, _span_fill) = 이열_셀_표_문서();
    // Uncached payload with a font-independent height: a nested table with a
    // 500 pt cell measures ~512 pt regardless of shaping.
    let nested_fill = doc.header.border_fills.len() as u16 + 1;
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(0x0011_2233),
        ..Default::default()
    });
    let nested = hwp_model::Table {
        instance_id: None,
        common_data: Vec::new(),
        placement: None,
        attr: 0,
        rows: 1,
        cols: 1,
        cell_spacing: 0,
        inner_margins: [0; 4],
        row_cell_counts: vec![1],
        border_fill: hwp_model::BorderFillId(nested_fill),
        table_tail: Vec::new(),
        cells: vec![hwp_model::Cell {
            list_attr: 0,
            col: 0,
            row: 0,
            col_span: 1,
            row_span: 1,
            width: hwp_model::HwpUnit(1800),
            height: hwp_model::HwpUnit(50000),
            margins: [0; 4],
            border_fill: hwp_model::BorderFillId(nested_fill),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        }],
        caption: None,
        extras: Vec::new(),
    };
    // Row 0 fragments with a ~633 pt first fragment.  Row 1 starts on page 2
    // with ~385 pt remaining; its right cell splits into ~383/+423 pt
    // fragments, while its left cell carries the uncached ~512 pt payload.
    // That payload is contained by neither row 1 fragment (~383 pt) — only
    // row 0's taller first fragment would wrongly vouch for it.
    let mut tall_row0 = 이열_셀(0, 1, 1, 900, data_fill);
    tall_row0.paragraphs = vec![cached_cell_paragraph(90)];
    let mut uncached = 이열_셀(1, 0, 1, 800, data_fill);
    uncached.paragraphs = vec![hwp_model::Paragraph {
        controls: vec![hwp_model::Control::Table(nested)],
        ..hwp_model::Paragraph::default()
    }];
    let mut tall_row1 = 이열_셀(1, 1, 1, 800, data_fill);
    tall_row1.paragraphs = vec![cached_cell_paragraph(80)];
    let table = outer_table(&mut doc);
    table.cols = 2;
    table.rows = 2;
    table.row_cell_counts = vec![2, 2];
    table.cells = vec![
        이열_셀(0, 0, 1, 900, data_fill),
        tall_row0,
        uncached,
        tall_row1,
    ];

    let (_list, report) = 표_레이아웃(&doc);
    let issue = report
        .issues
        .iter()
        .find(|issue| issue.code == hwp_render::RenderIssueCode::TableCellFragmentationIncomplete)
        .expect("unsplittable cell must not borrow an earlier row's fragment height");
    assert_eq!(issue.severity, hwp_render::RenderIssueSeverity::Incomplete);
    assert_eq!(issue.stage, hwp_render::RenderIssueStage::Layout);
}

/// GB-13: a bottom table caption is placed below cell text with its gap.
#[test]
fn 캡션_표_아래_배치() {
    let mut doc = hwp_convert::from_markdown("| 가 |\n| --- |\n| 1 |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("generated table");
    table.caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 850, // 8.5pt
        width: None,
        last_width: 0,
        paragraphs: vec![hwp_model::Paragraph {
            chars: "캡션텍스트".chars().map(hwp_model::HwpChar::Text).collect(),
            ..hwp_model::Paragraph::default()
        }],
    });

    let (list, _) = 표_레이아웃(&doc);
    let page = &list.pages[0];
    let glyph_y = |needle: &str| {
        page.items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Glyphs { y, run, .. } => {
                    run.text.contains(needle).then_some(*y)
                }
                _ => None,
            })
            .next()
    };
    let cell_y = glyph_y("1").expect("셀 텍스트");
    let caption_y = glyph_y("캡션텍스트").expect("캡션 텍스트 배치");
    assert!(
        caption_y > cell_y + 8.5,
        "캡션은 표 아래 gap(8.5pt) 이상 아래: 셀 {cell_y} vs 캡션 {caption_y}"
    );
}

/// GB-13: a top caption precedes the table and shifts it downward.
#[test]
fn 캡션_표_위_배치() {
    let mut doc = hwp_convert::from_markdown("| 가 |\n| --- |\n| 1 |\n");
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| &mut paragraph.controls)
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("generated table");
    table.caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Top,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 850,
        width: None,
        last_width: 0,
        paragraphs: vec![hwp_model::Paragraph {
            chars: "캡션텍스트".chars().map(hwp_model::HwpChar::Text).collect(),
            ..hwp_model::Paragraph::default()
        }],
    });

    let (list, _) = 표_레이아웃(&doc);
    let page = &list.pages[0];
    let glyph_y = |needle: &str| {
        page.items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Glyphs { y, run, .. } => {
                    run.text.contains(needle).then_some(*y)
                }
                _ => None,
            })
            .next()
    };
    let cell_y = glyph_y("1").expect("셀 텍스트");
    let caption_y = glyph_y("캡션텍스트").expect("캡션 텍스트 배치");
    assert!(
        caption_y < cell_y,
        "위쪽 캡션은 셀 텍스트보다 위: 캡션 {caption_y} vs 셀 {cell_y}"
    );
}

#[test]
fn generic_shape_caption_is_rendered() {
    let mut doc = hwp_convert::from_markdown("Body\n");
    let para = &mut doc.sections[0].paragraphs[0];
    let control_index = para.controls.len() as u32;
    para.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: 11,
        ctrl_id: *b"gso ",
        payload: Vec::new(),
        ctrl_index: Some(control_index),
    });
    para.controls
        .push(hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"gso ",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: vec![hwp_model::ShapeGeom {
                placement: None,
                kind: hwp_model::ShapeKind::Rect,
                x: 0,
                y: 0,
                w: 5000,
                h: 2000,
                points: Vec::new(),
                fill: 0xFFFF_FFFF,
                fill_gradient: None,
                border_color: 0,
                border_width: 10,
                round_ratio: 0,
                border_style: 0,
                arrow_start: 0,
                arrow_end: 0,
                anchored: true,
                description: None,
                image_fill_dropped: false,
                text_margins: None,
                text_vert_align: None,
            }],
            equation: None,
            column_def: None,
            caption: Some(hwp_model::Caption {
                side: hwp_model::CaptionSide::Bottom,
                direction: hwp_model::CaptionDirection::Horizontal,
                gap: 200,
                width: None,
                last_width: 5000,
                paragraphs: vec![hwp_model::Paragraph {
                    chars: "shape-caption"
                        .chars()
                        .map(hwp_model::HwpChar::Text)
                        .collect(),
                    ..hwp_model::Paragraph::default()
                }],
            }),
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));

    let (list, _) = 표_레이아웃(&doc);
    let text = page_texts(&list.pages[0]).concat();
    if text.is_empty() {
        eprintln!("skip: no usable font for shape caption shaping");
        return;
    }
    assert!(text.contains("shape-caption"), "{text:?}");
}

/// TABLE policy splits at row boundaries without silently clipping cells.
#[test]
fn 표_쪽분할_행경계_클립없음() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (_body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - _body_top;
    let rows = (page_h / 100.0) as u16 + 3; // Ensure at least two pages.
    let doc = 표_분할_문서(1, rows, 100, 0, false, 0);
    let (list, report) = 표_레이아웃(&doc);
    assert!(
        list.pages.len() >= 2,
        "행 경계에서 쪽이 나뉘어야 한다: pages={}",
        list.pages.len()
    );
    let mut data_rects = 0;
    for pi in 0..list.pages.len() {
        let page_rects = 채움_사각형(&list, pi);
        assert!(
            !page_rects.is_empty(),
            "every table page must receive its fragment: page {pi}"
        );
        for &(y, h, fill) in &page_rects {
            assert_eq!(fill, 0x00C8_C8C8);
            data_rects += 1;
            assert!(
                y + h <= body_bottom + 0.6,
                "셀이 본문 하한({body_bottom})을 넘으면 안 된다: y={y} h={h} (page {pi})"
            );
        }
    }
    assert_eq!(data_rects, rows as usize, "행 손실 없이 모두 그려야 한다");
    assert!(
        report
            .info
            .iter()
            .any(|i| i.code == hwp_render::RenderIssueCode::TableSplitAcrossPages),
        "분할이 info로 보고되어야 한다"
    );
}

#[test]
fn split_table_keeps_bottom_caption_on_final_fragment() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let rows = ((body_bottom - body_top) / 100.0) as u16 + 3;
    let mut doc = 표_분할_문서(1, rows, 100, 0, false, 0);
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| paragraph.controls.iter_mut())
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    table.caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Bottom,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 300,
        width: None,
        last_width: 0,
        paragraphs: vec![hwp_model::Paragraph {
            chars: "split-caption"
                .chars()
                .map(hwp_model::HwpChar::Text)
                .collect(),
            ..hwp_model::Paragraph::default()
        }],
    });

    let (list, _) = 표_레이아웃(&doc);
    let texts: Vec<String> = list
        .pages
        .iter()
        .map(|page| page_texts(page).concat())
        .collect();
    if texts.iter().all(String::is_empty) {
        eprintln!("skip: no usable font for caption shaping");
        return;
    }
    assert!(list.pages.len() >= 2);
    assert!(texts.last().unwrap().contains("split-caption"), "{texts:?}");
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.contains("split-caption"))
            .count(),
        1,
        "{texts:?}"
    );
}

/// A repeated numbered-list header must replay the original marker. Cloning
/// the body list state after the first fragment would render 2., 3., ... on
/// continuation pages.
#[test]
fn 표_반복제목_목록번호는_원본상태로_재생() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let rows = ((body_bottom - body_top) / 100.0) as u16 + 3;
    let mut doc = 표_분할_문서(1 | 4, rows, 100, 1, false, 0);

    let list_doc = hwp_convert::from_markdown("1. 반복 제목");
    let numbered = list_doc.sections[0]
        .paragraphs
        .iter()
        .find(|paragraph| {
            list_doc
                .header
                .para_shapes
                .get(paragraph.para_shape.0 as usize)
                .is_some_and(|shape| shape.head_type() == 2)
        })
        .expect("numbered paragraph")
        .clone();
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("table");
    table.cells[0].paragraphs = vec![numbered];

    let (list, report) = 표_레이아웃(&doc);
    if report.issues.iter().any(|issue| {
        matches!(
            issue.code,
            hwp_render::RenderIssueCode::ShapingFailed
                | hwp_render::RenderIssueCode::PageNumberShapingOmitted
        )
    }) {
        eprintln!("skip: no usable font for list marker shaping");
        return;
    }
    assert!(list.pages.len() >= 2);
    let marker_signature = |page: &hwp_render::display::PageList| {
        page.items
            .iter()
            .filter_map(|item| match item {
                hwp_render::display::Item::Glyphs { x, run, .. } => Some((
                    *x,
                    run.glyphs.iter().map(|glyph| glyph.id).collect::<Vec<_>>(),
                )),
                _ => None,
            })
            .min_by(|left, right| left.0.partial_cmp(&right.0).unwrap())
            .expect("numbered header marker")
            .1
    };
    let expected = marker_signature(&list.pages[0]);
    assert!(!expected.is_empty());
    for (page_index, page) in list.pages.iter().enumerate().skip(1) {
        assert_eq!(
            marker_signature(page),
            expected,
            "continuation header advanced the list state on page {page_index}"
        );
    }
}

/// Repeat-header tables redraw leading header cells on continuation pages.
#[test]
fn 표_쪽분할_제목줄_반복() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let rows = (page_h / 100.0) as u16 + 3;
    let doc = 표_분할_문서(1 | 4, rows, 100, 1, false, 0);
    let (list, _report) = 표_레이아웃(&doc);
    assert!(list.pages.len() >= 2);
    let mut header_rects = 0;
    let mut data_rects = 0;
    for pi in 0..list.pages.len() {
        let rects = 채움_사각형(&list, pi);
        let page_headers = rects.iter().filter(|r| r.2 == 0x0055_5555).count();
        assert_eq!(
            page_headers, 1,
            "each table page must contain exactly one header row: page {pi}"
        );
        header_rects += page_headers;
        data_rects += rects.iter().filter(|r| r.2 == 0x00C8_C8C8).count();
        if pi > 0 {
            let top = rects
                .iter()
                .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap())
                .expect("이어지는 쪽에도 행이 있어야 한다");
            assert_eq!(top.2, 0x0055_5555, "page {pi} 최상단은 제목 행이어야 한다");
            assert!(
                (top.0 - body_top).abs() < 0.6,
                "제목 행은 본문 상단에: y={}",
                top.0
            );
        }
    }
    assert_eq!(data_rects, rows as usize - 1, "데이터 행은 정확히 한 번씩");
    assert_eq!(
        header_rects,
        list.pages.len(),
        "제목 행은 첫 쪽 1회 + 이어지는 쪽마다 1회"
    );
}

#[test]
fn repeated_header_block_is_never_split_or_duplicated() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let filler = ((page_h - 150.0) / 16.0).floor() as usize;
    let rows = (page_h / 100.0) as u16 + 4;
    let doc = 표_분할_문서(1 | 4, rows, 100, 2, false, filler);
    let (list, _report) = 표_레이아웃(&doc);

    let mut data_rects = 0usize;
    for page in 0..list.pages.len() {
        let rects = 채움_사각형(&list, page);
        if rects.is_empty() {
            continue;
        }
        assert_eq!(
            rects.iter().filter(|rect| rect.2 == 0x0055_5555).count(),
            2,
            "each table page must contain the complete two-row header: page {page}"
        );
        data_rects += rects.iter().filter(|rect| rect.2 == 0x00C8_C8C8).count();
    }
    assert_eq!(data_rects, rows as usize - 2);
}

#[test]
fn row_spanning_header_repeats_as_one_block() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let rows = (page_h / 100.0) as u16 + 4;
    let mut doc = 표_분할_문서(1 | 4, rows, 100, 1, false, 0);
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("table");
    table.cells[0].row_span = 2;
    table.cells[0].height.0 *= 2; // A merged cell stores the height of its whole span.
    table.cells.remove(1);
    table.row_cell_counts[1] = 0;

    let (list, _report) = 표_레이아웃(&doc);
    assert!(list.pages.len() >= 2);
    for page in 0..list.pages.len() {
        let header_rects: Vec<_> = 채움_사각형(&list, page)
            .into_iter()
            .filter(|rect| rect.2 == 0x0055_5555)
            .collect();
        assert_eq!(header_rects.len(), 1, "page {page}");
        assert!((header_rects[0].1 - 200.0).abs() < 0.6, "page {page}");
    }
}

/// NONE moves a page-sized table wholesale to the next page.
#[test]
fn 표_page_break_none이면_통째로_다음쪽() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    // Leave less than 300 pt on the first page.
    let filler = ((page_h - 300.0) / 16.0).floor() as usize;
    let doc = 표_분할_문서(0, 3, 100, 0, false, filler);
    let (list, _report) = 표_레이아웃(&doc);
    assert_eq!(list.pages.len(), 2, "통째로 다음 쪽으로 밀려야 한다");
    assert!(
        채움_사각형(&list, 0).is_empty(),
        "첫 쪽에는 표 조각이 없어야 한다"
    );
    let p2 = 채움_사각형(&list, 1);
    assert_eq!(p2.len(), 3);
    let min_y = p2.iter().map(|r| r.0).fold(f32::INFINITY, f32::min);
    assert!(
        (min_y - body_top).abs() < 0.6,
        "표는 새 쪽 본문 상단에서 시작: y={min_y}"
    );
}

#[test]
fn top_caption_moves_with_an_unsplittable_table() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let filler = ((page_h - 300.0) / 16.0).floor() as usize;
    let mut doc = 표_분할_문서(0, 3, 100, 0, false, filler);
    let table = doc.sections[0]
        .paragraphs
        .iter_mut()
        .flat_map(|paragraph| paragraph.controls.iter_mut())
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .unwrap();
    table.caption = Some(hwp_model::Caption {
        side: hwp_model::CaptionSide::Top,
        direction: hwp_model::CaptionDirection::Horizontal,
        gap: 300,
        width: None,
        last_width: 0,
        paragraphs: vec![hwp_model::Paragraph {
            chars: "moved-top-caption"
                .chars()
                .map(hwp_model::HwpChar::Text)
                .collect(),
            ..hwp_model::Paragraph::default()
        }],
    });

    let (list, _) = 표_레이아웃(&doc);
    assert_eq!(list.pages.len(), 2);
    assert!(채움_사각형(&list, 0).is_empty());
    let page_text: Vec<String> = list
        .pages
        .iter()
        .map(|page| page_texts(page).concat())
        .collect();
    if page_text.iter().all(String::is_empty) {
        eprintln!("skip: no usable font for caption shaping");
        return;
    }
    assert!(!page_text[0].contains("moved-top-caption"), "{page_text:?}");
    assert!(page_text[1].contains("moved-top-caption"), "{page_text:?}");
    let table_top = 채움_사각형(&list, 1)
        .iter()
        .map(|rect| rect.0)
        .fold(f32::INFINITY, f32::min);
    assert!(
        table_top > body_top,
        "the top caption and gap must precede the table: y={table_top}"
    );
}

/// An inline table is indivisible (GE-8); oversized content is reported.
#[test]
fn 표_글자처럼취급은_분할하지_않음() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let rows = (page_h / 100.0) as u16 + 3;
    let doc = 표_분할_문서(1, rows, 100, 0, true, 0);
    let (list, report) = 표_레이아웃(&doc);
    assert_eq!(list.pages.len(), 1, "한 글자 표는 쪽을 나누지 않는다");
    assert!(
        report
            .issues
            .iter()
            .any(|i| i.code == hwp_render::RenderIssueCode::TableRowTooTallClipped),
        "넘침이 보고되어야 한다"
    );
}

/// A row-spanning cell makes every crossed boundary illegal. The complete
/// span must move to one page instead of being truncated at the natural split.
#[test]
fn 표_쪽분할_병합셀은_절단하지_않음() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let page_h = body_bottom - body_top;
    let rows = (page_h / 100.0) as u16 + 3;
    let fit1 = ((page_h - 16.0) / 100.0).floor() as u16; // Number of rows that fit on the first page.
    let mut doc = 표_분할_문서(1, rows, 100, 0, false, 0);
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|c| match c {
            hwp_model::Control::Table(t) => Some(t),
            _ => None,
        })
        .expect("표 컨트롤");
    // Span three rows across the natural split point.
    let first = fit1 - 1;
    let cell = table
        .cells
        .iter_mut()
        .find(|c| c.row == first)
        .expect("행 존재");
    cell.row_span = 3;
    cell.height.0 *= 3; // A merged cell stores the height of its whole span.
    table.cells.retain(|c| c.row <= first || c.row >= first + 3);
    table.row_cell_counts[usize::from(first) + 1..usize::from(first) + 3].fill(0);
    let (list, _report) = 표_레이아웃(&doc);
    assert!(list.pages.len() >= 2);
    let span_rects = (0..list.pages.len())
        .flat_map(|page| 채움_사각형(&list, page))
        .filter(|(_, h, _)| (*h - 300.0).abs() < 0.6)
        .count();
    assert_eq!(span_rects, 1, "the complete three-row span is drawn once");
    for pi in 0..list.pages.len() {
        for &(y, h, _) in &채움_사각형(&list, pi) {
            assert!(
                y + h <= body_bottom + 0.6,
                "절단된 병합 셀도 본문 안에: y={y} h={h} (page {pi})"
            );
        }
    }
}

#[test]
fn table_fragments_reserve_pending_footnote_space() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let rows = ((body_bottom - body_top) / 100.0) as u16 + 3;
    let mut doc = 표_분할_문서(1, rows, 100, 0, false, 0);

    let note_paragraph = hwp_convert::from_markdown("footnote body")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    let anchor = &mut doc.sections[0].paragraphs[0];
    let note_index = anchor.controls.len() as u32;
    anchor.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        ctrl_id: *b"fn  ",
        payload: vec![0; 12],
        ctrl_index: Some(note_index),
    });
    anchor
        .controls
        .push(hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"fn  ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![note_paragraph],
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
        }));

    let (list, _report) = 표_레이아웃(&doc);
    let separator_y = list.pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            // Footnote separator: horizontal path longer than 100 pt and at most 0.6 pt wide.
            hwp_render::display::Item::Path {
                commands,
                stroke: Some(stroke),
                ..
            } => match commands.as_slice() {
                [
                    hwp_render::display::PathCmd::MoveTo(x1, y1),
                    hwp_render::display::PathCmd::LineTo(x2, y2),
                ] if x2 - x1 > 100.0 && (y2 - y1).abs() < 0.01 && stroke.width <= 0.6 => Some(*y1),
                _ => None,
            },
            _ => None,
        })
        .expect("footnote separator");
    let table_bottom = 채움_사각형(&list, 0)
        .iter()
        .map(|(y, h, _)| y + h)
        .fold(0.0f32, f32::max);
    assert!(
        table_bottom <= separator_y + 0.6,
        "table fragment overlaps footnote reservation: table={table_bottom}, note={separator_y}"
    );
}

#[test]
fn uncovered_declared_rows_do_not_create_blank_pages() {
    let mut doc = 표_분할_문서(1, 1, 18, 0, false, 0);
    let table = doc.sections[0].paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            hwp_model::Control::Table(table) => Some(table),
            _ => None,
        })
        .expect("table");
    table.rows = u16::MAX;
    table.cells.clear();
    table.row_cell_counts.clear();

    let (list, report) = 표_레이아웃(&doc);
    assert_eq!(list.pages.len(), 1);
    assert!(채움_사각형(&list, 0).is_empty());
    assert!(
        report
            .issues
            .iter()
            .any(|issue| { issue.code == hwp_render::RenderIssueCode::InvalidTableCellOmitted })
    );
}

/// A continuation fragment is real page flow. A following explicit page
/// break must still open a new page instead of being suppressed by the table
/// transition's reset state.
#[test]
fn 표_연속쪽_뒤_명시적_쪽나눔을_보존() {
    let probe = 표_분할_문서(0, 1, 100, 0, false, 0);
    let (body_top, body_bottom) = 본문_기하(&probe);
    let rows = ((body_bottom - body_top) / 100.0) as u16 + 3;
    let mut doc = 표_분할_문서(1, rows, 100, 0, false, 0);

    // Force the anchor through the cached-lineseg path, where the outer
    // fallback branch does not restore flow state after object layout.
    let source = hwp_convert::from_markdown("앵커");
    let anchor = &mut doc.sections[0].paragraphs[0];
    anchor.chars = source.sections[0].paragraphs[0].chars.clone();
    anchor.line_segs = vec![hwp_model::LineSeg {
        text_start: 0,
        v_pos: 0,
        line_height: 2000,
        text_height: 2000,
        baseline_gap: 1600,
        line_spacing: 0,
        col_start: 0,
        seg_width: 50000,
        flags: 0x0006_0000,
    }];
    let mut following = hwp_convert::from_markdown("명시적 다음 쪽")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    following.header.break_type |= 0x04;
    doc.sections[0].paragraphs.push(following);

    let (list, _report) = 표_레이아웃(&doc);
    assert!(
        list.pages.len() >= 3,
        "the explicit break after a two-page table must create a third page: {}",
        list.pages.len()
    );
}

/// A table attached to a page-spanning paragraph uses the new page's flow y.
#[test]
fn 페이지_걸친_문단의_표는_새쪽_흐름위치에_앵커() {
    let mut doc = 표_분할_문서(1, 1, 50, 0, false, 0); // One row with a 50pt height.
    let (body_top, _bb) = 본문_기하(&doc);
    let src = hwp_convert::from_markdown("가나다라");
    let chars = src.sections[0].paragraphs[0].chars.clone();
    let para = &mut doc.sections[0].paragraphs[0];
    para.chars = chars;
    // Mark the second line as the first line of a page.
    let seg = |text_start, flags| hwp_model::LineSeg {
        text_start,
        v_pos: 0,
        line_height: 2000,
        text_height: 2000,
        baseline_gap: 1600,
        line_spacing: 0,
        col_start: 0,
        seg_width: 50000,
        flags,
    };
    para.line_segs = vec![seg(0, 0x0006_0000), seg(2, 0x0006_0001)];
    let (list, _report) = 표_레이아웃(&doc);
    assert_eq!(list.pages.len(), 2, "둘째 줄에서 쪽이 나뉘어야 한다");
    let p2 = 채움_사각형(&list, 1);
    assert_eq!(p2.len(), 1);
    // A 20 pt line puts the table at body_top + 20, not at stale body_top.
    assert!(
        (p2[0].0 - (body_top + 20.0)).abs() < 0.6,
        "표는 새 쪽 흐름 위치에: y={} (기대 {})",
        p2[0].0,
        body_top + 20.0
    );
}

/// GG-17 (#777): the column divider the HWP 5.0 reader takes from the Hancom-saved sample's
/// COLDEF reaches the renderer. The sample switches to two columns mid-page, which no measured
/// rule covers, so the read two-column definition becomes the section's initial one, the normal
/// GG-17 path. Geometry only, no glyph checks.
#[test]
fn renders_the_hwp5_column_divider_of_the_hancom_sample() {
    use hwp_render::display::{Item, PathCmd};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/samples/journal-template.hwp");
    let mut doc = hwp5::read_document(&path).unwrap().document;
    let section = &mut doc.sections[0];
    let column = section
        .paragraphs
        .iter()
        .flat_map(|para| &para.controls)
        .find_map(|control| match control {
            hwp_model::Control::Generic(g) => g.column_def.clone().filter(|c| c.count == 2),
            _ => None,
        })
        .expect("two-column definition");
    assert!(
        column.divider.is_some(),
        "the hwp5 reader drops the divider"
    );
    for para in &mut section.paragraphs {
        for control in &mut para.controls {
            if let hwp_model::Control::Generic(g) = control
                && g.column_def.is_some()
            {
                g.column_def = Some(column.clone());
            }
        }
    }

    let page_def = doc.sections[0].section_def().unwrap().page.unwrap();
    let body_left = page_def.margin_left.0 as f32 / 100.0;
    let body_width =
        (page_def.width.0 - page_def.margin_left.0 - page_def.margin_right.0) as f32 / 100.0;
    let gap = column.gap as f32 / 100.0;
    let expect_x = body_left + (body_width - gap) / 2.0 + gap / 2.0;

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let page = &list.pages[0];
    let drawn = page.items.iter().any(|item| match item {
        Item::Path {
            commands,
            stroke: Some(_),
            ..
        } => matches!(commands.as_slice(),
            [PathCmd::MoveTo(x1, y1), PathCmd::LineTo(x2, y2)]
            if (x1 - x2).abs() < 0.01 && (x1 - expect_x).abs() < 0.1 && y2 - y1 > 100.0),
        _ => false,
    });
    assert!(drawn, "no vertical column divider at x={expect_x}");
}

/// GG-17 draws a styled divider at the midpoint of a two-column gap.
#[test]
fn renders_multi_column_divider() {
    use hwp_model::{BorderLine, ColumnDef, Control, GenericControl};
    use hwp_render::display::{Item, PathCmd};

    let mut doc = hwp_convert::from_markdown("본문 한 줄.\n");
    doc.sections[0].paragraphs[0]
        .controls
        .push(Control::Generic(GenericControl {
            ctrl_id: *b"cold",
            data: Vec::new(),
            paragraph_lists: Vec::new(),
            extras: Vec::new(),
            raw_children: Vec::new(),
            gso_shapes: Vec::new(),
            equation: None,
            column_def: Some(ColumnDef {
                count: 2,
                kind: 0,
                direction: 0,
                same_width: true,
                gap: 1417, // HWPUNIT ≈ 14.17pt
                widths: Vec::new(),
                gaps: Vec::new(),
                divider: Some(BorderLine {
                    line_type: 3, // DOT
                    width: 3,     // 0.2mm
                    color: 0,
                }),
            }),
            caption: None,
            hwpx_raw_xml: None,
            chart: None,
            container_box: None,
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let page = &list.pages[0];

    // Expected x: body left + column width + half the gap.
    let p = doc.sections[0].section_def().unwrap().page.unwrap();
    let body_left = p.margin_left.0 as f32 / 100.0;
    let (body_top, body_bottom) = 본문_기하(&doc);
    let body_width = (p.width.0 - p.margin_left.0 - p.margin_right.0) as f32 / 100.0;
    let gap = 1417.0f32 / 100.0;
    let expect_x = body_left + (body_width - gap) / 2.0 + gap / 2.0;

    let divider = page
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Path {
                commands,
                stroke: Some(s),
                ..
            } => match commands.as_slice() {
                [PathCmd::MoveTo(x1, y1), PathCmd::LineTo(x2, y2)] if (x1 - x2).abs() < 0.01 => {
                    Some((*x1, *y1, *y2, s))
                }
                _ => None,
            },
            _ => None,
        })
        .find(|(x, y1, y2, _)| {
            (x - expect_x).abs() < 0.1
                && (y1 - body_top).abs() < 0.1
                && (y2 - body_bottom).abs() < 0.1
        })
        .expect("expected a vertical column divider");
    assert!(
        !divider.3.dash.is_empty(),
        "DOT divider must use a dash pattern"
    );

    // A default single-column document has no divider.
    let doc = hwp_convert::from_markdown("본문 한 줄.\n");
    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let has_vertical = list.pages[0].items.iter().any(|it| {
        matches!(
            it,
            Item::Path { commands, .. }
            if matches!(commands.as_slice(),
                [PathCmd::MoveTo(x1, _), PathCmd::LineTo(x2, _)] if (x1 - x2).abs() < 0.01)
        )
    });
    assert!(!has_vertical, "single-column document must have no divider");
}

// ---------- Odd/even furniture + endnote placement (GG-16 / GG-14) ----------

/// Builds a `head` control whose paragraph list holds one text paragraph.
/// `apply` is the head/foot target (0=both, 1=even, 2=odd); `None`
/// leaves the data empty, which the renderer treats as BOTH.
fn 머리말_컨트롤(apply: Option<u32>, text: &str) -> hwp_model::Control {
    let para = hwp_convert::from_markdown(text)
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    generic_control(
        *b"head",
        apply.map_or_else(Vec::new, |a| a.to_le_bytes().to_vec()),
        vec![hwp_model::ParagraphList {
            header_data: Vec::new(),
            paragraphs: vec![para],
        }],
    )
}

/// GG-16: ODD/EVEN headers render only on matching printed pages.
#[test]
fn 머리말_홀짝_적용대상_선택() {
    let mut doc = hwp_convert::from_markdown("첫 쪽\n\n둘째 쪽\n");
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[0]
        .controls
        .push(머리말_컨트롤(Some(2), "홀수머리말"));
    doc.sections[0].paragraphs[0]
        .controls
        .push(머리말_컨트롤(Some(1), "짝수머리말"));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    assert_eq!(list.pages.len(), 2);
    let p1 = page_texts(&list.pages[0]);
    if p1.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 머리말 글리프 미생성");
        return;
    }
    let p1: String = p1.concat();
    let p2: String = page_texts(&list.pages[1]).concat();
    assert!(p1.contains("홀수머리말"), "1쪽(홀수)에 홀수 머리말: {p1:?}");
    assert!(
        !p1.contains("짝수머리말"),
        "1쪽(홀수)에 짝수 머리말 금지: {p1:?}"
    );
    assert!(p2.contains("짝수머리말"), "2쪽(짝수)에 짝수 머리말: {p2:?}");
    assert!(
        !p2.contains("홀수머리말"),
        "2쪽(짝수)에 홀수 머리말 금지: {p2:?}"
    );
}

/// GG-16: a single header with no apply data defaults to BOTH.
#[test]
fn 머리말_단일_모든페이지_반복() {
    let mut doc = hwp_convert::from_markdown("첫 쪽\n\n둘째 쪽\n");
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[0]
        .controls
        .push(머리말_컨트롤(None, "공통머리말"));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    assert_eq!(list.pages.len(), 2);
    let p1 = page_texts(&list.pages[0]);
    if p1.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 머리말 글리프 미생성");
        return;
    }
    let p1: String = p1.concat();
    let p2: String = page_texts(&list.pages[1]).concat();
    assert!(p1.contains("공통머리말"), "1쪽에 공통 머리말: {p1:?}");
    assert!(p2.contains("공통머리말"), "2쪽에 공통 머리말: {p2:?}");
}

#[test]
fn parity_specific_header_does_not_leak_to_the_opposite_page() {
    let mut doc = hwp_convert::from_markdown("First\n\nSecond\n");
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;
    doc.sections[0].paragraphs[0]
        .controls
        .push(머리말_컨트롤(Some(2), "odd-only-header"));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let first = page_texts(&list.pages[0]).concat();
    if first.is_empty() {
        eprintln!("skip: no usable font for header shaping");
        return;
    }
    let second = page_texts(&list.pages[1]).concat();
    assert!(first.contains("odd-only-header"), "{first:?}");
    assert!(!second.contains("odd-only-header"), "{second:?}");
}

/// GG-14: endnotes move to the section-closing block while footnotes remain on
/// their anchor page.
#[test]
fn 미주는_구역끝_각주는_앵커페이지() {
    let mut doc = hwp_convert::from_markdown("본문\n\n다음 쪽\n");
    doc.sections[0].paragraphs[1].header.break_type |= 0x04;

    let note = |ctrl_id: &[u8; 4], text: &str| {
        let para = hwp_convert::from_markdown(text)
            .sections
            .remove(0)
            .paragraphs
            .remove(0);
        hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id: *ctrl_id,
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![para],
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
        })
    };
    let anchor = &mut doc.sections[0].paragraphs[0];
    let base = anchor.controls.len() as u32;
    for (i, ctrl_id) in [*b"fn  ", *b"en  "].iter().enumerate() {
        anchor.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
            ctrl_id: *ctrl_id,
            payload: vec![0; 12],
            ctrl_index: Some(base + i as u32),
        });
    }
    anchor.controls.push(note(b"fn  ", "각주내용"));
    anchor.controls.push(note(b"en  ", "미주내용"));

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    assert_eq!(list.pages.len(), 2);
    let p1 = page_texts(&list.pages[0]);
    if p1.is_empty() {
        eprintln!("스킵: 사용 가능한 폰트 없음 - 노트 글리프 미생성");
        return;
    }
    let p1: String = p1.concat();
    let p2: String = page_texts(&list.pages[1]).concat();
    assert!(p1.contains("각주내용"), "각주는 앵커 페이지(1쪽)에: {p1:?}");
    assert!(
        !p1.contains("미주내용"),
        "미주는 앵커 페이지(1쪽)에 그리지 않는다: {p1:?}"
    );
    assert!(p2.contains("미주내용"), "미주는 구역 끝(2쪽)에: {p2:?}");
    assert!(!p2.contains("각주내용"), "각주는 2쪽에 없다: {p2:?}");
}

#[test]
fn endnotes_paginate_across_all_required_pages() {
    let mut doc = hwp_convert::from_markdown("Body\n");
    let anchor = &mut doc.sections[0].paragraphs[0];
    for number in 0..80u32 {
        let control_index = anchor.controls.len() as u32;
        anchor.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
            ctrl_id: *b"en  ",
            payload: vec![0; 12],
            ctrl_index: Some(control_index),
        });
        let para = hwp_model::Paragraph {
            chars: format!("ENDNOTE-{number:03}")
                .chars()
                .map(hwp_model::HwpChar::Text)
                .collect(),
            ..hwp_model::Paragraph::default()
        };
        anchor
            .controls
            .push(hwp_model::Control::Generic(hwp_model::GenericControl {
                ctrl_id: *b"en  ",
                data: Vec::new(),
                paragraph_lists: vec![hwp_model::ParagraphList {
                    header_data: Vec::new(),
                    paragraphs: vec![para],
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
            }));
    }

    let mut store = hwp_render::FontStore::new();
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warnings);
    let page_text: Vec<String> = list
        .pages
        .iter()
        .map(|page| page_texts(page).concat())
        .collect();
    if page_text.iter().all(String::is_empty) {
        eprintln!("skip: no usable font for endnote shaping");
        return;
    }
    assert!(list.pages.len() >= 3, "pages={}", list.pages.len());
    for number in 0..80u32 {
        let needle = format!("ENDNOTE-{number:03}");
        assert_eq!(
            page_text
                .iter()
                .filter(|text| text.contains(&needle))
                .count(),
            1,
            "{needle}: {page_text:?}"
        );
    }
}

/// The body box of the (single) section, in points: `(top, bottom)`.
fn body_band(doc: &hwp_model::Document) -> (f32, f32) {
    let page = doc.sections[0].section_def().unwrap().page.unwrap();
    (
        (page.margin_top.0 + page.margin_header.0) as f32 / 100.0,
        (page.height.0 - page.margin_bottom.0 - page.margin_footer.0) as f32 / 100.0,
    )
}

/// Every glyph baseline on each page, paired with its page index.
fn baselines(list: &hwp_render::display::DisplayList) -> Vec<(usize, f32)> {
    list.pages
        .iter()
        .enumerate()
        .flat_map(|(i, page)| {
            page.items.iter().filter_map(move |item| match item {
                hwp_render::display::Item::Glyphs { y, .. } => Some((i, *y)),
                _ => None,
            })
        })
        .collect()
}

/// A document this tool generates carries no cached `LineSeg`s, so its paragraphs take
/// layout's fallback band. That band had no page push of any kind (#282): a paragraph taller
/// than the page was emitted in full below the page bottom, and pagination could only happen
/// when the *next* paragraph started - so a document that is one long paragraph rendered to a
/// single page with its content stacked tens of pages below it.
///
/// The line count here comes from markdown hard breaks (`"  \n"` → `LINE_BREAK`), which
/// advance the baseline in `place_wrapped` without asking a font anything. Driving the break
/// with long text instead would be driving line count through shaping, which is
/// font-dependent, and CI bundles no fonts - the test would quietly prove nothing there.
#[test]
fn 캐시_없는_긴_문단은_쪽을_넘긴다() {
    let md: String = (0..400).map(|i| format!("{i}번째 줄  \n")).collect();
    let doc = hwp_convert::from_markdown(&md);

    // The premises this test rests on, asserted rather than assumed.
    assert_eq!(
        doc.sections[0].paragraphs.len(),
        1,
        "the hard breaks must stay inside one paragraph"
    );
    let para = &doc.sections[0].paragraphs[0];
    assert!(
        para.line_segs.is_empty(),
        "a generated paragraph must reach the fallback band, or this test proves nothing"
    );
    let breaks = para
        .chars
        .iter()
        .filter(|c| {
            matches!(
                c,
                hwp_model::HwpChar::CharCtrl(hwp_model::ctrl_char::LINE_BREAK)
            )
        })
        .count();
    assert_eq!(breaks, 399, "the line count must come from the model");

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    let (body_top, body_bottom) = body_band(&doc);
    // 400 lines of 16pt against a ~658pt body box: ~41 lines a page, so about ten pages.
    assert!(
        list.pages.len() > 1,
        "one paragraph of 400 declared lines must paginate — got {} page(s)",
        list.pages.len()
    );
    for (page, y) in baselines(&list) {
        assert!(
            y >= body_top && y <= body_bottom,
            "a baseline at y={y} on page {page} is outside the body box \
             ({body_top}..{body_bottom})"
        );
    }
}

/// A line taller than the body box itself cannot be rescued by any page break. It is still
/// drawn - the deviation is reported rather than silently swallowed, the contract
/// `table_cell_content_overflow` already carries for a table cell.
#[test]
fn 쪽보다_큰_줄은_보고된다() {
    let mut doc = hwp_convert::from_markdown("한 줄  \n두 줄  \n세 줄\n");
    let (body_top, body_bottom) = body_band(&doc);
    // 500pt text → a 800pt line box, taller than the ~658pt body box. Declared in the model,
    // so the overflow does not depend on what font the host resolves.
    for shape in &mut doc.header.char_shapes {
        shape.base_size = 50_000;
    }
    assert!(
        500.0 * 1.6 > body_bottom - body_top,
        "the fixture must declare a line taller than the body box"
    );

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let _ = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    let report = warns.finish();
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::ParagraphLineContentOverflow),
        "an unfittable line must be reported: {:?}",
        report.issues
    );

    // The same document at a size that fits reports nothing, so the assertion above is not
    // satisfied by some unrelated always-on warning.
    let fits = hwp_convert::from_markdown("한 줄  \n두 줄  \n세 줄\n");
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let _ = hwp_render::layout::layout_document(&fits, &mut store, &mut warns);
    assert!(
        !warns
            .finish()
            .issues
            .iter()
            .any(|issue| issue.code == hwp_render::RenderIssueCode::ParagraphLineContentOverflow),
        "a paragraph that fits must not report an overflow"
    );
}

/// The fallback band's break decision was `lines_on_page > 0`, which exempted the
/// paragraph's *own* first line, and the band above it only breaks when the *previous*
/// paragraph already passed the body bottom. A paragraph that began within a descent of the
/// bottom therefore drew its first line into the footer margin. The whole paragraph now
/// moves down instead, so a break is allowed before line 1 whenever the page it would leave
/// behind carries something.
///
/// Line counts come from markdown hard breaks, not from shaping, for the reason
/// `캐시_없는_긴_문단은_쪽을_넘긴다` states.
#[test]
fn 캐시_없는_문단의_첫_줄도_본문_안에_놓인다() {
    let md: String = (0..200)
        .map(|i| format!("{i}-가  \n{i}-나  \n{i}-다\n\n"))
        .collect();
    let doc = hwp_convert::from_markdown(&md);
    assert_eq!(doc.sections[0].paragraphs.len(), 200);
    assert!(
        doc.sections[0]
            .paragraphs
            .iter()
            .all(|p| p.line_segs.is_empty()),
        "generated paragraphs must reach the fallback band, or this test proves nothing"
    );

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    let (body_top, body_bottom) = body_band(&doc);
    assert!(list.pages.len() > 1);
    for (page, y) in baselines(&list) {
        assert!(
            y >= body_top && y <= body_bottom,
            "a baseline at y={y} on page {page} is outside the body box \
             ({body_top}..{body_bottom})"
        );
    }
}

/// A footnote belongs to the page its marker landed on. The band collects the paragraph's
/// notes before laying it out, so a mid-paragraph break used to print every one of them on
/// the page the paragraph *started* on. The notes now split at the break by the WCHAR offset
/// of their anchor.
///
/// Asserted on the separator rule `render_page_notes` draws above a note block - a `Path`,
/// not a glyph - so the test says the same thing on a host with no fonts.
#[test]
fn 쪼개진_문단의_각주는_마커가_놓인_쪽에_그려진다() {
    let md: String = (0..400).map(|i| format!("{i}번째 줄  \n")).collect();
    let mut doc = hwp_convert::from_markdown(&md);
    let note_body = hwp_convert::from_markdown("각주내용")
        .sections
        .remove(0)
        .paragraphs
        .remove(0);
    let para = &mut doc.sections[0].paragraphs[0];
    let ctrl_index = para.controls.len() as u32;
    // Anchored at the very end of the paragraph: its marker lands on the last page the
    // paragraph occupies, never the first.
    para.chars.push(hwp_model::HwpChar::ExtCtrl {
        code: hwp_model::ctrl_char::FOOTNOTE_ENDNOTE,
        ctrl_id: *b"fn  ",
        payload: vec![0; 12],
        ctrl_index: Some(ctrl_index),
    });
    para.controls
        .push(hwp_model::Control::Generic(hwp_model::GenericControl {
            ctrl_id: *b"fn  ",
            data: Vec::new(),
            paragraph_lists: vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![note_body],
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
        }));

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);
    assert!(list.pages.len() > 1, "the paragraph must split");

    // The body is plain text, so the only rule on any page is a note block's separator.
    let rules: Vec<usize> = list
        .pages
        .iter()
        .map(|page| {
            page.items
                .iter()
                .filter(|item| matches!(item, hwp_render::display::Item::Path { .. }))
                .count()
        })
        .collect();
    let last = list.pages.len() - 1;
    assert_eq!(
        rules[0], 0,
        "the note must not be drawn on the page the paragraph started on: {rules:?}"
    );
    assert_eq!(
        rules[last], 1,
        "the note belongs to the page its anchor landed on: {rules:?}"
    );
}

/// `place_wrapped` keeps advancing the baseline after `charge_display_items` stops accepting
/// items, so a wrap truncated by the display budget ends in a run of lines that carry
/// nothing at all. Planning a page for each of those emitted a run of empty pages until the
/// page budget ran out too. Truncation is now clean: the pages that exist carry content.
#[test]
fn 예산이_끊긴_폴백_문단은_빈_쪽을_만들지_않는다() {
    let md: String = (0..400).map(|i| format!("{i}번째 줄  \n")).collect();
    let doc = hwp_convert::from_markdown(&md);

    let mut store = hwp_render::FontStore::new();
    let mut warns = hwp_render::RenderIssueAccumulator::new();
    warns.set_display_item_limit(50);
    let list = hwp_render::layout::layout_document(&doc, &mut store, &mut warns);

    assert!(
        warns.display_item_budget_exceeded(),
        "the limit must actually bite, or this test proves nothing"
    );
    assert!(
        list.pages.len() <= 2,
        "a wrap truncated at 50 items cannot fill more than the page it started on: {} pages",
        list.pages.len()
    );
}

fn test_column_def(count: u16, gap: i32) -> hwp_model::Control {
    use hwp_model::{ColumnDef, Control, GenericControl};
    Control::Generic(GenericControl {
        ctrl_id: *b"cold",
        data: Vec::new(),
        paragraph_lists: Vec::new(),
        extras: Vec::new(),
        raw_children: Vec::new(),
        gso_shapes: Vec::new(),
        equation: None,
        column_def: Some(ColumnDef {
            count,
            kind: 0,
            direction: 0,
            same_width: true,
            gap,
            widths: Vec::new(),
            gaps: Vec::new(),
            divider: None,
        }),
        caption: None,
        hwpx_raw_xml: None,
        chart: None,
        container_box: None,
    })
}

/// #935: saved lines, paragraph backgrounds and the divider follow columns of unequal width.
/// The numbers are Hangul's own: its "left" preset on a 42520 body stores 10339 / 1747 / 20682
/// parts of 32768 and saves lines 13416 and 26837 wide.
#[test]
fn unequal_columns_place_saved_lines_backgrounds_and_the_divider() {
    for marked in [false, true] {
        check_unequal_columns(marked);
    }
}

/// With `marked`, a bookmark ends the paragraph, which draws nothing (#1038).
fn check_unequal_columns(marked: bool) {
    use hwp_model::{BorderFill, BorderLine, Control, HwpUnit, LineSeg, ParaShapeId};
    use hwp_render::display::{Item, PathCmd};

    const FILL: u32 = 0x00a0_4010;
    const BODY: i32 = 42520;
    let mut doc = hwp_convert::from_markdown("ABA\n");
    let paragraph = &mut doc.sections[0].paragraphs[0];
    let page = paragraph
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::SectionDef(section) => section.page.as_mut(),
            _ => None,
        })
        .expect("body page geometry");
    page.width = HwpUnit(page.margin_left.0 + BODY + page.margin_right.0);
    let body_left = page.margin_left.0;
    let mut columns = test_column_def(2, 0);
    if let Control::Generic(control) = &mut columns {
        let def = control.column_def.as_mut().unwrap();
        def.same_width = false;
        def.widths = vec![10339, 20682];
        def.gaps = vec![1747, 0];
        def.divider = Some(BorderLine {
            line_type: 1,
            width: 3,
            color: 0,
        });
    }
    paragraph.controls.push(columns);
    let before_right = paragraph
        .chars
        .iter()
        .take_while(|c| !matches!(c, hwp_model::HwpChar::Text('B')))
        .map(hwp_model::HwpChar::wchar_width)
        .sum();
    // One paragraph crosses the column boundary, so both background fragments are drawn: the one
    // closed at the boundary and the one closed at the paragraph's end.
    for (text_start, seg_width, flags) in
        [(0, 13416, 0x0006_0003), (before_right, 26837, 0x0006_0002)]
    {
        paragraph.line_segs.push(LineSeg {
            text_start,
            v_pos: 0,
            line_height: 1000,
            text_height: 1000,
            baseline_gap: 850,
            line_spacing: 600,
            col_start: 0,
            seg_width,
            flags,
        });
    }
    if marked {
        let mut mark = test_column_def(1, 0);
        if let Control::Generic(control) = &mut mark {
            (control.ctrl_id, control.column_def) = (*b"bokm", None);
        }
        paragraph.chars.push(hwp_model::HwpChar::ExtCtrl {
            code: hwp_model::ctrl_char::BOOKMARK,
            ctrl_id: *b"bokm",
            payload: [0; 12].into(),
            ctrl_index: Some(paragraph.controls.len() as u32),
        });
        paragraph.controls.push(mark);
    }
    let mut shape = doc.header.para_shapes[paragraph.para_shape.0 as usize].clone();
    doc.header.border_fills.push(BorderFill {
        bg_color: Some(FILL),
        fill_type: 1,
        ..BorderFill::default()
    });
    shape.border_fill_id = doc.header.border_fills.len() as u16;
    paragraph.para_shape = ParaShapeId(doc.header.para_shapes.len() as u16);
    doc.header.para_shapes.push(shape);

    // The fixture face draws `A` whatever fonts the host has.
    let (mut fonts, _font_file) = fixture_fonts(&mut doc, "unequal-columns");
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut fonts,
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    assert_eq!(list.pages.len(), 1);
    let items = &list.pages[0].items;
    // Positions from the body's left edge, in HWPUNIT.
    let hu = |x: f32| (x * 100.0).round() as i32 - body_left;
    let close = |got: i32, expected: i32| (got - expected).abs() <= 4;

    let mut backgrounds: Vec<(i32, i32)> = items
        .iter()
        .filter_map(|item| match item {
            Item::Rect {
                x, w, fill: FILL, ..
            } => Some((hu(*x), (w * 100.0).round() as i32)),
            _ => None,
        })
        .collect();
    backgrounds.sort_unstable();
    assert!(
        matches!(backgrounds[..], [(x0, w0), (x1, w1)]
            if close(x0, 0) && close(w0, 13416) && close(x1, 15683) && close(w1, 26837)),
        "column backgrounds as (x, width): {backgrounds:?}"
    );

    let text: Vec<i32> = items
        .iter()
        .filter_map(|item| match item {
            Item::Glyphs { x, .. } => Some(hu(*x)),
            _ => None,
        })
        .collect();
    assert!(
        text.iter().any(|&x| close(x, 0)) && text.iter().any(|&x| close(x, 15683)),
        "each saved line starts at its column: {text:?}"
    );

    let dividers: Vec<i32> = items
        .iter()
        .filter_map(|item| match item {
            Item::Path { commands, .. } => match commands.as_slice() {
                [PathCmd::MoveTo(x1, _), PathCmd::LineTo(x2, _)] if x1 == x2 => Some(hu(*x1)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The middle of the placed gap, 13416 to 15683.
    assert!(
        matches!(dividers[..], [x] if close(x, 14550)),
        "column divider: {dividers:?}"
    );
}

/// A store that holds only the repository's test face (it has a glyph for `A`), with every face of
/// `doc` renamed to it, so glyph positions do not depend on the host's fonts. The store reads the
/// file when it shapes text: keep the returned path until the layout is done.
fn fixture_fonts(
    doc: &mut hwp_model::Document,
    tag: &str,
) -> (hwp_render::FontStore, temp_path::TempPath) {
    let family = "HWP Layout Fixture";
    let file = temp_path::TempPath::new(tag, "fixture.ttf");
    std::fs::write(&file, font::weight_font(family, 400)).unwrap();
    let mut fonts = hwp_render::FontStore::new_isolated();
    fonts.load_file(&file).unwrap();
    for face in doc.header.fonts.iter_mut().flatten() {
        face.name = family.into();
    }
    (fonts, file)
}

const COLUMN_BREAK: u8 = 0x08;
const PAGE_BREAK: u8 = 0x04;

/// `v_pos`, `seg_width` and boundary flags.
type SavedLine = (i32, i32, u32);

/// One paragraph `A` per entry on a 42520 body with the unequal columns of
/// `unequal_columns_place_saved_lines_backgrounds_and_the_divider`: 13416 and 26837 wide, the
/// second at 15683. `lines` holds each paragraph's break and, unless its line cache is empty, the
/// saved line's `v_pos`, width and boundary flags.
fn unequal_column_document(
    lines: &[(u8, Option<SavedLine>)],
    right_aligned: bool,
) -> hwp_model::Document {
    use hwp_model::{Control, HwpUnit, LineSeg};

    let mut doc = hwp_convert::from_markdown(&vec!["A"; lines.len()].join("\n\n"));
    let paragraphs = &mut doc.sections[0].paragraphs;
    assert_eq!(paragraphs.len(), lines.len());
    let page = paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::SectionDef(section) => section.page.as_mut(),
            _ => None,
        })
        .expect("body page geometry");
    page.width = HwpUnit(page.margin_left.0 + 42520 + page.margin_right.0);
    let mut columns = test_column_def(2, 0);
    if let Control::Generic(control) = &mut columns {
        let def = control.column_def.as_mut().unwrap();
        def.same_width = false;
        def.widths = vec![10339, 20682];
        def.gaps = vec![1747, 0];
    }
    paragraphs[0].controls.push(columns);
    for (paragraph, &(break_type, line)) in paragraphs.iter_mut().zip(lines) {
        paragraph.header.break_type = break_type;
        paragraph.line_segs = line
            .map(|(v_pos, seg_width, boundary)| LineSeg {
                text_start: 0,
                v_pos,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width,
                flags: 0x0006_0000 | boundary,
            })
            .into_iter()
            .collect();
    }
    if right_aligned {
        for shape in &mut doc.header.para_shapes {
            shape.attr1 = shape.attr1 & !(0x7 << 2) | (0x2 << 2);
        }
    }
    doc
}

/// The page, the place in the body (HWPUNIT) and the baseline of every glyph.
fn glyph_places(doc: &mut hwp_model::Document, tag: &str) -> Vec<(usize, i32, i32)> {
    use hwp_render::display::Item;

    let body_left = doc.sections[0].paragraphs[0]
        .controls
        .iter()
        .find_map(|control| match control {
            hwp_model::Control::SectionDef(section) => section.page.as_ref(),
            _ => None,
        })
        .expect("body page geometry")
        .margin_left
        .0;
    let (mut fonts, _font_file) = fixture_fonts(doc, tag);
    let list = hwp_render::layout::layout_document(
        doc,
        &mut fonts,
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    list.pages
        .iter()
        .enumerate()
        .flat_map(|(page, list)| list.items.iter().map(move |item| (page, item)))
        .filter_map(|(page, item)| match item {
            Item::Glyphs { x, y, .. } => Some((
                page,
                (x * 100.0).round() as i32 - body_left,
                (y * 100.0).round() as i32,
            )),
            _ => None,
        })
        .collect()
}

/// #935: where a paragraph in unequal columns lands, over its break, its first line's boundary
/// flag and `v_pos` and the column before it. The break and the flag are one boundary.
#[test]
fn a_break_in_unequal_columns_opens_one_column_or_page() {
    const COLUMNS: [(i32, i32); 2] = [(0, 13416), (15683, 26837)];
    // The advance of the fixture font's `A` at 10 pt.
    const GLYPH: i32 = 540;
    let mut cases = 0;
    for from in [0_usize, 1] {
        for break_type in [0, COLUMN_BREAK, PAGE_BREAK | COLUMN_BREAK] {
            for flag in [0_u32, 0x2, 0x1] {
                for v_pos in [0, 500, 1600] {
                    for right_aligned in [false, true] {
                        // Without a break or a flag, a line that is not below the one before
                        // it says nothing Hangul has been seen to save in unequal columns. A
                        // flag alone after the last column can also open a region below.
                        if break_type == 0 && flag == 0 && v_pos != 1600
                            || break_type == 0 && flag == 0x2 && from == 1
                        {
                            continue;
                        }
                        let new_page = break_type & PAGE_BREAK != 0 || flag == 0x1;
                        let next = break_type != 0 || flag != 0;
                        let (page, column) = if new_page || next && from == 1 {
                            (1, 0)
                        } else if next {
                            (0, 1)
                        } else {
                            (0, from)
                        };
                        let (left, width) = COLUMNS[column];
                        let mut lines = vec![(0, Some((0, COLUMNS[0].1, 0x3)))];
                        if from == 1 {
                            lines.push((COLUMN_BREAK, Some((0, COLUMNS[1].1, 0))));
                        }
                        lines.push((break_type, Some((v_pos, width, flag))));
                        let mut doc = unequal_column_document(&lines, right_aligned);
                        let places = glyph_places(&mut doc, "column-break");
                        let x = if right_aligned {
                            left + width - GLYPH
                        } else {
                            left
                        };
                        let case = format!(
                            "from column {from}, break {break_type:#x}, flag {flag:#x}, v_pos \
                                 {v_pos}, right {right_aligned}: {places:?}"
                        );
                        assert_eq!(places.len(), lines.len(), "{case}");
                        let got = places[lines.len() - 1];
                        assert_eq!(got.0, page, "{case}");
                        assert!((got.1 - x).abs() <= 4, "expected x {x}, {case}");
                        // Lines that share a page and a side do not cover each other.
                        for before in &places[..lines.len() - 1] {
                            assert!(
                                before.0 != got.0
                                    || (before.1 - got.1).abs() > GLYPH
                                    || got.2 - before.2 >= 1000,
                                "{case}"
                            );
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 94);
}

/// #935: only a section of plain saved lines takes the unequal columns. With anything else in it,
/// the section renders as if the stored widths were not there.
#[test]
fn unequal_columns_leave_every_other_section_alone() {
    use hwp_model::{Control, Document, HwpChar, ctrl_char};

    fn control(doc: &mut Document, paragraph: usize, code: u16, ctrl_id: [u8; 4]) {
        let mut control = test_column_def(1, 0);
        if let Control::Generic(control) = &mut control {
            control.ctrl_id = ctrl_id;
            control.column_def = None;
            control.data = vec![0; 16];
            control.paragraph_lists = vec![hwp_model::ParagraphList {
                header_data: Vec::new(),
                paragraphs: vec![
                    hwp_convert::from_markdown("A")
                        .sections
                        .remove(0)
                        .paragraphs
                        .remove(0),
                ],
            }];
        }
        push(doc, paragraph, code, ctrl_id, control);
    }
    fn push(doc: &mut Document, paragraph: usize, code: u16, ctrl_id: [u8; 4], control: Control) {
        let paragraph = &mut doc.sections[0].paragraphs[paragraph];
        let ctrl_index = Some(paragraph.controls.len() as u32);
        paragraph.controls.push(control);
        paragraph.chars.push(HwpChar::ExtCtrl {
            code,
            ctrl_id,
            payload: vec![0; 12],
            ctrl_index,
        });
    }
    fn definition(doc: &mut Document) -> &mut hwp_model::ColumnDef {
        doc.sections[0].paragraphs[0]
            .controls
            .iter_mut()
            .find_map(|control| match control {
                Control::Generic(control) => control.column_def.as_mut(),
                _ => None,
            })
            .expect("the column definition")
    }
    let layout = |doc: &mut Document| {
        let (mut fonts, _font_file) = fixture_fonts(doc, "column-scope");
        let warnings = &mut hwp_render::RenderIssueAccumulator::new();
        let list = hwp_render::layout::layout_document(doc, &mut fonts, warnings);
        hwp_render::svg::render_svg(&list)
    };

    type Change = fn(&mut Document);
    let placed: [(&str, Change); 4] = [
        ("plain lines", |_| {}),
        ("lines of their column beside a wider column", |doc| {
            definition(doc).widths = vec![10339, 34642]
        }),
        ("header", |doc| {
            control(doc, 0, ctrl_char::HEADER_FOOTER, *b"head")
        }),
        ("footer", |doc| {
            control(doc, 0, ctrl_char::HEADER_FOOTER, *b"foot")
        }),
    ];
    /// Makes the second column wider than the body: the stored widths need not add up to it.
    fn widen(doc: &mut Document) {
        definition(doc).widths = vec![10339, 34642];
    }
    /// Replaces every saved line with the body-wide line that `ahwp convert` writes.
    fn synthesize(doc: &mut Document) {
        for paragraph in &mut doc.sections[0].paragraphs {
            paragraph.line_segs.clear();
        }
        let (mut fonts, _font_file) = fixture_fonts(doc, "column-scope-synthesis");
        hwp_render::lineseg::synthesize_linesegs(doc, &mut fonts, &mut Default::default());
    }
    let left_alone: [(&str, Change); 17] = [
        ("body-wide line", |doc| {
            doc.sections[0].paragraphs[2].line_segs[0].seg_width = 42520;
        }),
        ("body-wide line beside a wider column", |doc| {
            widen(doc);
            doc.sections[0].paragraphs[2].line_segs[0].seg_width = 42520;
        }),
        (
            "synthesized right-aligned lines beside a wider column",
            |doc| {
                widen(doc);
                for shape in &mut doc.header.para_shapes {
                    shape.attr1 = (shape.attr1 & !(0x7 << 2)) | (2 << 2);
                }
                synthesize(doc);
            },
        ),
        (
            "synthesized lines with margins beside a wider column",
            |doc| {
                widen(doc);
                for shape in &mut doc.header.para_shapes {
                    shape.margin_left = 400;
                    shape.margin_right = 400;
                }
                synthesize(doc);
            },
        ),
        ("no saved line", |doc| {
            doc.sections[0].paragraphs[2].line_segs.clear();
        }),
        ("synthesized lines", synthesize),
        ("second definition", |doc| {
            let paragraph = &mut doc.sections[0].paragraphs[2];
            paragraph.controls.push(test_column_def(1, 0));
        }),
        ("late definition", |doc| {
            let paragraphs = &mut doc.sections[0].paragraphs;
            let moved = paragraphs[0].controls.pop().unwrap();
            paragraphs[1].controls.push(moved);
        }),
        ("parallel columns", |doc| definition(doc).kind = 2),
        ("right to left", |doc| definition(doc).direction = 1),
        ("keep with next", |doc| {
            for shape in &mut doc.header.para_shapes {
                shape.attr1 |= 1 << 17;
            }
        }),
        ("footnote", |doc| {
            control(doc, 2, ctrl_char::FOOTNOTE_ENDNOTE, *b"fn  ")
        }),
        ("endnote", |doc| {
            control(doc, 2, ctrl_char::FOOTNOTE_ENDNOTE, *b"en  ")
        }),
        ("later header", |doc| {
            control(doc, 2, ctrl_char::HEADER_FOOTER, *b"head")
        }),
        ("page number", |doc| {
            control(doc, 0, ctrl_char::PAGE_CONTROL, *b"nwno")
        }),
        ("hyperlink", |doc| {
            control(doc, 1, ctrl_char::FIELD_START, *b"%hlk")
        }),
        ("table", |doc| {
            let mut other = hwp_convert::from_markdown("| A |\n| - |\n| A |");
            let table = other.sections[0]
                .paragraphs
                .iter_mut()
                .flat_map(|paragraph| paragraph.controls.drain(..))
                .find(|control| matches!(control, Control::Table(_)))
                .expect("a table");
            push(doc, 2, ctrl_char::OBJECT, *b"tbl ", table);
        }),
    ];
    let cases = placed.iter().map(|case| (case, true));
    let mut wrong = Vec::new();
    for ((name, change), placed) in cases.chain(left_alone.iter().map(|case| (case, false))) {
        let mut doc = unequal_column_document(
            &[
                (0, Some((0, 13416, 0x3))),
                (COLUMN_BREAK, Some((0, 26837, 0))),
                (COLUMN_BREAK, Some((0, 13416, 0))),
            ],
            false,
        );
        change(&mut doc);
        let got = layout(&mut doc);
        for paragraph in &mut doc.sections[0].paragraphs {
            for control in &mut paragraph.controls {
                if let Control::Generic(control) = control
                    && let Some(def) = &mut control.column_def
                {
                    def.widths.clear();
                }
            }
        }
        if (got != layout(&mut doc)) != placed {
            wrong.push(name);
        }
    }
    assert!(
        wrong.is_empty(),
        "placed when it must not be, or the reverse: {wrong:?}"
    );
}

fn assert_two_column_body_transition(cached: bool) {
    use hwp_model::{BorderFill, Control, HwpUnit, LineSeg, ParaShapeId, Paragraph};
    use hwp_render::display::Item;

    const LEFT: u32 = 0x00a0_4010;
    const RIGHT: u32 = 0x0010_40a0;
    const GAP: i32 = 2268;
    let mut doc = hwp_convert::from_markdown("Preface\n\nLeft\n\nRight\n");
    let paragraphs = &mut doc.sections[0].paragraphs;
    let page = paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::SectionDef(section) => section.page.as_mut(),
            _ => None,
        })
        .expect("body page geometry");
    page.height = HwpUnit(
        page.margin_top.0
            + page.margin_header.0
            + 7500
            + page.margin_bottom.0
            + page.margin_footer.0,
    );
    let body_width = page.width.0 - page.margin_left.0 - page.margin_right.0;
    let right_x = (page.margin_left.0 + (body_width + GAP) / 2) as f32 / 100.0;
    paragraphs[0].controls.push(test_column_def(1, 0));
    paragraphs[1].header.break_type = 0x04;
    paragraphs[1].controls.push(test_column_def(2, GAP));
    for (index, color) in [(1, LEFT), (2, RIGHT)] {
        let mut shape = doc.header.para_shapes[paragraphs[index].para_shape.0 as usize].clone();
        shape.spacing_top = 0;
        shape.spacing_bottom = 0;
        doc.header.border_fills.push(BorderFill {
            bg_color: Some(color),
            fill_type: 1,
            ..BorderFill::default()
        });
        shape.border_fill_id = doc.header.border_fills.len() as u16;
        paragraphs[index].para_shape = ParaShapeId(doc.header.para_shapes.len() as u16);
        doc.header.para_shapes.push(shape);
    }
    if cached {
        for (index, v_pos) in [(1, 5000), (2, 300)] {
            paragraphs[index].line_segs.push(LineSeg {
                text_start: 0,
                v_pos,
                line_height: 1000,
                text_height: 1000,
                baseline_gap: 850,
                line_spacing: 600,
                col_start: 0,
                seg_width: (body_width - GAP) / 2,
                flags: 0x0006_0000,
            });
        }
    } else {
        paragraphs.splice(2..2, (0..3).map(|_| Paragraph::default()));
    }
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let find = |color| {
        list.pages
            .iter()
            .enumerate()
            .find_map(|(index, page)| {
                page.items.iter().find_map(|item| match item {
                    Item::Rect { x, fill, .. } if *fill == color => Some((index, *x)),
                    _ => None,
                })
            })
            .expect("body paragraph background is rendered")
    };
    let (left_page, _) = find(LEFT);
    let (right_page, x) = find(RIGHT);
    assert!(
        (x - right_x).abs() < 0.02,
        "right-column background x={x}, expected {right_x}"
    );
    assert_eq!(left_page, right_page, "the two columns share a page");
}

#[test]
fn body_column_transition_uses_the_right_column() {
    assert_two_column_body_transition(false);
}

#[test]
fn saved_column_reset_uses_the_right_column() {
    assert_two_column_body_transition(true);
}

const FRAGMENT_FILL: u32 = 0x00a0_4010;
const FRAGMENT_TOP: u32 = 0x0000_00ff;
const FRAGMENT_BOTTOM: u32 = 0x00ff_0000;

struct FragmentGeometry {
    left: f32,
    top: f32,
    width: f32,
    gap: f32,
}

fn cacheless_background_document(two_columns: bool) -> (hwp_model::Document, FragmentGeometry) {
    use hwp_model::{
        BorderFill, BorderLine, Control, HwpChar, HwpUnit, TabDef, TabItem, ctrl_char,
    };
    const GAP: i32 = 2268;
    let mut doc = hwp_convert::from_markdown("Preface\n\nFragment\n");
    let paragraphs = &mut doc.sections[0].paragraphs;
    let page_def = paragraphs[0]
        .controls
        .iter_mut()
        .find_map(|control| match control {
            Control::SectionDef(section) => section.page.as_mut(),
            _ => None,
        })
        .expect("body page geometry");
    let top = page_def.margin_top.0 + page_def.margin_header.0;
    page_def.height = HwpUnit(top + 7000 + page_def.margin_bottom.0 + page_def.margin_footer.0);
    let left = page_def.margin_left.0 as f32 / 100.0;
    let body_width =
        (page_def.width.0 - page_def.margin_left.0 - page_def.margin_right.0) as f32 / 100.0;
    let top = top as f32 / 100.0;
    let gap = GAP as f32 / 100.0;
    let width = if two_columns {
        (body_width - gap) / 2.0
    } else {
        body_width
    };
    if two_columns {
        paragraphs[0].controls.push(test_column_def(1, 0));
        paragraphs[1].controls.push(test_column_def(2, GAP));
    }
    let paragraph = &mut paragraphs[1];
    paragraph.header.break_type = 0x04;
    paragraph.line_segs.clear();
    // Each line paints a tab leader without any font. Five fixed-height lines
    // split 3 + 2 in the 70 pt body.
    paragraph.chars.clear();
    for i in 0..5 {
        if i > 0 {
            paragraph
                .chars
                .push(HwpChar::CharCtrl(ctrl_char::LINE_BREAK));
        }
        paragraph.chars.push(HwpChar::InlineCtrl {
            code: ctrl_char::TAB,
            payload: vec![0; 12],
        });
    }
    doc.header.tab_stops = vec![TabDef {
        attr: 0,
        items: vec![TabItem {
            pos: 3000,
            kind: 0,
            fill: 3,
        }],
    }];
    let mut sides = [BorderLine::default(); 4];
    sides[2] = BorderLine {
        line_type: 1,
        width: 1,
        color: FRAGMENT_TOP,
    };
    sides[3] = BorderLine {
        line_type: 1,
        width: 1,
        color: FRAGMENT_BOTTOM,
    };
    doc.header.border_fills.push(BorderFill {
        bg_color: Some(FRAGMENT_FILL),
        sides,
        fill_type: 1,
        ..Default::default()
    });
    let shape = &mut doc.header.para_shapes[paragraph.para_shape.0 as usize];
    shape.border_fill_id = doc.header.border_fills.len() as u16;
    shape.tab_def_id = 0;
    shape.spacing_top = 400;
    shape.spacing_bottom = 0;
    shape.line_spacing_type = 1;
    shape.line_spacing = 4000;
    (
        doc,
        FragmentGeometry {
            left,
            top,
            width,
            gap,
        },
    )
}

fn assert_cacheless_background_slices(two_columns: bool) {
    use hwp_render::display::Item;

    let (
        doc,
        FragmentGeometry {
            left,
            top,
            width,
            gap,
        },
    ) = cacheless_background_document(two_columns);
    // The preface may share the shape. Keep its page outside the slice assertions.
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let mut slices: Vec<_> = list
        .pages
        .iter()
        .enumerate()
        .skip(1)
        .flat_map(|(page, list)| {
            list.items.iter().filter_map(move |item| match item {
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: FRAGMENT_FILL,
                } => Some((page, *x, *y, *w, *h)),
                _ => None,
            })
        })
        .collect();
    assert_eq!(
        slices.len(),
        2,
        "both cacheless fragments must draw a background slice: {slices:?}"
    );
    slices.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let second_page = if two_columns { 1 } else { 2 };
    let second_x = if two_columns {
        left + width + gap
    } else {
        left
    };
    for (got, (page, x, y, h)) in slices.iter().zip([
        (1, left, top + 2.0, 56.0),
        (second_page, second_x, top, 36.0),
    ]) {
        assert_eq!(got.0, page);
        assert!(
            (got.1 - x).abs() < 0.01
                && (got.2 - y).abs() < 0.01
                && (got.3 - width).abs() < 0.01
                && (got.4 - h).abs() < 0.01,
            "slice bounds {got:?}, expected {:?}",
            (page, x, y, width, h)
        );
    }
    for (color, page, y) in [
        (FRAGMENT_TOP, 1, top + 2.0),
        (FRAGMENT_BOTTOM, second_page, top + 36.0),
    ] {
        let edges: Vec<_> = list
            .pages
            .iter()
            .enumerate()
            .skip(1)
            .flat_map(|(i, p)| {
                p.items.iter().filter_map(move |item| match item {
                    Item::Path {
                        commands,
                        stroke: Some(stroke),
                        ..
                    } if stroke.color == color => match commands.first() {
                        Some(hwp_render::display::PathCmd::MoveTo(_, y)) => Some((i, *y)),
                        _ => None,
                    },
                    _ => None,
                })
            })
            .collect();
        assert_eq!(edges.len(), 1, "each outside edge is drawn once: {edges:?}");
        assert!(
            edges[0].0 == page && (edges[0].1 - y).abs() < 0.25,
            "edge {edges:?}, expected page {page} y {y}"
        );
    }
}

#[test]
fn cacheless_background_slices_across_pages() {
    assert_cacheless_background_slices(false);
}

#[test]
fn cacheless_background_slices_across_columns() {
    assert_cacheless_background_slices(true);
}

#[test]
fn behind_picture_paints_below_the_intermediate_cacheless_background() {
    use hwp_model::{BinRef, BinStream, Control, GsoPlacement, HwpUnit, Picture, TextWrap};
    use hwp_render::display::Item;

    let (mut doc, geometry) = cacheless_background_document(false);
    let name = "background-order-picture".to_owned();
    doc.bin_streams.push(BinStream {
        name: name.clone(),
        data: vec![0; 16],
    });
    let paragraphs = &mut doc.sections[0].paragraphs;
    paragraphs[1].header.break_type = 0;
    paragraphs[0].controls.push(Control::Picture(Picture {
        instance_id: None,
        common_data: Vec::new(),
        width: HwpUnit(15000),
        height: HwpUnit(5000),
        treat_as_char: false,
        z_order: 0,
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
        placement: Some(GsoPlacement {
            vert_rel_to: 1,
            horz_rel_to: 1,
            text_wrap: TextWrap::BehindText,
            ..Default::default()
        }),
        caption: None,
        bin_ref: BinRef::ItemRef(name),
        extras: Vec::new(),
    }));
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let first_page = &list.pages[0].items;
    let intermediate_fill = first_page.iter().position(|item| {
        matches!(item, Item::Rect {fill: FRAGMENT_FILL, y, ..} if *y > geometry.top + 2.01)
    }).expect("split paragraph has a fill on the first page");
    let picture = first_page
        .iter()
        .position(|item| matches!(item, Item::Image { .. }))
        .expect("behind picture must draw on the first page");
    assert!(
        picture < intermediate_fill,
        "the intermediate background must paint above the behind picture: fill {intermediate_fill}, image {picture}"
    );
}

const TABLE_FILL: u32 = 0x0010_a040;

/// A background slice: (page, x, y, w, h).
type Slice = (usize, f32, f32, f32, f32);

/// #723 setup: the cacheless fragment paragraph keeps `lines` of its five 40 pt tab-leader
/// lines and anchors a table of `rows` rows, 50 pt each, in a 70 pt body. The table starts at
/// the paragraph's top on the page its text ends on, so a second row always splits onto the
/// next page. Returns the layout and each background slice as (page, x, y, w, h).
fn table_split_background(
    lines: usize,
    rows: usize,
    cached_cell_lines: Option<usize>,
) -> (
    hwp_render::display::DisplayList,
    Vec<Slice>,
    FragmentGeometry,
) {
    let (doc, geometry) = table_split_document(lines, rows, cached_cell_lines);
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let slices = background_slices(&list);
    (list, slices, geometry)
}

/// The document `table_split_background` lays out; the table is the fragment paragraph's
/// last control.
fn table_split_document(
    lines: usize,
    rows: usize,
    cached_cell_lines: Option<usize>,
) -> (hwp_model::Document, FragmentGeometry) {
    use hwp_model::{Control, HwpChar, HwpUnit};

    let (mut doc, geometry) = cacheless_background_document(false);
    let paragraph = &mut doc.sections[0].paragraphs[1];
    let keep = paragraph
        .chars
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, HwpChar::InlineCtrl { .. }))
        .nth(lines - 1)
        .map(|(i, _)| i + 1)
        .expect("setup: enough lines");
    paragraph.chars.truncate(keep);
    let table_doc = hwp_convert::from_markdown("| a |\n| --- |\n| 1 |\n");
    let mut table = table_doc.sections[0]
        .paragraphs
        .iter()
        .flat_map(|paragraph| &paragraph.controls)
        .find_map(|control| match control {
            Control::Table(table) => Some(table.clone()),
            _ => None,
        })
        .expect("setup: a markdown table");
    assert_eq!(table.rows, 2, "setup: a header row and a body row");
    let template = table.cells[1].clone();
    if rows == 1 {
        table.cells.retain(|cell| cell.row == 0);
        table.row_cell_counts.truncate(1);
    }
    for row in 2..rows {
        let mut cell = template.clone();
        cell.row = row as u16;
        table.cells.push(cell);
        table.row_cell_counts.push(1);
    }
    table.rows = rows as u16;
    // A fill of its own, so the table's cells are not read as background slices.
    doc.header.border_fills.push(hwp_model::BorderFill {
        bg_color: Some(TABLE_FILL),
        fill_type: 1,
        ..Default::default()
    });
    let table_fill = hwp_model::BorderFillId(doc.header.border_fills.len() as u16);
    table.border_fill = table_fill;
    for cell in &mut table.cells {
        cell.height = HwpUnit(5000);
        cell.border_fill = table_fill;
        for paragraph in &mut cell.paragraphs {
            paragraph.chars.clear();
            paragraph.line_segs.clear();
        }
    }
    if let Some(cached) = cached_cell_lines {
        // A CELL-split table (attr bits 0-1 = 2) whose one row runs past the body: its cached
        // 10 pt lines split the row inside the cell, through the CELL emitter.
        table.attr = (table.attr & !3) | 2;
        let cell = &mut table.cells[0];
        cell.height = HwpUnit(cached as i32 * 1000);
        cell.paragraphs = vec![cached_cell_paragraph(cached)];
    }
    doc.sections[0].paragraphs[1]
        .controls
        .push(Control::Table(table));
    (doc, geometry)
}

/// Every background slice of the fragment paragraph as (page, x, y, w, h).
fn background_slices(list: &hwp_render::display::DisplayList) -> Vec<Slice> {
    use hwp_render::display::Item;
    // The preface may share the shape. Keep its page outside the slice assertions.
    list.pages
        .iter()
        .enumerate()
        .skip(1)
        .flat_map(|(page, list)| {
            list.items.iter().filter_map(move |item| match item {
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: FRAGMENT_FILL,
                } => Some((page, *x, *y, *w, *h)),
                _ => None,
            })
        })
        .collect()
}

/// The first table row's bottom on `page`, from its cell fill.
fn first_table_row_bottom(list: &hwp_render::display::DisplayList, page: usize) -> f32 {
    list.pages[page]
        .items
        .iter()
        .find_map(|item| match item {
            hwp_render::display::Item::Rect {
                y,
                h,
                fill: TABLE_FILL,
                ..
            } => Some(y + h),
            _ => None,
        })
        .expect("setup: a table row on the page")
}

/// Each outside edge of the fragment paragraph is drawn once, on the given page.
fn assert_fragment_edges(list: &hwp_render::display::DisplayList, first: usize, last: usize) {
    for (color, page) in [(FRAGMENT_TOP, first), (FRAGMENT_BOTTOM, last)] {
        let edges: Vec<usize> = list
            .pages
            .iter()
            .enumerate()
            .skip(1)
            .flat_map(|(i, p)| {
                p.items.iter().filter_map(move |item| match item {
                    hwp_render::display::Item::Path {
                        stroke: Some(stroke),
                        ..
                    } if stroke.color == color => Some(i),
                    _ => None,
                })
            })
            .collect();
        assert_eq!(
            edges,
            vec![page],
            "edge {color:#x} is drawn once, on page {page}"
        );
    }
}

/// #723: the text of a cacheless paragraph runs from one page onto a second, and its attached
/// table then splits from the second page onto a third. The page the table's page break
/// finishes keeps the open text fragment's background, down to the table row drawn there.
#[test]
fn attached_table_split_keeps_the_open_background_fragment() {
    let (
        list,
        slices,
        FragmentGeometry {
            left, top, width, ..
        },
    ) = table_split_background(5, 2, None);
    assert_eq!(
        list.pages.len(),
        4,
        "setup: text on pages 1-2, the table split onto 3: {slices:?}"
    );
    let on = |page: usize| slices.iter().filter(|s| s.0 == page).collect::<Vec<_>>();
    assert_eq!(on(1).len(), 1, "the first fragment: {slices:?}");
    let second = on(2);
    assert_eq!(
        second.len(),
        1,
        "the page the table's break finishes keeps its fragment: {slices:?}"
    );
    let &(_, x, y, w, h) = second[0];
    assert!(
        (x - left).abs() < 0.01 && (y - top).abs() < 0.01 && (w - width).abs() < 0.01,
        "second fragment {:?}, expected x {left} y {top} w {width}",
        second[0]
    );
    let row_bottom = first_table_row_bottom(&list, 2);
    assert!(
        y + h >= row_bottom - 0.01,
        "the fragment reaches the table row on its page: bottom {} < row bottom {row_bottom}",
        y + h
    );
    assert_eq!(
        on(3).len(),
        1,
        "the final page keeps exactly one slice: {slices:?}"
    );
    assert_fragment_edges(&list, 1, 3);
}

/// #723: the same rule when the text fits one page: the table's first row shares that page and
/// its second row splits onto the next, so the text's page keeps its fragment.
#[test]
fn attached_table_split_keeps_a_single_page_text_fragment() {
    let (list, slices, FragmentGeometry { top, .. }) = table_split_background(1, 2, None);
    assert_eq!(
        list.pages.len(),
        3,
        "setup: text on page 1, the table split onto 2: {slices:?}"
    );
    let first: Vec<_> = slices.iter().filter(|s| s.0 == 1).collect();
    assert_eq!(
        first.len(),
        1,
        "the text's page keeps its fragment: {slices:?}"
    );
    let &(_, _, y, _, h) = first[0];
    assert!(
        (y - (top + 2.0)).abs() < 0.01,
        "fragment top {y}, expected {}",
        top + 2.0
    );
    let row_bottom = first_table_row_bottom(&list, 1);
    assert!(
        y + h >= row_bottom - 0.01,
        "the fragment reaches the table row on its page: bottom {} < row bottom {row_bottom}",
        y + h
    );
    assert_eq!(
        slices.iter().filter(|s| s.0 == 2).count(),
        1,
        "the final page: {slices:?}"
    );
    assert_fragment_edges(&list, 1, 2);
}

/// #723: no fragment is drawn twice. A table split over several pages leaves at most one
/// background slice on each page, and exactly one on the final page.
#[test]
fn attached_table_split_draws_each_background_fragment_once() {
    let (list, slices, _) = table_split_background(5, 3, None);
    let last = list.pages.len() - 1;
    assert_eq!(
        last, 4,
        "setup: text on pages 1-2, the table over 2-4: {slices:?}"
    );
    for page in 1..=last {
        let count = slices.iter().filter(|s| s.0 == page).count();
        assert!(count <= 1, "page {page} draws {count} slices: {slices:?}");
    }
    assert_eq!(
        slices.iter().filter(|s| s.0 == last).count(),
        1,
        "the final page: {slices:?}"
    );
    assert_eq!(
        slices.iter().map(|s| s.0).collect::<Vec<_>>(),
        vec![1, 2, last],
        "the two text fragments and the final page: {slices:?}"
    );
    assert_fragment_edges(&list, 1, last);
}

/// #723, the CELL emitter: a CELL-split table whose one row's cached lines run past the body
/// splits inside the row. The text's page keeps its fragment down to the cell part drawn there.
#[test]
fn cell_split_table_keeps_the_open_background_fragment() {
    let (list, slices, FragmentGeometry { top, .. }) = table_split_background(1, 1, Some(12));
    assert!(
        list.pages.len() >= 3,
        "setup: the row splits onto another page: {slices:?}"
    );
    let first: Vec<_> = slices.iter().filter(|s| s.0 == 1).collect();
    assert_eq!(
        first.len(),
        1,
        "the text's page keeps its fragment: {slices:?}"
    );
    let &(_, _, y, _, h) = first[0];
    assert!(
        (y - (top + 2.0)).abs() < 0.01,
        "fragment top {y}, expected {}",
        top + 2.0
    );
    let part_bottom = first_table_row_bottom(&list, 1);
    assert!(
        part_bottom > top + 36.0,
        "setup: the cell part on the text's page runs below the text line ({part_bottom})"
    );
    assert!(
        y + h >= part_bottom - 0.01,
        "the fragment reaches the cell part on its page: bottom {} < part bottom {part_bottom}",
        y + h
    );
    let last = list.pages.len() - 1;
    assert_eq!(
        slices.iter().filter(|s| s.0 == last).count(),
        1,
        "the final page: {slices:?}"
    );
    assert_fragment_edges(&list, 1, last);
}

/// #723 keeps rule B11 (#644): a table-only inline anchor whose table moves whole to the next
/// page takes its one line along, so the page it leaves draws no background slice and the
/// destination draws exactly one.
#[test]
fn whole_moved_table_only_anchor_keeps_its_background_on_the_destination() {
    use hwp_render::display::Item;
    const ANCHOR_FILL: u32 = 0x0040_10a0;

    let layout_with = |filler: usize| {
        let mut doc = 표_분할_문서(0, 1, 40, 0, true, filler);
        doc.header.border_fills.push(hwp_model::BorderFill {
            bg_color: Some(ANCHOR_FILL),
            fill_type: 1,
            ..Default::default()
        });
        let anchor = doc.sections[0].paragraphs.len() - 1;
        let paragraph = &mut doc.sections[0].paragraphs[anchor];
        let mut shape = doc.header.para_shapes[paragraph.para_shape.0 as usize].clone();
        shape.border_fill_id = doc.header.border_fills.len() as u16;
        doc.header.para_shapes.push(shape);
        paragraph.para_shape = hwp_model::ParaShapeId((doc.header.para_shapes.len() - 1) as u16);
        paragraph.line_segs.clear();
        // The table's own extended-control character, as a saved table-only anchor carries:
        // the paragraph has one (table) line rather than none.
        let index = paragraph
            .controls
            .iter()
            .position(|c| matches!(c, hwp_model::Control::Table(_)))
            .expect("setup: the anchor's table");
        paragraph.chars = vec![hwp_model::HwpChar::ExtCtrl {
            code: 11,
            ctrl_id: *b"tbl ",
            payload: vec![0; 12],
            ctrl_index: Some(index as u32),
        }];
        hwp_render::layout::layout_document(
            &doc,
            &mut hwp_render::FontStore::new_isolated(),
            &mut hwp_render::RenderIssueAccumulator::new(),
        )
    };
    let fills = |list: &hwp_render::display::DisplayList, color: u32| {
        list.pages
            .iter()
            .enumerate()
            .flat_map(|(page, p)| {
                p.items.iter().filter_map(move |item| match item {
                    Item::Rect { fill, .. } if *fill == color => Some(page),
                    _ => None,
                })
            })
            .collect::<Vec<_>>()
    };
    // The fewest filler paragraphs that push the 40 pt table off the first page.
    let list = (0..400)
        .map(layout_with)
        .find(|list| list.pages.len() == 2 && fills(list, 0x00C8_C8C8) == vec![1])
        .expect("setup: some filler moves the table whole to the second page");
    assert_eq!(
        fills(&list, ANCHOR_FILL),
        vec![1],
        "the background stays with the moved table: none on the page it left, one on the destination"
    );
}

/// #723: the split page's background is drawn while the table's segment is still open. Its
/// border paths belong to the paragraph, so the table's segment box on that page is its own
/// row grid, not the paragraph's wider border.
#[test]
fn attached_table_split_keeps_the_border_out_of_the_table_segment() {
    assert_split_table_segment_matches_grid(Some(2), false);
}

/// #729: a paragraph's final fill is inserted after the table span has closed.
#[test]
fn attached_table_split_keeps_the_final_fill_out_of_the_table_segment() {
    assert_split_table_segment_matches_grid(None, false);
}

#[test]
fn cached_anchor_table_split_keeps_the_final_fill_out_of_the_table_segment() {
    assert_split_table_segment_matches_grid(None, true);
}

fn assert_split_table_segment_matches_grid(page: Option<usize>, cached: bool) {
    use hwp_model::{BorderLine, Control, HwpUnit};
    use hwp_render::display::Item;
    use hwp_render::segment_map::kind;

    let (mut doc, _) = table_split_document(if cached { 1 } else { 5 }, 2, None);
    if cached {
        doc.sections[0].paragraphs[1].line_segs = cached_cell_paragraph(1).line_segs;
    }
    // Side borders, so the middle fragment draws border paths, and a table narrower than the
    // paragraph, so a border inside the table's range would widen its box.
    let fill = doc.header.border_fills.len() - 2;
    for side in &mut doc.header.border_fills[fill].sides[..2] {
        *side = BorderLine {
            line_type: 1,
            width: 1,
            color: FRAGMENT_TOP,
        };
    }
    let Some(Control::Table(table)) = doc.sections[0].paragraphs[1].controls.last_mut() else {
        unreachable!("table_split_document pushes the table last")
    };
    for cell in &mut table.cells {
        cell.width = HwpUnit(5000);
    }
    let (list, map) = hwp_render::layout::layout_document_with_segments(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let verify_continuation = page.is_none();
    let page = page.unwrap_or(list.pages.len() - 1);
    if verify_continuation {
        assert!(
            (0..page).any(|index| map.page(index).any(|row| row.kind == kind::TABLE)),
            "setup: the table starts on an earlier page"
        );
    }
    let grid = list.pages[page]
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Rect {
                x,
                y,
                w,
                h,
                fill: TABLE_FILL,
            } => Some((*x, *y, x + w, y + h)),
            _ => None,
        })
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        .expect("setup: the table row on the selected page");
    assert!(
        grid.2 - grid.0 < 100.0,
        "setup: the table is narrow ({grid:?})"
    );
    let side_paths = list.pages[page]
        .items
        .iter()
        .filter(
            |item| matches!(item, Item::Path { stroke: Some(s), .. } if s.color == FRAGMENT_TOP),
        )
        .count();
    assert!(
        side_paths > 0,
        "setup: the split page draws the side borders"
    );
    let table_box = map
        .page(page)
        .find(|row| row.kind == kind::TABLE)
        .and_then(|row| row.bbox)
        .expect("the table has a segment on the split page");
    for (got, want) in [
        (table_box.x0, grid.0),
        (table_box.y0, grid.1),
        (table_box.x1, grid.2),
        (table_box.y1, grid.3),
    ] {
        assert!(
            (got - want).abs() < 0.6,
            "the table's segment box {table_box:?} is its row grid {grid:?}"
        );
    }
}

/// #723: attached tables stack. Text, then a table that fits, then one that moves whole: the
/// second table's page break closes the fragment below the first table, not at the text bottom.
#[test]
fn attached_table_move_keeps_an_earlier_table_inside_the_fragment() {
    assert_earlier_table_inside_the_fragment(0);
}

/// The same with 10 pt of space-after: the first table ends below the text but inside that
/// space, which the paragraph's content bottom already holds.
#[test]
fn attached_table_move_keeps_an_earlier_table_inside_the_fragment_past_space_after() {
    assert_earlier_table_inside_the_fragment(2000);
}

fn assert_earlier_table_inside_the_fragment(space_after: i32) {
    use hwp_model::{Control, HwpUnit};

    let (mut doc, _) = table_split_document(5, 1, None);
    let shape = doc.sections[0].paragraphs[1].para_shape.0 as usize;
    doc.header.para_shapes[shape].spacing_bottom = space_after;
    let paragraph = &mut doc.sections[0].paragraphs[1];
    let Some(Control::Table(first)) = paragraph.controls.last_mut() else {
        unreachable!("table_split_document pushes the table last")
    };
    // 45 pt from the paragraph's top on the text's last page ends below the 36 pt of text;
    // the second, 50 pt table no longer fits the 70 pt body after it and moves whole.
    first.cells[0].height = HwpUnit(4500);
    let mut second = first.clone();
    second.cells[0].height = HwpUnit(5000);
    paragraph.controls.push(Control::Table(second));
    let list = hwp_render::layout::layout_document(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let slices = background_slices(&list);
    assert_eq!(
        list.pages.len(),
        4,
        "setup: the second table moves to page 3: {slices:?}"
    );
    let first_bottom = first_table_row_bottom(&list, 2);
    let on_two: Vec<_> = slices.iter().filter(|s| s.0 == 2).collect();
    assert_eq!(
        on_two.len(),
        1,
        "the text's last page keeps its fragment: {slices:?}"
    );
    let &(_, _, y, _, h) = on_two[0];
    assert!(
        y + h >= first_bottom - 0.01,
        "the fragment reaches the earlier table: bottom {} < table bottom {first_bottom}",
        y + h
    );
}

/// #723: a fragment whose line paints nothing (one tab, no leader) saves an insertion point
/// equal to the first item of the table opened after it. The fill drawn there at the table's
/// page break still belongs to the paragraph. On a split, the table's segment box is its row
/// grid; on a whole move, the table gets no segment on the page it left.
fn assert_fill_stays_with_a_host_that_painted_nothing(whole_move: bool) {
    use hwp_model::{Control, HwpUnit};
    use hwp_render::display::Item;
    use hwp_render::segment_map::kind;

    let (mut doc, _) = table_split_document(1, if whole_move { 1 } else { 2 }, None);
    // The one tab keeps a text line (not a table-only anchor); without a leader it draws nothing.
    doc.header.tab_stops[0].items[0].fill = 0;
    if whole_move {
        // Space before lowers the paragraph's top, so its 60 pt table no longer fits the 70 pt
        // body below it and moves whole to the next page.
        let shape = doc.sections[0].paragraphs[1].para_shape.0 as usize;
        doc.header.para_shapes[shape].spacing_top = 3000;
    }
    // Narrower than the fill, so a fill inside the table's range would widen its box.
    let Some(Control::Table(table)) = doc.sections[0].paragraphs[1].controls.last_mut() else {
        unreachable!("table_split_document pushes the table last")
    };
    for cell in &mut table.cells {
        cell.width = HwpUnit(5000);
        if whole_move {
            cell.height = HwpUnit(6000);
        }
    }
    let (list, map) = hwp_render::layout::layout_document_with_segments(
        &doc,
        &mut hwp_render::FontStore::new_isolated(),
        &mut hwp_render::RenderIssueAccumulator::new(),
    );
    let grid = |page: usize| {
        list.pages[page]
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Rect {
                    x,
                    y,
                    w,
                    h,
                    fill: TABLE_FILL,
                } => Some((*x, *y, x + w, y + h)),
                _ => None,
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
    };
    let slices = background_slices(&list);
    assert!(
        slices.iter().any(|s| s.0 == 1),
        "setup: the host's page 1 draws its fill: {slices:?}"
    );
    let table_row = map.page(1).find(|row| row.kind == kind::TABLE);
    if whole_move {
        assert!(grid(1).is_none(), "setup: the table drew nothing on page 1");
        assert!(
            table_row.is_none(),
            "the moved table has no segment on the page it left: {table_row:?}"
        );
    } else {
        let grid = grid(1).expect("setup: the table's first row on page 1");
        assert!(
            grid.2 - grid.0 < 100.0,
            "setup: the table is narrow ({grid:?})"
        );
        let table_box = table_row
            .and_then(|row| row.bbox)
            .expect("the table has a segment on the split page");
        assert!(
            (table_box.x0 - grid.0).abs() < 0.6
                && (table_box.x1 - grid.2).abs() < 0.6
                && (table_box.y0 - grid.1).abs() < 0.6
                && (table_box.y1 - grid.3).abs() < 0.6,
            "the table's segment box {table_box:?} is its row grid {grid:?}, not the fill"
        );
    }
}

#[test]
fn attached_table_split_keeps_the_fill_with_a_host_that_painted_nothing() {
    assert_fill_stays_with_a_host_that_painted_nothing(false);
}

#[test]
fn attached_table_move_keeps_the_fill_with_a_host_that_painted_nothing() {
    assert_fill_stays_with_a_host_that_painted_nothing(true);
}
