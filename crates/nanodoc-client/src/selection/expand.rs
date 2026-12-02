//! Dense table grids are temporary clipboard data, never retained reading state.
use super::{TableCell, TableSource, TableSpan};

const MAX_ROWS: usize = 4096;
const MAX_CELLS: usize = 32_768;
pub const MAX_TABLE_COPY_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TableExpansionError {
    #[error("table copy exceeds 4096 rows or 32768 cells")]
    StructureLimit,
    #[error("table copy exceeds 8 MiB")]
    ByteLimit,
    #[error("invalid merged table grid")]
    InvalidGrid,
}

/// A bounded, temporary page part. Logical row positions join explicit continuations.
#[derive(Debug, PartialEq)]
pub struct TableGrid {
    pub page: usize,
    pub row_origin: usize,
    pub rows: Vec<Vec<String>>,
    pub spans: Vec<TableSpan>,
}

#[derive(Default)]
struct Budget {
    rows: usize,
    cells: usize,
    bytes: usize,
}

impl Budget {
    fn add(&mut self, rows: &[Vec<String>]) -> Result<(), TableExpansionError> {
        self.rows = self.rows.saturating_add(rows.len());
        for row in rows {
            self.cells = self.cells.saturating_add(row.len());
            self.bytes = row.iter().fold(self.bytes, |bytes, cell| bytes.saturating_add(cell.len()).saturating_add(1));
        }
        if self.rows > MAX_ROWS || self.cells > MAX_CELLS {
            return Err(TableExpansionError::StructureLimit);
        }
        if self.bytes > MAX_TABLE_COPY_BYTES {
            return Err(TableExpansionError::ByteLimit);
        }
        Ok(())
    }
}

impl TableSource {
    pub fn has_content(&self, page: Option<usize>) -> bool {
        !self.payload.trim().is_empty()
            || match page {
                Some(page) => self.cells.get(&page).is_some_and(|cells| cells.iter().any(|cell| !cell.text.trim().is_empty())),
                None => self.cells.values().flatten().any(|cell| !cell.text.trim().is_empty()),
            }
    }

    /// Conservative retained storage for this source alone; callers charge shared sources once.
    pub fn retained_bytes(&self) -> usize {
        self.cells.values().fold(
            std::mem::size_of::<Self>()
                .saturating_add(self.payload.capacity())
                .saturating_add(self.column_widths.capacity().saturating_mul(std::mem::size_of::<u32>()))
                .saturating_add(self.split_cells.len().saturating_mul(64)),
            |bytes, cells| {
                cells.iter().fold(
                    bytes.saturating_add(128).saturating_add(cells.capacity().saturating_mul(std::mem::size_of::<TableCell>())),
                    |bytes, cell| bytes.saturating_add(cell.text.capacity()),
                )
            },
        )
    }

