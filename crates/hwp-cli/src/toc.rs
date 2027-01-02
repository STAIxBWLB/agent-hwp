//! Two-pass TOC page backfill (#620): the layout pass lives here, in `hwp-cli`, because
//! `hwp-convert` (which builds the TOC) and `hwp-render` (which paginates) must not depend on
//! each other (invariant 1).
//!
//! [`backfill`] lays the document out with the same pass behind `render --layout-json`, reads
//! the 0-based page each TOC heading paragraph lands on from the segment map, converts it to the
//! displayed body page (the body restarts at page 1 after the TOC's page), and writes the
//! numbers into the TOC. Writing digits can change the TOC's own line breaks, so it lays out
//! again until the page numbers stop changing (a fixed point), bounded by [`MAX_PASSES`].
//!
//! Each pass measures the document as the output is published: the caller's `published`
//! closure writes the IR with the very writer that later publishes it and reads it back, so the
//! layout runs on exactly what a reader of the output file (and `render --layout-json` on it)
//! sees, and the caller publishes the measured document itself, never a re-read copy. An HWP5
//! writer synthesizes line-segment caches, so the in-memory IR alone can paginate differently.

use std::path::PathBuf;

use hwp_convert::report_blocks::{TocPlan, fill_toc};
use hwp_model::Document;

/// Layout passes before the backfill gives up on reaching a fixed point.
pub const MAX_PASSES: usize = 4;

/// What [`backfill`] did, for the caller's warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocBackfill {
    /// The displayed body page of each TOC entry, in TOC order.
    pub pages: Vec<u32>,
    /// Layout passes run, the last one confirming the fixed point.
    pub passes: usize,
    /// Font requests the layout satisfied by substitution or not at all. Pagination under
    /// substituted metrics can differ from Hangul's, so the caller warns when this is non-zero.
    pub font_fallbacks: u64,
}

/// Where the layout pass takes its fonts from: directories (the CLI, like `render`) or exact
/// font files with no system fallback (hermetic MCP compose, like the isolated HWP writer).
#[derive(Debug, Clone, Copy)]
pub enum TocFonts<'a> {
    Dirs(&'a [PathBuf]),
    Isolated(&'a [PathBuf]),
}

/// How the caller names the TOC switch in messages: `--toc` for `new`, `report_blocks.toc` or
/// `report_blocks.body_toc` for `compose`, so a failure tells each user which option to turn off.
#[derive(Debug, Clone, Copy)]
pub struct TocLayout<'a> {
    pub fonts: TocFonts<'a>,
    pub switch: &'a str,
}

/// The 0-based physical page each paragraph of `paragraphs` (section, top-level index) starts
/// on, from one layout pass, plus the page the TOC is on and the pass's font fallback count.
/// With `toc`, the TOC must fit its page.
fn paragraph_pages(
    doc: &Document,
    layout: &TocLayout<'_>,
    paragraphs: &[(usize, usize)],
    toc: Option<&TocPlan>,
) -> anyhow::Result<(Vec<usize>, Option<usize>, u64)> {
    let switch = layout.switch;
    // `doc` here is the published (written and re-read) document.
    let mut store = match layout.fonts {
        TocFonts::Dirs(dirs) => {
            let mut store = hwp_render::FontStore::new();
            for dir in dirs {
                store.load_dir(dir);
            }
            store
        }
        TocFonts::Isolated(files) => {
            let mut store = hwp_render::FontStore::new_isolated();
            for file in files {
                store.load_file(file).map_err(|e| {
                    anyhow::anyhow!(
                        "{switch}: 레이아웃용 글꼴 파일을 읽을 수 없습니다: {} ({e})\n해결: 글꼴 파일 경로를 확인하거나 {switch}를 끄고 생성하세요",
                        file.display()
                    )
                })?;
            }
            store
        }
    };
    let mut warnings = hwp_render::RenderIssueAccumulator::new();
    let (list, map) =
        hwp_render::layout::layout_document_with_segments(doc, &mut store, &mut warnings);
    if map.truncated {
        anyhow::bail!(
            "{switch}: 레이아웃 세그먼트 기록이 상한에 걸려 쪽 번호를 확정할 수 없습니다\n해결: 문서를 나누어 생성하거나 {switch}를 끄고 생성하세요"
        );
    }
    // Font resolution records substitutions on the store's own accumulator; fold them in, as
    // `render` does, or the fallback count below would always read 0.
    warnings.absorb(store.issues.finish());
    let coverage = warnings.finish().font_coverage();
    let toc_page = match toc {
        Some(plan) => toc_fits_one_page(doc, &list, &map, plan, switch)?,
        None => None,
    };
    let mut pages = Vec::with_capacity(paragraphs.len());
    for &(section, index) in paragraphs {
        let para = paragraph_at(doc, section, index).ok_or_else(|| {
            anyhow::anyhow!(
                "{switch}: 게시본에서 목차가 가리키는 문단 {index}이 없습니다\n해결: {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
            )
        })?;
        let path = hwp_render::segment_id::SegmentPath {
            section,
            indices: vec![index],
        };
        let id = hwp_render::segment_id::paragraph_id(&path, para);
        let page = map
            .rows
            .iter()
            .filter(|row| row.id == id)
            .map(|row| row.page)
            .min()
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{switch}: 문단 {index}(제목 또는 본문 시작)의 쪽을 레이아웃에서 찾지 못했습니다\n해결: {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
                )
            })?;
        pages.push(page);
    }
    Ok((pages, toc_page, coverage.substituted + coverage.missing))
}

