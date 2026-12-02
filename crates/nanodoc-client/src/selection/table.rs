//! Bounded HTML table parsing. Only cell text and numeric spans cross this boundary.
use super::{TableExpansionError, TableSpan, append_html_text};

struct Cell {
    text: String,
    rows: usize,
    columns: usize,
}

pub(super) fn html_grid(source: &str, max_rows: usize, max_cells: usize, max_bytes: usize) -> (Vec<Vec<String>>, Vec<TableSpan>) {
    try_html_grid(source, max_rows, max_cells, max_bytes).unwrap_or_default()
}

pub(super) fn try_html_grid(
    source: &str,
    max_rows: usize,
    max_cells: usize,
    max_bytes: usize,
) -> Result<(Vec<Vec<String>>, Vec<TableSpan>), TableExpansionError> {
    if source.len() > max_bytes {
        return Err(TableExpansionError::ByteLimit);
    }
    let mut rows = Vec::new();
    let mut row: Option<Vec<Cell>> = None;
    let mut cell: Option<Cell> = None;
    let mut in_table = false;
    let mut skipped_tag: Option<&str> = None;
    let (mut total_cells, mut total_bytes) = (0usize, 0usize);
    let mut rest = source;
    loop {
        let Some((text, after_open)) = rest.split_once('<') else {
            if skipped_tag.is_none()
                && let Some(cell) = &mut cell
            {
                append_html_text(&mut cell.text, rest);
            }
            break;
        };
        if skipped_tag.is_none()
            && let Some(cell) = &mut cell
        {
            append_html_text(&mut cell.text, text);
        }
        let Some((tag, after)) = after_open.split_once('>') else { break };
        rest = after;
        let lower = tag.trim().to_ascii_lowercase();
        let closing = lower.starts_with('/');
        let name = lower.trim_start_matches('/').split_whitespace().next().unwrap_or_default().trim_end_matches('/');
        if let Some(skip) = skipped_tag {
            if closing && name == skip {
                skipped_tag = None;
            }
            continue;
        }
        if name == "script" || name == "style" {
            if !closing {
                skipped_tag = Some(if name == "script" { "script" } else { "style" });
            }
            continue;
        }
        if name == "table" {
            in_table = !closing;
        } else if in_table && name == "tr" {
            finish_cell(&mut cell, &mut row, &mut total_cells, &mut total_bytes);
            if let Some(row) = row.take().filter(|row| !row.is_empty()) {
                rows.push(row);
            }
            if !closing {
                row = Some(Vec::new());
            }
        } else if in_table && matches!(name, "td" | "th") {
            finish_cell(&mut cell, &mut row, &mut total_cells, &mut total_bytes);
            if !closing {
                let (r, c) = attributes(&lower);
                if r == 0 || c == 0 || r > max_rows || c > max_cells {
                    return Err(TableExpansionError::StructureLimit);
                }
                cell = Some(Cell { text: String::new(), rows: r, columns: c });
            }
        } else if let Some(cell) = &mut cell
            && (name == "br" || (closing && matches!(name, "p" | "div")))
        {
            cell.text.push('\n');
        }
        if total_bytes > max_bytes {
            return Err(TableExpansionError::ByteLimit);
        }
        if rows.len() > max_rows || total_cells > max_cells {
            return Err(TableExpansionError::StructureLimit);
        }
    }
    finish_cell(&mut cell, &mut row, &mut total_cells, &mut total_bytes);
    if let Some(row) = row.filter(|row| !row.is_empty()) {
        rows.push(row);
    }
    if total_bytes > max_bytes {
        return Err(TableExpansionError::ByteLimit);
    }
    if rows.len() > max_rows || total_cells > max_cells {
        return Err(TableExpansionError::StructureLimit);
    }
    expand(rows, max_rows, max_cells)
}

fn finish_cell(cell: &mut Option<Cell>, row: &mut Option<Vec<Cell>>, count: &mut usize, bytes: &mut usize) {
    let Some(mut cell) = cell.take() else { return };
    *count = count.saturating_add(1);
    *bytes = bytes.saturating_add(cell.text.len());
    cell.text = cell.text.trim().to_owned();
    row.get_or_insert_with(Vec::new).push(cell);
}

