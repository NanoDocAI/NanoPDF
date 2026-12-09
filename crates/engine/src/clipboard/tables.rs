//! Join only page parts explicitly identified as the same logical source table.
use super::{
    ClipboardError, ClipboardFragment, ClipboardTable, ClipboardTableSource, ClipboardTableSpan, MAX_CELLS, MAX_FORMAT_BYTES, MAX_ROWS,
    TABLE_WIDTH_TWIPS,
};
use std::borrow::Cow;
use std::collections::BTreeMap;

pub(super) fn boundaries(columns: usize, widths: &[u32]) -> Vec<usize> {
    let sized = widths.len() == columns && !widths.is_empty();
    let total = if sized { widths.iter().fold(0u64, |sum, width| sum.saturating_add(u64::from(*width))) } else { columns as u64 };
    let mut edges = Vec::with_capacity(columns.saturating_add(1));
    edges.push(0);
    let mut sum = 0u64;
    for column in 0..columns {
        sum = sum.saturating_add(if sized { u64::from(widths.get(column).copied().unwrap_or(1)) } else { 1 });
        edges.push((sum.saturating_mul(TABLE_WIDTH_TWIPS as u64) / total.max(1)) as usize);
    }
    edges
}

pub(super) fn normalize(fragments: &[ClipboardFragment]) -> Result<Cow<'_, [ClipboardFragment]>, ClipboardError> {
    if !fragments.iter().any(|fragment| matches!(fragment, ClipboardFragment::StructuredTable(_))) {
        return Ok(Cow::Borrowed(fragments));
    }
    // Bound owned normalization before cloning any caller-supplied text.
    let bytes = fragments.iter().fold(fragments.len().saturating_sub(1), |bytes, fragment| bytes.saturating_add(fragment.text_bytes()));
    if bytes > MAX_FORMAT_BYTES {
        return Err(ClipboardError::ByteLimit { limit: MAX_FORMAT_BYTES });
    }
    let mut out = Vec::new();
    let mut work = 0usize;
    for fragment in fragments {
        if let ClipboardFragment::StructuredTable(next) = fragment
            && let Some(ClipboardFragment::StructuredTable(previous)) = out.last_mut()
            && let (Some(a), Some(b)) = (previous.source, next.source)
            && a.table == b.table
            && a.page < b.page
        {
            merge(previous, next.clone(), &mut work)?;
        } else {
            out.push(fragment.clone());
        }
    }
    super::validate(&out)?;
    Ok(Cow::Owned(out))
}

