//! Bounded NanoDoc element blocks and logical table structure.
use std::{collections::BTreeMap, sync::Arc};
mod expand;
mod parse;
mod table;
pub use expand::{TableExpansionError, TableGrid};
pub use parse::{MAX_SELECTION_BYTES, SelectionError, parse_page_rotations};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SelectionDocument {
    pub tables: Vec<TableRegion>,
    pub layout: Vec<LayoutRegion>,
    pub page_rotations: BTreeMap<usize, f32>,
}

/// Locations of the same service element share an identity and complete text.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutRegion {
    pub element: usize,
    pub page: usize,
    pub kind: String,
    pub rect: [f32; 4],
    pub text: Arc<str>,
    pub table: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableRegion {
    pub page: usize,
    pub rect: [f32; 4],
    /// One logical source shared by every page location; no retained dense grid.
    pub source: Arc<TableSource>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct TableSource {
    pub id: usize,
    pub column_widths: Vec<u32>,
    pub(super) payload: String,
    pub(super) cells: BTreeMap<usize, Vec<TableCell>>,
    pub(super) split_cells: std::collections::BTreeSet<(usize, usize)>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSpan {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
}
/// Temporary structural cell data used while decoding a table, never character data.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct TableCell {
    row: usize,
    column: usize,
    row_span: usize,
    column_span: usize,
    rect: Option<[f32; 4]>,
    text: String,
}
impl SelectionDocument {
    pub fn from_result_json(value: &serde_json::Value) -> Option<Self> {
        Self::try_from_result_json(value).ok().flatten()
    }
    pub fn try_from_result_json(value: &serde_json::Value) -> Result<Option<Self>, SelectionError> {
        parse::document(value)
    }
}
fn json_number(value: &serde_json::Value) -> Option<f32> {
    let number = value.as_f64()?;
    (number.is_finite() && number.abs() <= f32::MAX as f64).then_some(number as f32)
}

fn parse_rect(value: &serde_json::Value) -> Option<[f32; 4]> {
    let coords = value.as_array()?;
    if coords.len() != 4 {
        return None;
    }
    Some([json_number(coords.first()?)?, json_number(coords.get(1)?)?, json_number(coords.get(2)?)?, json_number(coords.get(3)?)?])
}

fn valid_rect(rect: [f32; 4]) -> bool {
    rect.iter().all(|value| value.is_finite()) && rect[0] != rect[2] && rect[1] != rect[3]
}

fn normalized(rect: [f32; 4]) -> [f32; 4] {
    [rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3])]
}

/// Turns a Markdown or HTML table into tab-separated clipboard text.
pub fn table_to_tsv(source: &str) -> String {
    table_rows(source).iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
}

/// Parse bounded Markdown/HTML table content into cell text without retaining markup.
pub fn table_rows(source: &str) -> Vec<Vec<String>> {
    const MAX_ROWS: usize = 4096;
    const MAX_CELLS: usize = 32_768;
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    if source.len() > MAX_BYTES {
        return Vec::new();
    }
    if source.trim_start().starts_with('|') {
        return markdown_rows(source, MAX_ROWS, MAX_CELLS, MAX_BYTES);
    }
    table::html_grid(source, MAX_ROWS, MAX_CELLS, MAX_BYTES).0
}

/// Preserve Markdown table rows while dropping the separator line.
pub fn markdown_to_clipboard(markdown: &str) -> String {
    markdown_rows(markdown, 4096, 32_768, 8 * 1024 * 1024).iter().map(|row| row.join("\t")).collect::<Vec<_>>().join("\n")
}

fn markdown_rows(markdown: &str, max_rows: usize, max_cells: usize, max_bytes: usize) -> Vec<Vec<String>> {
    try_markdown_rows(markdown, max_rows, max_cells, max_bytes).unwrap_or_default()
}

fn try_markdown_rows(markdown: &str, max_rows: usize, max_cells: usize, max_bytes: usize) -> Result<Vec<Vec<String>>, TableExpansionError> {
    if markdown.len() > max_bytes {
        return Err(TableExpansionError::ByteLimit);
    }
    let mut out = Vec::new();
    let mut cells = 0usize;
    let mut bytes = 0usize;
    for line in markdown.lines() {
        let Some(content) = line.trim().strip_prefix('|').and_then(|line| line.strip_suffix('|')) else { continue };
        let row = content.split('|').take(max_cells.saturating_add(1)).map(|cell| cell.trim().to_owned()).collect::<Vec<_>>();
        if row.len() > max_cells {
            return Err(TableExpansionError::StructureLimit);
        }
        if row.iter().all(|cell| {
            let dashes = cell.trim_matches(':');
            !dashes.is_empty() && dashes.chars().all(|ch| ch == '-')
        }) {
            continue;
        }
        cells = cells.saturating_add(row.len());
        bytes = bytes.saturating_add(row.iter().fold(0usize, |total, cell| total.saturating_add(cell.len())));
        if out.len() >= max_rows || cells > max_cells || bytes > max_bytes {
            return Err(TableExpansionError::StructureLimit);
        }
        out.push(row);
    }
    Ok(out)
}

/// Build safe clipboard HTML from parsed cell text; remote markup and attributes are not copied.
pub fn table_rows_to_html(rows: &[Vec<String>]) -> Option<String> {
    const MAX_ROWS: usize = 4096;
    const MAX_CELLS: usize = 32_768;
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let cells = rows.iter().fold(0usize, |total, row| total.saturating_add(row.len()));
    let text_bytes = rows.iter().flatten().fold(0usize, |total, cell| total.saturating_add(cell.len()));
    if rows.is_empty() || rows.len() > MAX_ROWS || cells > MAX_CELLS || text_bytes > MAX_BYTES {
        return None;
    }
    let mut html = String::from("<table><tbody>");
    for row in rows {
        html.push_str("<tr>");
        for cell in row {
            html.push_str("<td>");
            for ch in cell.chars() {
                match ch {
                    '&' => html.push_str("&amp;"),
                    '<' => html.push_str("&lt;"),
                    '>' => html.push_str("&gt;"),
                    '"' => html.push_str("&quot;"),
                    '\'' => html.push_str("&#39;"),
                    '\n' => html.push_str("<br>"),
                    _ => html.push(ch),
                }
                if html.len() > MAX_BYTES {
                    return None;
                }
            }
            html.push_str("</td>");
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    (html.len() <= MAX_BYTES).then_some(html)
}

fn append_html_text(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some((before, entity_and_tail)) = rest.split_once('&') {
        out.push_str(before);
        let Some((entity, tail)) = entity_and_tail.split_once(';') else {
            out.push('&');
            out.push_str(entity_and_tail);
            return;
        };
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => decode_entity(entity, 2),
            _ if entity.starts_with('#') => decode_entity(entity, 1),
            _ => None,
        };
        if let Some(character) = decoded {
            out.push(character);
        } else {
            out.push('&');
            out.push_str(entity);
            out.push(';');
        }
        rest = tail;
    }
    out.push_str(rest);
}

fn decode_entity(entity: &str, offset: usize) -> Option<char> {
    let number = entity.get(offset..)?;
    let parsed = if offset == 2 { u32::from_str_radix(number, 16).ok() } else { number.parse::<u32>().ok() };
    parsed.and_then(char::from_u32)
}