/// Read complete attributes, skipping quoted values so data/style strings cannot supply spans.
fn attributes(tag: &str) -> (usize, usize) {
    let (mut rows, mut columns) = (1, 1);
    let mut rest = tag.split_once(char::is_whitespace).map_or("", |(_, rest)| rest);
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let end = rest.find(|ch: char| ch.is_whitespace() || ch == '=').unwrap_or(rest.len());
        let Some(name) = rest.get(..end) else { break };
        rest = rest.get(end..).unwrap_or_default().trim_start();
        let Some(after) = rest.strip_prefix('=') else {
            if name.is_empty() {
                break;
            }
            continue;
        };
        rest = after.trim_start();
        let (value, after) = if let Some(quote) = rest.chars().next().filter(|ch| matches!(ch, '\'' | '"')) {
            let after = rest.get(quote.len_utf8()..).unwrap_or_default();
            let Some((value, after)) = after.split_once(quote) else { break };
            (value, after)
        } else {
            rest.split_once(char::is_whitespace).unwrap_or((rest.trim_end_matches('/'), ""))
        };
        rest = after;
        if matches!(name, "rowspan" | "colspan") {
            let span = value.parse::<usize>().unwrap_or(0);
            if name == "rowspan" {
                rows = span;
            } else {
                columns = span;
            }
        }
    }
    (rows, columns)
}

fn expand(source: Vec<Vec<Cell>>, max_rows: usize, max_cells: usize) -> Result<(Vec<Vec<String>>, Vec<TableSpan>), TableExpansionError> {
    let mut grid: Vec<Vec<Option<String>>> = vec![Vec::new(); source.len()];
    let mut occupied = std::collections::BTreeSet::new();
    let mut spans = Vec::new();
    let mut slots = 0usize;
    for (r, row) in source.into_iter().enumerate() {
        let mut column = 0usize;
        for cell in row {
            while occupied.contains(&(r, column)) {
                column = column.saturating_add(1);
            }
            let end_row = r.saturating_add(cell.rows);
            let end_column = column.saturating_add(cell.columns);
            if end_row > max_rows || end_column > max_cells || cell.rows.saturating_mul(cell.columns) > max_cells {
                return Err(TableExpansionError::StructureLimit);
            }
            grid.resize_with(grid.len().max(end_row), Vec::new);
            for row in r..end_row {
                let Some(values) = grid.get_mut(row) else { return Err(TableExpansionError::InvalidGrid) };
                slots = slots.saturating_add(end_column.saturating_sub(values.len()));
                if slots > max_cells {
                    return Err(TableExpansionError::StructureLimit);
                }
                values.resize_with(values.len().max(end_column), || None);
                for c in column..end_column {
                    if !occupied.insert((row, c)) {
                        return Err(TableExpansionError::InvalidGrid);
                    }
                }
            }
            if let Some(slot) = grid.get_mut(r).and_then(|row| row.get_mut(column)) {
                *slot = Some(cell.text);
            }
            if cell.rows > 1 || cell.columns > 1 {
                spans.push(TableSpan { row: r, column, row_span: cell.rows, column_span: cell.columns });
            }
            column = end_column;
        }
    }
    Ok((grid.into_iter().map(|row| row.into_iter().map(Option::unwrap_or_default).collect()).collect(), spans))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_spans_place_later_cells_in_their_logical_columns() {
        let (rows, spans) = html_grid(
            "<table><tr><td rowspan='2'>行业</td><td>A</td><td>X</td></tr><tr><td>B</td><td>Y</td></tr><tr><td colspan=2>合计</td><td>42</td></tr></table>",
            4096,
            32768,
            8192,
        );
        assert_eq!(rows, vec![vec!["行业", "A", "X"], vec!["", "B", "Y"], vec!["合计", "", "42"]]);
        assert_eq!(
            spans,
            vec![TableSpan { row: 0, column: 0, row_span: 2, column_span: 1 }, TableSpan { row: 2, column: 0, row_span: 1, column_span: 2 }]
        );
    }

    #[test]
    fn html_spans_are_bounded_and_only_complete_attributes_are_used() {
        for attrs in ["rowspan=99999999999999999999999999", "colspan=32769", "rowspan=0", "rowspan=4096 colspan=4096"] {
            assert!(html_grid(&format!("<table><tr><td {attrs}>X</td></tr></table>"), 4096, 32768, 8192).0.is_empty());
        }
        let (rows, spans) = html_grid(
            "<table><tr><td data-colspan=9 style='rowspan=99' title=\"colspan=8\">&lt;X&gt;</td><td>Y</td></tr></table>",
            4096,
            32768,
            8192,
        );
        assert_eq!(rows, vec![vec!["<X>", "Y"]]);
        assert!(spans.is_empty());
    }
}