fn paragraph_at(doc: &Document, section: usize, index: usize) -> Option<&hwp_model::Paragraph> {
    doc.sections.get(section)?.paragraphs.get(index)
}

/// The page the TOC is on, `None` without its table. Refuses a TOC that does not fit on it. The
/// table is placed inline (treat as character), and an inline table never splits: the renderer
/// clips whatever runs past the page, so rows would be lost silently. Every cell of the table must
/// lie on the TOC's page inside the body box (above the bottom and footer margins). In a TOC that
/// closes the section before the body, so must the title, the paragraph before the table: a table
/// that fits only without its title moves to the next page and leaves the title. A TOC at the front
/// of the first section keeps being published that way.
fn toc_fits_one_page(
    doc: &Document,
    list: &hwp_render::display::DisplayList,
    map: &hwp_render::segment_map::SegmentMap,
    plan: &TocPlan,
    switch: &str,
) -> anyhow::Result<Option<usize>> {
    let (section, table_paragraph) = (plan.table_section, plan.table_paragraph);
    let Some(para) = paragraph_at(doc, section, table_paragraph) else {
        return Ok(None);
    };
    let Some((ci, hwp_model::Control::Table(table))) = para
        .controls
        .iter()
        .enumerate()
        .find(|(_, c)| matches!(c, hwp_model::Control::Table(_)))
    else {
        return Ok(None);
    };
    let table_path = hwp_render::segment_id::SegmentPath {
        section,
        indices: vec![table_paragraph, ci],
    };
    let table_id = hwp_render::segment_id::table_id(&table_path, table);
    let page = map
        .rows
        .iter()
        .filter(|r| r.id == table_id)
        .map(|r| r.page)
        .min();
    let closes_front = plan.body_section != section;
    let title = table_paragraph.checked_sub(1).filter(|_| closes_front);
    let title_apart = title.is_some_and(|index| {
        let path = hwp_render::segment_id::SegmentPath {
            section,
            indices: vec![index],
        };
        let id =
            hwp_render::segment_id::paragraph_id(&path, &doc.sections[section].paragraphs[index]);
        map.rows.iter().any(|r| r.id == id && Some(r.page) != page)
    });
    let rows = usize::from(table.rows);
    let mut text_limits = std::collections::HashMap::new();
    let clipped = table.cells.iter().enumerate().any(|(k, cell)| {
        let mut indices = table_path.indices.clone();
        indices.push(k);
        let mut path = hwp_render::segment_id::SegmentPath { section, indices };
        let id = hwp_render::segment_id::cell_id(&path, cell);
        let mut placed = map.rows.iter().filter(|r| r.id == id);
        match placed.next() {
            None => true,
            Some(row) => {
                let bottom = list
                    .pages
                    .get(row.page)
                    .map_or(0.0, |p| body_bottom_pt(doc, section, p.height_pt));
                if Some(row.page) != page
                    || placed.next().is_some()
                    || row.bbox.is_some_and(|b| b.y1 > bottom)
                {
                    return true;
                }
                if closes_front && let Some(bounds) = row.bbox {
                    // Each generated cell has a single paragraph and a solid border. The
                    // cell box starts half a stroke before the grid and grows with the text.
                    // Only the paragraph box gives the text edge without the right stroke.
                    let half_stroke = doc
                        .header
                        .border_fills
                        .get(usize::from(cell.border_fill.0).saturating_sub(1))
                        .map_or(0.0, |fill| fill.sides[0].width_mm() * 72.0 / 25.4 / 2.0);
                    let right = bounds.x0 + half_stroke + cell.width.to_pt() as f32;
                    for (i, paragraph) in cell.paragraphs.iter().enumerate() {
                        path.indices.push(i);
                        let id = hwp_render::segment_id::paragraph_id(&path, paragraph);
                        path.indices.pop();
                        text_limits.insert(id, (right, cell.col, paragraph));
                    }
                }
                false
            }
        }
    });
    if page.is_none() || clipped {
        anyhow::bail!(
            "{switch}: 목차 항목이 한 쪽을 넘습니다 (항목 {rows}개). 목차 표는 쪽을 넘겨 나뉘지 않아 넘친 항목이 잘립니다\n해결: 목차에 넣을 제목(`##`·`###`, 개요 2·개요 3)을 줄이거나 {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
        );
    }
    // Consult each paragraph once, and only if the whole table was placed.
    if closes_front {
        for row in &map.rows {
            let Some(&(right, col, paragraph)) = text_limits.get(&row.id) else {
                continue;
            };
            if row.bbox.is_some_and(|b| b.x1 > right) {
                if col == 0 && paragraph.own_text().contains(' ') {
                    anyhow::bail!(
                        "{switch}: 목차에 넣을 제목이 묶음 빈칸에서 줄을 나누지 못해 목차 칸을 넘습니다\n해결: 제목의 묶음 빈칸을 보통 빈칸으로 바꾸거나 제목을 줄이세요. 본문 앞 구역의 본문 폭을 넓혀도 됩니다"
                    );
                }
                let column = if col == 0 { "제목" } else { "쪽 번호" };
                anyhow::bail!(
                    "{switch}: 목차의 {column} 열에서 글자가 칸의 오른쪽 경계선을 넘습니다\n해결: 본문 앞 구역의 본문 폭을 넓히세요"
                );
            }
        }
    }
    if title_apart {
        anyhow::bail!(
            "{switch}: 목차 제목과 목차 표(항목 {rows}개)가 같은 쪽에 들어가지 않습니다\n해결: 본문 앞 구역의 쪽 높이를 늘리거나 위아래 여백을 줄이세요. 목차에 넣을 제목(개요 2·개요 3)을 줄여도 됩니다"
        );
    }
    Ok(page)
}