    /// Materialize only the requested copy, parsing the shared payload once.
    /// Empty slots and merge coverage count against the copy budget, not document loading.
    pub fn expand(&self, pages: &[usize]) -> Result<Vec<TableGrid>, TableExpansionError> {
        if pages.len() > MAX_ROWS {
            return Err(TableExpansionError::StructureLimit);
        }
        let mut pages: std::collections::BTreeSet<_> = pages.iter().copied().collect();
        let Some(&first_page) = pages.first() else { return Ok(Vec::new()) };
        let (payload_rows, payload_spans) = if self.payload.trim_start().starts_with('|') {
            (super::try_markdown_rows(&self.payload, MAX_ROWS, MAX_CELLS, MAX_TABLE_COPY_BYTES)?, Vec::new())
        } else {
            super::table::try_html_grid(&self.payload, MAX_ROWS, MAX_CELLS, MAX_TABLE_COPY_BYTES)?
        };
        let mut budget = Budget::default();
        // No explicit page split: use the complete payload once, still applying
        // explicit merges/covered slots from its owning page below.
        if !payload_rows.is_empty() && self.cells.len() <= 1 {
            let page = pages.iter().find(|page| self.cells.contains_key(page)).copied().unwrap_or(first_page);
            pages = std::collections::BTreeSet::from([page]);
        }
        let last_source_row = self.cells.values().flatten().map(|cell| cell.row).max();
        let mut out = Vec::new();
        for page in pages {
            let page_cells = self.cells.get(&page).map(Vec::as_slice).unwrap_or_default();
            if page_cells.len() > MAX_CELLS {
                return Err(TableExpansionError::StructureLimit);
            }
            let cell_bytes = page_cells.iter().fold(0usize, |bytes, cell| bytes.saturating_add(cell.text.len()));
            if cell_bytes > MAX_TABLE_COPY_BYTES {
                return Err(TableExpansionError::ByteLimit);
            }
            let mut page_cells = page_cells.to_vec();
            let first = page_cells.iter().map(|cell| cell.row).min();
            let last = page_cells.iter().map(|cell| cell.row).max();
            let shared_grid = self.cells.len() > 1 && last_source_row.is_some_and(|row| row < payload_rows.len());
            let (origin, html_origin, rows_slice) = match (first, last) {
                (Some(first), Some(last)) if shared_grid => (first, first, payload_rows.get(first..last.saturating_add(1)).unwrap_or_default()),
                (Some(first), Some(last)) if payload_rows.is_empty() || last >= payload_rows.len() => (first, 0, payload_rows.as_slice()),
                _ => (0, 0, payload_rows.as_slice()),
            };
            let mut rows = rows_slice.to_vec();
            let end = html_origin.saturating_add(rows.len());
            let mut spans: Vec<_> = payload_spans
                .iter()
                .filter_map(|span| {
                    let start = span.row.max(html_origin);
                    let finish = span.row.saturating_add(span.row_span).min(end);
                    (start < finish).then(|| TableSpan {
                        row: start.saturating_sub(html_origin),
                        column: span.column,
                        row_span: finish.saturating_sub(start),
                        column_span: span.column_span,
                    })
                })
                .collect();
            for cell in &mut page_cells {
                if self.split_cells.contains(&(cell.row, cell.column))
                    && let Some(slot) = rows.get_mut(cell.row.saturating_sub(origin)).and_then(|row| row.get_mut(cell.column))
                {
                    *slot = cell.text.clone();
                }
                cell.row = cell.row.saturating_sub(origin);
                if self.cells.len() > 1
                    && let Some(last) = last
                {
                    cell.row_span = cell.row_span.min(last.saturating_sub(origin).saturating_add(1).saturating_sub(cell.row));
                }
            }
            let cell_spans: Vec<_> = page_cells
                .iter()
                .filter(|cell| cell.row_span > 1 || cell.column_span > 1)
                .map(|cell| TableSpan { row: cell.row, column: cell.column, row_span: cell.row_span, column_span: cell.column_span })
                .collect();
            if rows.is_empty() || (!cell_spans.is_empty() && spans.is_empty()) {
                rows = cell_rows(&page_cells)?;
            }
            if !cell_spans.is_empty() {
                spans = cell_spans;
            }
            if !spans.is_empty() {
                let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
                if rows.len().saturating_mul(columns) > MAX_CELLS {
                    return Err(TableExpansionError::StructureLimit);
                }
                for row in &mut rows {
                    row.resize(columns, String::new());
                }
            }
            budget.add(&rows)?;
            if !rows.is_empty() {
                out.push(TableGrid { page, row_origin: origin, rows, spans });
            }
        }
        Ok(out)
    }
}

