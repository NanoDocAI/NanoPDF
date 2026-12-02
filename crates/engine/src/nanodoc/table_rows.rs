//! Expand only the requested logical table into bounded clipboard fragments.
use crate::clipboard::{ClipboardError, ClipboardFragment, ClipboardTable, ClipboardTableSource, ClipboardTableSpan};
use nanodoc_client::selection::{TableExpansionError, TableSource};

pub(super) fn whole(source: &TableSource, pages: &[usize]) -> Result<Vec<ClipboardFragment>, ClipboardError> {
    let grids = source.expand(pages).map_err(|error| match error {
        TableExpansionError::StructureLimit => ClipboardError::StructureLimit,
        TableExpansionError::ByteLimit => ClipboardError::ByteLimit { limit: crate::clipboard::MAX_FORMAT_BYTES },
        TableExpansionError::InvalidGrid => ClipboardError::TableSpanShape,
    })?;
    if grids.is_empty() {
        return Err(ClipboardError::EmptySelection);
    }
    grids
        .into_iter()
        .map(|grid| {
            let columns = grid.rows.iter().map(Vec::len).max().unwrap_or_default();
            Ok(ClipboardFragment::StructuredTable(ClipboardTable {
                rows: grid.rows,
                spans: grid
                    .spans
                    .into_iter()
                    .map(|span| ClipboardTableSpan { row: span.row, column: span.column, row_span: span.row_span, column_span: span.column_span })
                    .collect(),
                column_widths: source.column_widths.get(..columns).unwrap_or_default().to_vec(),
                source: Some(ClipboardTableSource { table: source.id, page: grid.page, row: grid.row_origin, column: 0 }),
            }))
        })
        .collect()
}