/// The bottom of `section`'s body box on a page `page_height_pt` tall: the limit the renderer
/// applies to an indivisible table (`layout.rs`, `page_h = body_bottom - body_top`). It uses the
/// same margin sums as `hwp_render::lineseg::body_box` (bottom margin plus footer margin), so a
/// TOC that ends over the footer or page-number band counts as not fitting. Without a page
/// definition the paper height is the bound: unreachable today, since every TOC document is
/// built with a section definition, so the renderer's `default_page()` fallback is not mirrored.
fn body_bottom_pt(doc: &Document, section: usize, page_height_pt: f32) -> f32 {
    doc.sections
        .get(section)
        .and_then(|s| s.section_def())
        .and_then(|d| d.page)
        .map_or(page_height_pt, |page| {
            let bottom_hu = page.margin_bottom.0 + page.margin_footer.0;
            page_height_pt - bottom_hu as f32 / 100.0
        })
}

/// Fills `plan`'s TOC in `doc` with each heading's displayed body page. Body pages count from 1
/// on the first body page, where the insertion restarts the page number, and keep counting through
/// later sections. That page is the one of the first body paragraph, or, when the body opens a
/// section of its own, the page after the TOC that closes the section before it.
pub fn backfill(
    doc: &mut Document,
    plan: &TocPlan,
    layout: &TocLayout<'_>,
    published: impl Fn(&Document) -> anyhow::Result<Document>,
) -> anyhow::Result<TocBackfill> {
    let switch = layout.switch;
    let mut targets: Vec<(usize, usize)> = plan
        .entries
        .iter()
        .map(|e| (e.section, e.paragraph))
        .collect();
    let own_section = plan.body_section != plan.table_section;
    if !own_section {
        targets.push((plan.body_section, plan.body_start));
    }
    let mut previous: Option<Vec<u32>> = None;
    let mut fallbacks = 0;
    for pass in 1..=MAX_PASSES {
        let (mut headings, toc_page, fb) =
            paragraph_pages(&published(doc)?, layout, &targets, Some(plan))?;
        fallbacks = fallbacks.max(fb);
        let body = if own_section {
            toc_page.map(|page| page + 1)
        } else {
            headings.pop()
        }
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{switch}: 게시본에서 목차 표를 찾지 못했습니다\n해결: {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
            )
        })?;
        let pages: Vec<u32> = headings
            .iter()
            .map(|&p| u32::try_from(p.saturating_sub(body) + 1).unwrap_or(u32::MAX))
            .collect();
        if previous.as_ref() == Some(&pages) {
            return Ok(TocBackfill {
                pages,
                passes: pass,
                font_fallbacks: fallbacks,
            });
        }
        fill_toc(doc, plan, &pages).map_err(|e| {
            anyhow::anyhow!(
                "{switch}: {e}\n해결: {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
            )
        })?;
        previous = Some(pages);
    }
    anyhow::bail!(
        "{switch}: 레이아웃 {MAX_PASSES}회 안에 목차 쪽 번호가 고정되지 않았습니다\n해결: 목차 항목을 줄이거나 {switch}를 끄고 생성한 뒤 한글에서 목차를 넣으세요"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With an isolated, empty font store every glyph run is a substitution or a miss, so the
    /// layout pass must report fallbacks. Before the store's own issues were absorbed the
    /// count was always 0 and the caller's warning could never fire.
    #[test]
    fn an_empty_isolated_font_store_reports_fallbacks() {
        let doc = hwp_convert::from_markdown("## 제목\n\n본문 문단입니다.\n");
        let layout = TocLayout {
            fonts: TocFonts::Isolated(&[]),
            switch: "--toc",
        };
        let (pages, _, fallbacks) =
            paragraph_pages(&doc, &layout, &[(0, 0)], None).expect("layout");
        assert_eq!(pages, [0]);
        assert!(fallbacks > 0, "fallbacks = {fallbacks}");
    }

    /// The fit check bounds the TOC by the body box, not the paper: a TOC whose last row ends
    /// over the footer band (below the body bottom, above the paper bottom) is refused. The
    /// same layout is checked against two page definitions that differ only in the bottom
    /// margin, so the result does not depend on fonts.
    #[test]
    fn a_toc_ending_over_the_footer_band_does_not_fit() {
        let mut md = String::new();
        for i in 1..=8 {
            md.push_str(&format!("## {i}장\n\n본문.\n\n"));
        }
        let mut doc = hwp_convert::from_markdown(&md);
        let plan = hwp_convert::report_blocks::insert_toc(&mut doc).expect("toc");
        let mut store = hwp_render::FontStore::new_isolated();
        let mut warnings = hwp_render::RenderIssueAccumulator::new();
        let (list, map) =
            hwp_render::layout::layout_document_with_segments(&doc, &mut store, &mut warnings);
        toc_fits_one_page(&doc, &list, &map, &plan, "--toc").expect("fits");

        let toc_bottom = map
            .rows
            .iter()
            .filter(|r| r.page == 0)
            .filter_map(|r| r.bbox.map(|b| b.y1))
            .fold(0.0_f32, f32::max);
        let paper = list.pages[0].height_pt;
        assert!(toc_bottom + 20.0 < paper, "{toc_bottom} vs {paper}");
        // Move the body bottom to 10pt above the TOC's last row, keeping the paper.
        let mut tight = doc.clone();
        let page = tight.sections[0]
            .paragraphs
            .iter_mut()
            .flat_map(|p| &mut p.controls)
            .find_map(|c| match c {
                hwp_model::Control::SectionDef(sd) => sd.page.as_mut(),
                _ => None,
            })
            .expect("page def");
        let band_hu = ((paper - toc_bottom + 10.0) * 100.0) as i32;
        page.margin_bottom = hwp_model::HwpUnit(band_hu - page.margin_footer.0);
        let err = toc_fits_one_page(&tight, &list, &map, &plan, "--toc")
            .expect_err("a TOC over the footer band must not fit");
        assert!(
            err.to_string().contains("목차 항목이 한 쪽을 넘습니다"),
            "{err}"
        );
    }
}
