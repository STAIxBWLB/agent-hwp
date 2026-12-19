//! #877: the HWPX-native form of a table row in which no cell starts.
//!
//! Hancom refuses an HWPX table whose `rowCnt` is larger than the number of rows that own a
//! starting cell. When Hancom itself merges cells until a row owns no cell, it removes that row
//! (see `docs/design/07-hangul-compat-rules.md`, "HWPX tables with a row in which no cell
//! starts"). The writer writes tables as given; the creating and converting commands (`new`,
//! `paper build`, `convert` to `.hwpx`) apply [`project_covered_rows`] to the document once,
//! before anything is written, reported or verified, and refuse a table it would change that
//! holds a formula field ([`CoveredRowFormula`]). Every other command writes such a table as
//! before; issue #904 tracks them.

use hwp_model::{Control, Document, Paragraph, Table};

/// Rows of `table` (below `rowCnt`) in which no cell starts, ascending.
pub fn covered_rows(table: &Table) -> Vec<u16> {
    let mut starts = vec![false; usize::from(table.rows)];
    for cell in &table.cells {
        if let Some(slot) = starts.get_mut(usize::from(cell.row)) {
            *slot = true;
        }
    }
    (0..table.rows)
        .filter(|&r| !starts[usize::from(r)])
        .collect()
}

/// Whether [`drop_covered_rows`] changes `table`: it has a row in which no cell starts, it has at
/// least one cell, and every cell starts below `rowCnt`. A table with no cells, or with a cell at
/// or beyond `rowCnt`, is malformed rather than covered; it is left as it is so `validate` still
/// reports it (collapsing it could write `rowCnt="0"`).
pub fn projects(table: &Table) -> bool {
    !table.cells.is_empty()
        && table.cells.iter().all(|cell| cell.row < table.rows)
        && !covered_rows(table).is_empty()
}

/// Returns `table` without the rows in which no cell starts, or `None` when [`projects`] is false
/// (ordinary tables are written from the original unchanged).
///
/// Each dropped row shortens the row span of every cell covering it by one and moves the cells
/// below it up by one row. Cells, their content, widths and heights stay the same, so the visible
/// cells do not change. `row_cell_counts` is rebuilt for the new row count. A stored object height
/// that is not positive is replaced by the sum of the collapsed rows' heights, which is the value
/// the writer falls back to for such a table, so the projection equals what a reread returns.
/// Nested tables are not touched here; [`project_covered_rows`] walks them.
pub fn drop_covered_rows(table: &Table) -> Option<Table> {
    if !projects(table) {
        return None;
    }
    let covered = covered_rows(table);
    let mut out = table.clone();
    for cell in &mut out.cells {
        let start = cell.row;
        let end = u32::from(cell.row) + u32::from(cell.row_span);
        // `covered` is sorted: rows strictly above the cell, and rows strictly inside its span.
        let above = covered.partition_point(|&r| r < start);
        let through_start = covered.partition_point(|&r| r <= start);
        let before_end = covered.partition_point(|&r| u32::from(r) < end);
        let inside = before_end.saturating_sub(through_start) as u16;
        cell.row_span = cell.row_span.saturating_sub(inside).max(1);
        cell.row -= above as u16;
    }
    out.rows = table.rows - covered.len() as u16;
    let mut counts = vec![0u16; usize::from(out.rows)];
    for cell in &out.cells {
        if let Some(c) = counts.get_mut(usize::from(cell.row)) {
            *c = c.saturating_add(1);
        }
    }
    out.row_cell_counts = counts;
    // The writer's height fallback (`write_table`): a non-positive stored height is written as the
    // sum, per row, of the tallest single-row cell.
    if let Some(placement) = out.placement.as_mut()
        && placement.height <= 0
    {
        let mut row_h = vec![0i64; usize::from(out.rows.max(1))];
        for cell in &out.cells {
            if cell.row_span == 1
                && let Some(h) = row_h.get_mut(usize::from(cell.row))
            {
                *h = (*h).max(i64::from(cell.height.0));
            }
        }
        let total: i64 = row_h.iter().sum();
        if total > 0 {
            placement.height = i32::try_from(total).unwrap_or(i32::MAX);
        }
    }
    Some(out)
}

/// A table [`project_covered_rows`] would renumber holds a formula field (`%fmu`) in one of its
/// cells. Formula commands address cells by row (`=SUM(A3,B3)`), so renumbering the rows would
/// silently point the formula at other cells; the commands refuse such a document instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoveredRowFormula {
    /// Section index of the body paragraph that owns the table.
    pub section: usize,
    /// Index of that body paragraph within its section.
    pub paragraph: usize,
}