fn merge(previous: &mut ClipboardTable, next: ClipboardTable, work: &mut usize) -> Result<(), ClipboardError> {
    let (Some(a), Some(b)) = (previous.source, next.source) else { return Err(ClipboardError::TableSpanShape) };
    let columns = |table: &ClipboardTable| table.rows.iter().map(Vec::len).max().unwrap_or_default();
    let top = a.row.min(b.row);
    let left = a.column.min(b.column);
    let bottom = a
        .row
        .checked_add(previous.rows.len())
        .and_then(|end| b.row.checked_add(next.rows.len()).map(|other| end.max(other)))
        .ok_or(ClipboardError::StructureLimit)?;
    let right = a
        .column
        .checked_add(columns(previous))
        .and_then(|end| b.column.checked_add(columns(&next)).map(|other| end.max(other)))
        .ok_or(ClipboardError::StructureLimit)?;
    let (height, width) = (bottom.saturating_sub(top), right.saturating_sub(left));
    let slots = height.checked_mul(width).filter(|slots| *slots <= MAX_CELLS).ok_or(ClipboardError::StructureLimit)?;
    *work = work.saturating_add(slots);
    if height > MAX_ROWS || *work > 8_000_000 {
        return Err(ClipboardError::StructureLimit);
    }
    let mut rows = vec![vec![String::new(); width]; height];
    let mut widths = vec![0; width];
    let mut spans = BTreeMap::<(usize, usize), ClipboardTableSpan>::new();
    let old = std::mem::replace(previous, ClipboardTable { rows: Vec::new(), spans: Vec::new(), column_widths: Vec::new(), source: None });
    for (part, source) in [(old, a), (next, b)] {
        let y = source.row.saturating_sub(top);
        let x = source.column.saturating_sub(left);
        for (r, row) in part.rows.into_iter().enumerate() {
            for (c, text) in row.into_iter().enumerate() {
                let slot =
                    rows.get_mut(y.saturating_add(r)).and_then(|row| row.get_mut(x.saturating_add(c))).ok_or(ClipboardError::TableSpanShape)?;
                if text.is_empty() {
                    continue;
                }
                let bytes = slot.len().saturating_add(text.len()).saturating_add(usize::from(!slot.is_empty()));
                if bytes > MAX_FORMAT_BYTES {
                    return Err(ClipboardError::ByteLimit { limit: MAX_FORMAT_BYTES });
                }
                if slot.is_empty() {
                    // Keep accumulated cell storage across page joins. Copying it
                    // into a fresh string on every page would make long cells quadratic.
                    *slot = text;
                } else {
                    slot.push('\n');
                    slot.push_str(&text);
                }
            }
        }
        for (c, width) in part.column_widths.into_iter().enumerate() {
            let slot = widths.get_mut(x.saturating_add(c)).ok_or(ClipboardError::TableSpanShape)?;
            if *slot != 0 && *slot != width {
                return Err(ClipboardError::TableSpanShape);
            }
            *slot = width;
        }
        for mut span in part.spans {
            span.row = span.row.checked_add(y).ok_or(ClipboardError::TableSpanShape)?;
            span.column = span.column.checked_add(x).ok_or(ClipboardError::TableSpanShape)?;
            spans
                .entry((span.row, span.column))
                .and_modify(|old| {
                    old.row_span = old.row_span.max(span.row_span);
                    old.column_span = old.column_span.max(span.column_span);
                })
                .or_insert(span);
        }
    }
    if widths.contains(&0) {
        widths.clear();
    }
    *previous = ClipboardTable {
        rows,
        spans: spans.into_values().collect(),
        column_widths: widths,
        source: Some(ClipboardTableSource { table: a.table, page: b.page, row: top, column: left }),
    };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(table: usize, page: usize, row: usize, column: usize, rows: Vec<Vec<&str>>, widths: Vec<u32>) -> ClipboardFragment {
        ClipboardFragment::StructuredTable(ClipboardTable {
            rows: rows.into_iter().map(|row| row.into_iter().map(str::to_owned).collect()).collect(),
            spans: Vec::new(),
            column_widths: widths,
            source: Some(ClipboardTableSource { table, page, row, column }),
        })
    }

    #[test]
    fn logical_cell_continuations_share_one_grid_with_source_widths() {
        let mut first = part(7, 0, 14, 0, vec![vec!["Label", "", "begin"]], vec![2, 3, 5]);
        if let ClipboardFragment::StructuredTable(table) = &mut first {
            table.spans.push(ClipboardTableSpan { row: 0, column: 0, row_span: 1, column_span: 2 });
        }
        let next = part(7, 1, 14, 2, vec![vec!["middle"]], vec![5]);
        let last = part(7, 2, 14, 2, vec![vec!["end"], vec!["new row"]], vec![5]);
        let copied = super::super::build(&[first, next, last]).unwrap().payload;
        assert_eq!(copied.plain_text, "Label\t\tbegin\nmiddle\nend\n\t\tnew row");
        let html = copied.html.unwrap();
        assert_eq!(html.matches("<table ").count(), 1);
        assert_eq!(html.matches("<tr>").count(), 2);
        assert!(html.contains("<td width=\"300\" style=\"width:225.00pt;border:1px solid #000\" colspan=\"2\">Label</td>"));
        assert_eq!(nanodoc_client::selection::table_rows(&html), vec![vec!["Label", "", "begin\nmiddle\nend"], vec!["", "", "new row"]]);
        let rtf = copied.rtf.unwrap();
        assert_eq!(rtf.matches("\\trowd").count(), 2);
        for boundary in [1800, 4500, 9000] {
            assert_eq!(rtf.matches(&format!("\\cellx{boundary}")).count(), 2);
        }
    }

    #[test]
    fn matching_shapes_do_not_join_distinct_tables_or_cross_prose() {
        let first = part(7, 0, 0, 0, vec![vec!["A"]], vec![1]);
        for tail in [
            vec![part(8, 1, 0, 0, vec![vec!["B"]], vec![1])],
            vec![ClipboardFragment::Text("Between".into()), part(7, 1, 0, 0, vec![vec!["B"]], vec![1])],
            vec![part(7, 0, 1, 0, vec![vec!["B"]], vec![1])],
        ] {
            let mut fragments = vec![first.clone()];
            fragments.extend(tail);
            let copied = super::super::build(&fragments).unwrap().payload;
            assert_eq!(copied.html.unwrap().matches("<table ").count(), 2);
        }
    }

    #[test]
    fn sparse_or_overflowing_logical_ranges_fail_before_grid_allocation() {
        let first = part(7, 0, 0, 0, vec![vec!["A"]], vec![1]);
        for (row, column) in [(usize::MAX, 0), (0, usize::MAX), (4095, 4095)] {
            let next = part(7, 1, row, column, vec![vec!["B"]], vec![1]);
            assert_eq!(super::super::build(&[first.clone(), next]), Err(ClipboardError::StructureLimit));
        }
    }
}
