//! #877: the HWPX projection of a table row in which no cell starts.
//!
//! Hancom refuses an HWPX table whose `rowCnt` is larger than the number of rows that own a
//! starting cell. When Hancom itself merges cells until a row owns no cell, it removes that row
//! (see `docs/design/07-hangul-compat-rules.md`, "HWPX tables with a row in which no cell
//! starts"). The writer applies that collapse, and callers that compare the written file with the
//! document they asked for (save verification, segment id reports) apply the same projection
//! through [`project_covered_rows`], so all of them see one shape.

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

/// Returns `table` without the rows in which no cell starts, or `None` when every row owns a
/// starting cell, so ordinary tables are written from the original unchanged.
///
/// Each dropped row shortens the row span of every cell covering it by one and moves the cells
/// below it up by one row. Cells, their content, widths and heights stay the same, so the visible
/// cells do not change. `row_cell_counts` is rebuilt for the new row count. Nested tables are not
/// touched here; [`project_covered_rows`] walks them.
pub fn drop_covered_rows(table: &Table) -> Option<Table> {
    let covered = covered_rows(table);
    if covered.is_empty() {
        return None;
    }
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
            *c += 1;
        }
    }
    out.row_cell_counts = counts;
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
                    !covered_rows(table).is_empty()
                        || table.caption.as_ref().is_some_and(|c| any(&c.paragraphs))
                        || table.cells.iter().any(|cell| any(&cell.paragraphs))
                }
                Control::Picture(picture) => {
                    picture.caption.as_ref().is_some_and(|c| any(&c.paragraphs))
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
