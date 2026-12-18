//! #877: the HWPX-native form of a table row in which no cell starts.
//!
//! Hancom refuses an HWPX table whose `rowCnt` is larger than the number of rows that own a
//! starting cell. When Hancom itself merges cells until a row owns no cell, it removes that row
//! (see `docs/design/07-hangul-compat-rules.md`, "HWPX tables with a row in which no cell
//! starts"). The writer writes tables as given; the creating and converting commands (`new`,
//! `convert` to `.hwpx`) apply [`project_covered_rows`] to the document once, before anything is
//! written, reported or verified. Every other command refuses to write such a table (the guard in
//! the CLI's output staging).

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

/// Applies [`drop_covered_rows`] in place to every table of `doc` the HWPX writer writes, nested
/// tables, captions and object paragraph lists included. Returns the number of tables changed.
/// A document in which every row owns a starting cell is left untouched.
pub fn project_covered_rows(doc: &mut Document) -> usize {
    let mut changed = 0;
    for section in &mut doc.sections {
        changed += project_paragraphs(&mut section.paragraphs);
    }
    changed
}

/// Whether [`project_covered_rows`] would change `doc`, without copying it.
pub fn has_covered_rows(doc: &Document) -> bool {
    fn any(paragraphs: &[Paragraph]) -> bool {
        paragraphs
            .iter()
            .flat_map(|p| &p.controls)
            .any(|control| match control {
                Control::Table(table) => {
                    projects(table)
                        || table.caption.as_ref().is_some_and(|c| any(&c.paragraphs))
                        || table.cells.iter().any(|cell| any(&cell.paragraphs))
                }
                Control::Picture(picture) => {
                    picture.caption.as_ref().is_some_and(|c| any(&c.paragraphs))
                }
                // The writer copies captured XML as is: no projection reaches it.
                Control::Generic(generic)
                    if super::section::writes_hwpx_raw_xml(generic).is_some() =>
                {
                    false
                }
                Control::Generic(generic) => {
                    generic.caption.as_ref().is_some_and(|c| any(&c.paragraphs))
                        || generic.paragraph_lists.iter().any(|l| any(&l.paragraphs))
                }
                Control::SectionDef(_) => false,
            })
    }
    doc.sections.iter().any(|section| any(&section.paragraphs))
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
    fn the_document_predicate_agrees_for_a_table_with_rows_and_no_cells() {
        let mut doc = Document::default();
        let mut paragraph = Paragraph::default();
        paragraph
            .controls
            .push(Control::Table(table(2, Vec::new(), None)));
        let mut section = hwp_model::Section::default();
        section.paragraphs.push(paragraph);
        doc.sections.push(section);
        assert!(!has_covered_rows(&doc));
        assert_eq!(project_covered_rows(&mut doc), 0);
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