fn cell_rows(cells: &[TableCell]) -> Result<Vec<Vec<String>>, TableExpansionError> {
    let Some(rows) = cells.iter().map(|cell| cell.row.saturating_add(cell.row_span)).max() else { return Ok(Vec::new()) };
    let columns = cells.iter().map(|cell| cell.column.saturating_add(cell.column_span)).max().unwrap_or_default();
    if rows > MAX_ROWS || columns > MAX_CELLS || rows.saturating_mul(columns) > MAX_CELLS {
        return Err(TableExpansionError::StructureLimit);
    }
    let mut grid = vec![vec![String::new(); columns]; rows];
    for cell in cells {
        if let Some(slot) = grid.get_mut(cell.row).and_then(|row| row.get_mut(cell.column)) {
            *slot = cell.text.clone();
        }
    }
    Ok(grid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SelectionDocument;
    use serde_json::json;

    fn table(item: serde_json::Value) -> super::super::SelectionDocument {
        SelectionDocument::try_from_result_json(&json!({"items":[item]})).unwrap().unwrap()
    }

    #[test]
    fn locations_share_one_sparse_source_and_do_not_retain_covered_slots() {
        let parsed = table(json!({"type":"table", "cells":{"0-0":{"text":"merged"}},
            "merged":[[[0,0],[4095,4095]]],
            "locations":[{"page":1,"box":[0,0,10,10]},{"page":2,"box":[0,0,10,10]}]}));
        let source = &parsed.tables[0].source;
        assert!(std::sync::Arc::ptr_eq(source, &parsed.tables[1].source));
        assert!(source.retained_bytes() < 1024);
        assert_eq!(source.expand(&[0]), Err(TableExpansionError::StructureLimit));
    }

    #[test]
    fn document_can_retain_more_than_a_single_copy_of_structural_cells() {
        let cells: serde_json::Map<_, _> = (0..1024).map(|n| (format!("{}-{}", n / 32, n % 32), json!({"text":"x"}))).collect();
        let items: Vec<_> = (0..33).map(|_| json!({"type":"table","cells":cells,"locations":[{"page":1,"box":[0,0,10,10]}]})).collect();
        let parsed = SelectionDocument::try_from_result_json(&json!({"items":items})).unwrap().unwrap();
        assert_eq!(parsed.tables.len(), 33);
        assert_eq!(parsed.tables[32].source.expand(&[0]).unwrap()[0].rows.len(), 32);
    }

    #[test]
    fn oversized_html_and_markdown_remain_loadable_but_cannot_copy_a_partial_grid() {
        for payload in [
            "<table><tr><td colspan='32769'>too wide</td></tr></table>".to_owned(),
            format!("|{}|", vec!["x"; MAX_CELLS + 1].join("|")),
            "|x|\n".repeat(MAX_ROWS + 1),
        ] {
            let parsed = table(json!({"type":"table","table_body":payload,"locations":[{"page":1,"box":[0,0,10,10]}]}));
            assert_eq!(parsed.tables[0].source.expand(&[0]), Err(TableExpansionError::StructureLimit));
        }
    }

    #[test]
    fn distant_sparse_coordinates_are_retained_instead_of_silently_dropped() {
        for key in ["5000-0".to_owned(), "0-1000000".to_owned(), format!("0-{}", usize::MAX)] {
            let parsed = table(json!({"type":"table", "cells":{"0-0":{"text":"first"},key:{"text":"last"}},
                "locations":[{"page":1,"box":[0,0,10,10]}]}));
            let source = &parsed.tables[0].source;
            assert_eq!(source.cells.get(&0).unwrap().len(), 2);
            assert_eq!(source.expand(&[0]), Err(TableExpansionError::StructureLimit));
            assert!(source.retained_bytes() < 1024);
        }
    }

    #[test]
    fn copy_byte_budget_does_not_become_a_document_loading_limit() {
        let parsed = table(json!({"type":"table","table_body":"x".repeat(MAX_TABLE_COPY_BYTES + 1),
            "locations":[{"page":1,"box":[0,0,10,10]}]}));
        assert_eq!(parsed.tables[0].source.expand(&[0]), Err(TableExpansionError::ByteLimit));
        assert!(matches!(
            SelectionDocument::try_from_result_json(&json!({"items":[{"type":"table","table_body":"x".repeat(super::super::MAX_SELECTION_BYTES),
                "locations":[{"page":1,"box":[0,0,10,10]}]}]})),
            Err(super::super::SelectionError::MemoryLimit(_))
        ));
    }

    #[test]
    fn payload_merges_and_explicit_page_split_cell_text_survive_lazy_expansion() {
        let parsed = table(json!({"type":"table", "table_body":"<table><tr><td rowspan='2'>whole</td><td>A</td></tr><tr><td>B</td></tr></table>",
            "cells":{"0-0":{"locations":[{"page":1},{"page":2}],"lines":[{"page":1,"text":"first"},{"page":2,"text":"second"}]},
                "0-1":{"page":1,"text":"A"},"1-1":{"page":2,"text":"B"}},
            "locations":[{"page":1,"box":[0,0,10,10]},{"page":2,"box":[0,0,10,10]}]}));
        let grids = parsed.tables[0].source.expand(&[0, 1]).unwrap();
        assert_eq!(grids[0].rows[0], vec!["first", "A"]);
        assert_eq!(grids[1].rows[0], vec!["second", "A"]);
        assert_eq!(grids[1].rows[1], vec!["", "B"]);
        assert_eq!(grids[0].spans[0].row_span, 1);
        assert_eq!(grids[1].spans[0].row_span, 2);
    }

    #[test]
    fn merged_html_rows_remain_rectangular_for_rich_clipboard_formats() {
        let parsed = table(json!({"type":"table","table_body":"<table><tr><td colspan='2'>merged</td></tr><tr><td>A</td></tr></table>",
            "locations":[{"page":1,"box":[0,0,10,10]}]}));
        let grids = parsed.tables[0].source.expand(&[0]).unwrap();
        assert_eq!(grids[0].rows, vec![vec!["merged", ""], vec!["A", ""]]);
        assert_eq!(grids[0].spans[0].column_span, 2);
    }
}