impl std::fmt::Display for CoveredRowFormula {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "셀이 시작하지 않는 행이 있는 표에 계산식 필드가 있어 HWPX로 쓸 수 없습니다 (구역 {} 문단 {}의 표): \
             행 번호를 당기면 계산식이 다른 셀을 가리킵니다\n\
             해결: {}",
            self.section, self.paragraph, FORMULA_ROUTE
        )
    }
}

/// The recovery route for a covered-row table holding a formula, shared with `validate`. Hancom
/// cannot open the `.hwpx` form of such a table, but it opens the `.hwp` form, which keeps the row.
pub const FORMULA_ROUTE: &str = "HWPX 입력이면 `ahwp convert <입력> -o <사본>.hwp`로 .hwp를 만들어(.hwp는 그 행을 유지해 한글이 엽니다) \
     한글에서 그 표의 병합을 고치고 계산식이 가리키는 셀을 확인해 저장한 뒤, 그 .hwp를 다시 .hwpx로 변환하세요. \
     `new --from`·`paper build` 입력이면 원본의 표 격자에서 모든 행에 셀이 시작하도록 고치세요";

impl std::error::Error for CoveredRowFormula {}

/// Applies [`drop_covered_rows`] in place to every table of `doc` the HWPX writer writes, nested
/// tables, captions and object paragraph lists included. Returns the number of tables changed.
/// A document in which every row owns a starting cell is left untouched.
///
/// Refuses, leaving `doc` untouched, when a table it would change holds a formula field in one of
/// its own cells ([`CoveredRowFormula`]).
pub fn project_covered_rows(doc: &mut Document) -> Result<usize, CoveredRowFormula> {
    check_covered_row_formulas(doc)?;
    let mut changed = 0;
    for section in &mut doc.sections {
        changed += project_paragraphs(&mut section.paragraphs);
    }
    Ok(changed)
}

/// The check [`project_covered_rows`] runs before changing anything, without changing `doc`:
/// `Err` names the first body paragraph that owns a table [`projects`] holds and that has a
/// formula field in its own cells ([`holds_formula`]). Batch `convert` runs it over every input
/// before writing any output.
pub fn check_covered_row_formulas(doc: &Document) -> Result<(), CoveredRowFormula> {
    for (s, section) in doc.sections.iter().enumerate() {
        for (p, paragraph) in section.paragraphs.iter().enumerate() {
            if formula_in_projected_table(std::slice::from_ref(paragraph)) {
                return Err(CoveredRowFormula {
                    section: s,
                    paragraph: p,
                });
            }
        }
    }
    Ok(())
}

/// Whether one of `table`'s own cells holds a formula field (`%fmu`) directly in its paragraphs.
/// A formula in a table nested inside a cell addresses that nested table instead.
pub fn holds_formula(table: &Table) -> bool {
    table.cells.iter().any(|cell| {
        cell.paragraphs.iter().any(|p| {
            p.controls
                .iter()
                .any(|c| matches!(c, Control::Generic(g) if &g.ctrl_id == b"%fmu"))
        })
    })
}

/// Whether `paragraphs` (and everything [`project_paragraphs`] walks below them) hold a table that
/// [`projects`] and that has a formula field directly in one of its cells' paragraphs. A formula
/// in a table nested inside a cell addresses that nested table, which is checked on its own.
fn formula_in_projected_table(paragraphs: &[Paragraph]) -> bool {
    paragraphs.iter().any(|paragraph| {
        paragraph.controls.iter().any(|control| match control {
            Control::Table(table) => {
                (projects(table) && holds_formula(table))
                    || table
                        .caption
                        .as_ref()
                        .is_some_and(|c| formula_in_projected_table(&c.paragraphs))
                    || table
                        .cells
                        .iter()
                        .any(|cell| formula_in_projected_table(&cell.paragraphs))
            }
            Control::Picture(picture) => picture
                .caption
                .as_ref()
                .is_some_and(|c| formula_in_projected_table(&c.paragraphs)),
            Control::Generic(generic) if super::section::writes_hwpx_raw_xml(generic).is_some() => {
                false
            }
            Control::Generic(generic) => {
                generic
                    .caption
                    .as_ref()
                    .is_some_and(|c| formula_in_projected_table(&c.paragraphs))
                    || generic
                        .paragraph_lists
                        .iter()
                        .any(|l| formula_in_projected_table(&l.paragraphs))
            }
            Control::SectionDef(_) => false,
        })
    })
}

fn project_paragraphs(paragraphs: &mut [Paragraph]) -> usize {
    let mut changed = 0;
    for paragraph in paragraphs {
        for control in &mut paragraph.controls {
            match control {
                Control::Table(table) => {
                    if let Some(projected) = drop_covered_rows(table) {
                        *table = projected;
                        changed += 1;
                    }
                    if let Some(caption) = &mut table.caption {
                        changed += project_paragraphs(&mut caption.paragraphs);
                    }
                    for cell in &mut table.cells {
                        changed += project_paragraphs(&mut cell.paragraphs);
                    }
                }
                Control::Picture(picture) => {
                    if let Some(caption) = &mut picture.caption {
                        changed += project_paragraphs(&mut caption.paragraphs);
                    }
                }
                // The writer copies captured XML as is: projecting the model would report a change
                // the written file does not carry.
                Control::Generic(generic)
                    if super::section::writes_hwpx_raw_xml(generic).is_some() => {}
                Control::Generic(generic) => {
                    if let Some(caption) = &mut generic.caption {
                        changed += project_paragraphs(&mut caption.paragraphs);
                    }
                    for list in &mut generic.paragraph_lists {
                        changed += project_paragraphs(&mut list.paragraphs);
                    }
                }
                Control::SectionDef(_) => {}
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use hwp_model::{BorderFillId, Cell, GsoPlacement, HwpUnit};

    fn cell(row: u16, row_span: u16, height: i32) -> Cell {
        Cell {
            list_attr: 0,
            col: 0,
            row,
            col_span: 1,
            row_span,
            width: HwpUnit(1000),
            height: HwpUnit(height),
            margins: [0; 4],
            border_fill: BorderFillId(0),
            header_tail: Vec::new(),
            paragraphs: Vec::new(),
        }
    }

    fn table(rows: u16, cells: Vec<Cell>, placement: Option<GsoPlacement>) -> Table {
        Table {
            instance_id: None,
            common_data: Vec::new(),
            placement,
            attr: 0,
            rows,
            cols: 1,
            cell_spacing: 0,
            inner_margins: [0; 4],
            row_cell_counts: Vec::new(),
            border_fill: BorderFillId(0),
            table_tail: Vec::new(),
            cells,
            caption: None,
            extras: Vec::new(),
        }
    }

    #[test]
    fn an_empty_grid_is_left_untouched() {
        let table = table(2, Vec::new(), None);
        assert!(drop_covered_rows(&table).is_none());
    }

    #[test]
    fn a_cell_at_or_beyond_row_count_leaves_the_table_untouched() {
        let mut beyond = table(2, vec![cell(2, 1, 100)], None);
        assert!(!projects(&beyond));
        assert!(drop_covered_rows(&beyond).is_none());
        beyond.cells.push(cell(0, 1, 100));
        assert!(
            drop_covered_rows(&beyond).is_none(),
            "one stray cell is enough"
        );
    }

    #[test]
    fn a_table_with_rows_and_no_cells_is_left_as_it_is() {
        let mut doc = Document::default();
        let mut paragraph = Paragraph::default();
        paragraph
            .controls
            .push(Control::Table(table(2, Vec::new(), None)));
        let mut section = hwp_model::Section::default();
        section.paragraphs.push(paragraph);
        doc.sections.push(section);
        assert_eq!(project_covered_rows(&mut doc), Ok(0));
    }

    #[test]
    fn row_cell_counts_saturate_instead_of_overflowing() {
        let mut cells = vec![cell(0, 2, 100); usize::from(u16::MAX) + 2];
        cells.push(cell(2, 1, 100));
        let table = table(3, cells, None);
        let out = drop_covered_rows(&table).unwrap();
        assert_eq!(out.rows, 2);
        assert_eq!(out.row_cell_counts, vec![u16::MAX, 1]);
    }

    #[test]
    fn a_non_positive_height_takes_the_writer_fallback() {
        let placement = GsoPlacement {
            height: 0,
            ..GsoPlacement::default()
        };
        let table = table(2, vec![cell(0, 2, 300), cell(0, 2, 500)], Some(placement));
        let out = drop_covered_rows(&table).unwrap();
        assert_eq!(out.rows, 1);
        assert_eq!(out.placement.unwrap().height, 500);
    }
}
