use super::{LayoutRegion, SelectionDocument, TableCell, TableRegion, json_number, normalized, parse_rect, valid_rect};
use serde_json::Value;
use thiserror::Error;

pub const MAX_SELECTION_BYTES: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_WORK: usize = 500_000;
const MAX_PAGES: usize = 4096;
const MAX_LINES: usize = 50_000;
const MAX_TABLES: usize = 4096;
const MAX_LAYOUT_REGIONS: usize = 50_000;
const MAX_COLUMN_WIDTHS: usize = 4096;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SelectionError {
    #[error("NanoDoc element limit exceeded: {0}")]
    Limit(&'static str),
    #[error("unsupported NanoDoc geometry: {0}")]
    Geometry(&'static str),
    #[error("NanoDoc computation limit exceeded: {0}")]
    WorkLimit(&'static str),
    #[error("NanoDoc memory limit exceeded: {0}")]
    MemoryLimit(&'static str),
}

#[derive(Default)]
struct Parser {
    out: SelectionDocument,
    work: usize,
    bytes: usize,
    lines: usize,
    element: usize,
    layout_pages: std::collections::BTreeSet<usize>,
}

pub fn parse_page_rotations(value: &Value) -> Result<std::collections::BTreeMap<usize, f32>, SelectionError> {
    let mut rotations = std::collections::BTreeMap::new();
    let Some(pages) = value.get("page_info").or_else(|| value.get("data").and_then(|d| d.get("page_info"))).and_then(Value::as_object) else {
        return Ok(rotations);
    };
    if pages.len() > MAX_PAGES {
        return Err(SelectionError::Limit("4096 pages"));
    }
    for (key, info) in pages {
        let Some(page) = key.parse::<usize>().ok().and_then(|page| page.checked_sub(1)).filter(|page| *page < 100_000) else {
            continue;
        };
        if let Some(value) = info.get("rotation") {
            let angle = json_number(value).filter(|angle| angle.abs() <= 3600.0).ok_or(SelectionError::Geometry("invalid page rotation"))?;
            rotations.insert(page, angle.rem_euclid(360.0));
        }
    }
    Ok(rotations)
}

pub(super) fn document(value: &Value) -> Result<Option<SelectionDocument>, SelectionError> {
    let mut parser = Parser::default();
    parser.out.page_rotations = parse_page_rotations(value)?;
    if let Some(pages) = value.get("page_info").and_then(Value::as_object) {
        parser.work = parser.work.saturating_add(pages.len());
        if parser.work > MAX_WORK {
            return Err(SelectionError::WorkLimit("500000 JSON nodes"));
        }
    }
    parser.walk(value, None, 0)?;
    Ok((!parser.out.tables.is_empty() || !parser.out.layout.is_empty() || !parser.out.page_rotations.is_empty()).then_some(parser.out))
}

impl Parser {
    fn visit(&mut self) -> Result<(), SelectionError> {
        self.work = self.work.saturating_add(1);
        if self.work > MAX_WORK { Err(SelectionError::WorkLimit("500000 geometry nodes")) } else { Ok(()) }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), SelectionError> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > MAX_SELECTION_BYTES { Err(SelectionError::MemoryLimit("32 MiB of element data")) } else { Ok(()) }
    }

    fn text(&mut self, text: &str) -> Result<String, SelectionError> {
        // Include spare vector/string capacity in the conservative retained-data estimate.
        self.charge(text.len().saturating_mul(2))?;
        Ok(text.to_owned())
    }

    fn walk(&mut self, value: &Value, inherited: Option<usize>, depth: usize) -> Result<(), SelectionError> {
        self.visit()?;
        if depth > MAX_DEPTH {
            return Err(SelectionError::Limit("64 nesting levels"));
        }
        match value {
            Value::Array(values) => {
                for value in values {
                    self.walk(value, inherited, depth.saturating_add(1))?;
                }
            }
            Value::Object(object) => {
                let page = self.object_page(value)?.or(inherited);
                self.layout(value, page)?;
                if is_table(value) {
                    self.table(value, page)?;
                }
                for (key, child) in object {
                    if matches!(
                        key.as_str(),
                        "lines" | "text_lines" | "cells" | "locations" | "page_info" | "grid" | "merged" | "source_file" | "version" | "chars"
                    ) {
                        continue;
                    }
                    self.walk(child, page, depth.saturating_add(1))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn object_page(&mut self, value: &Value) -> Result<Option<usize>, SelectionError> {
        let mut page = direct_page(value);
        // Locations are flat in the contract. Never recursively search their trees.
        if let Some(locations) = value.get("locations").and_then(Value::as_array) {
            for location in locations {
                self.visit()?;
                if location.get("rotation").is_some_and(|angle| json_number(angle).is_none_or(|angle| angle.abs() > 0.001)) {
                    return Err(SelectionError::Geometry("unsupported per-location rotation"));
                }
                page = page.or_else(|| direct_page(location));
            }
        }
        Ok(page)
    }

    /// Extract complete element text from the service payload, never glyph arrays.
    fn content(&mut self, value: &Value, depth: usize) -> Result<String, SelectionError> {
        self.visit()?;
        if depth > MAX_DEPTH {
            return Err(SelectionError::Limit("64 nesting levels"));
        }
        if let Some(text) = value.as_str() {
            return self.text(text);
        }
        if let Some(items) = value.as_array() {
            let mut out = String::new();
            for item in items {
                let text = self.content(item, depth.saturating_add(1))?;
                if !text.is_empty() {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    self.charge(text.len().saturating_add(1))?;
                    out.push_str(&text);
                }
            }
            return Ok(out);
        }
        for key in ["text", "content", "latex", "lines", "text_lines", "children"] {
            if let Some(child) = value.get(key) {
                let text = self.content(child, depth.saturating_add(1))?;
                if !text.trim().is_empty() {
                    return Ok(text);
                }
            }
        }
        Ok(String::new())
    }

    fn layout(&mut self, value: &Value, inherited: Option<usize>) -> Result<(), SelectionError> {
        let kind = value.get("type").and_then(Value::as_str).or_else(|| value.get("lines").map(|_| "paragraph"));
        let (Some(kind), Some(locations)) = (kind, value.get("locations").and_then(Value::as_array)) else { return Ok(()) };
        // Labels are metadata, not arbitrary remote text or unbounded payloads.
        let kind = if kind.len() <= 64 && kind.chars().all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | ' ')) && !kind.is_empty() {
            kind
        } else {
            "block"
        };
        let element = self.element;
        self.element = self.element.saturating_add(1);
        let text: std::sync::Arc<str> = self.content(value, 0)?.into();
        let table = is_table(value).then_some(self.out.tables.len());
        for location in locations {
            self.visit()?;
            let (Some(page), Some(rect)) = (direct_page(location).or(inherited), location.get("box").and_then(parse_rect)) else { continue };
            if !valid_rect(rect) {
                continue;
            }
            if self.out.layout.len() >= MAX_LAYOUT_REGIONS {
                return Err(SelectionError::Limit("50000 layout regions"));
            }
            if self.layout_pages.insert(page) {
                if self.layout_pages.len() > MAX_PAGES {
                    return Err(SelectionError::Limit("4096 layout pages"));
                }
                self.charge(128)?;
            }
            self.charge(2 * std::mem::size_of::<LayoutRegion>())?;
            let kind = self.text(kind)?;
            self.out.layout.push(LayoutRegion { element, page, kind, rect: normalized(rect), text: text.clone(), table });
        }
        Ok(())
    }

    fn table(&mut self, value: &Value, inherited: Option<usize>) -> Result<(), SelectionError> {
        let mut cells: std::collections::BTreeMap<usize, Vec<TableCell>> = std::collections::BTreeMap::new();
        let mut split_cells = std::collections::BTreeSet::new();
        if let Some(values) = value.get("cells").and_then(Value::as_object) {
            // Bound sorting before allocating references. Retained cell storage is
            // charged below; the copy grid limit does not constrain a document.
            if values.len() > MAX_WORK.saturating_sub(self.work) {
                return Err(SelectionError::WorkLimit("500000 geometry nodes"));
            }
            let mut ordered: Vec<_> = values.iter().filter_map(|(key, value)| grid_key(key).map(|position| (position, value))).collect();
            ordered.sort_unstable_by_key(|(position, _)| *position);
            let spans = merged_spans(value, &mut self.work)?;
            for ((row, column), cell) in ordered {
                self.visit()?;
                let mut page = direct_page(cell);
                if let Some(lines) = cell.get("lines").and_then(Value::as_array) {
                    for line in lines {
                        self.visit()?;
                        page = page.or_else(|| direct_page(line));
                    }
                }
                let (row_span, column_span) = spans.get(&(row, column)).copied().unwrap_or((1, 1));
                let fragments = self.cell_fragments(cell, page.or(inherited))?;
                if fragments.len() > 1 {
                    split_cells.insert((row, column));
                }
                for (page, mut cell) in fragments {
                    cell.row = row;
                    cell.column = column;
                    cell.row_span = row_span;
                    cell.column_span = column_span;
                    self.charge(2 * std::mem::size_of::<TableCell>() + 128)?;
                    cells.entry(page).or_default().push(cell);
                }
            }
        }
        let Some(locations) = value.get("locations").and_then(Value::as_array) else { return Ok(()) };
        let column_widths = table_column_widths(value, &cells);
        self.charge(column_widths.capacity().saturating_mul(std::mem::size_of::<u32>()).saturating_add(128))?;
        let payload = ["table_body", "markdown", "text", "html"]
            .into_iter()
            .find_map(|key| value.get(key).and_then(Value::as_str).filter(|text| !text.trim().is_empty()))
            .unwrap_or_default();
        let payload = self.text(payload)?;
        self.charge(2 * std::mem::size_of::<super::TableSource>())?;
        let source = std::sync::Arc::new(super::TableSource { id: self.out.tables.len(), column_widths, payload, cells, split_cells });
        for location in locations {
            self.visit()?;
            let (Some(page), Some(rect)) = (direct_page(location).or(inherited), location.get("box").and_then(parse_rect)) else { continue };
            if !valid_rect(rect) {
                continue;
            }
            if location.get("rotation").is_some_and(|angle| json_number(angle).is_none_or(|angle| angle.abs() > 0.001)) {
                return Err(SelectionError::Geometry("unsupported per-location rotation"));
            }
            if self.out.tables.len() >= MAX_TABLES {
                return Err(SelectionError::Limit("4096 table regions"));
            }
            self.charge(2 * std::mem::size_of::<TableRegion>())?;
            self.out.tables.push(TableRegion { page, rect: normalized(rect), source: source.clone() });
        }
        Ok(())
    }

    /// Split structural cells only using explicit page locations and line text.
    fn cell_fragments(&mut self, cell: &Value, inherited: Option<usize>) -> Result<Vec<(usize, TableCell)>, SelectionError> {
        let mut locations = std::collections::BTreeMap::new();
        if let Some(values) = cell.get("locations").and_then(Value::as_array) {
            for location in values {
                self.visit()?;
                if let Some(page) = direct_page(location).or(inherited) {
                    locations.entry(page).or_insert_with(|| location.get("box").and_then(parse_rect).filter(|r| valid_rect(*r)).map(normalized));
                }
                if locations.len() > MAX_PAGES {
                    return Err(SelectionError::Limit("4096 cell pages"));
                }
            }
        }
        for line in cell.get("lines").and_then(Value::as_array).into_iter().flatten() {
            self.visit()?;
            if let Some(page) = direct_page(line).or(inherited) {
                locations.entry(page).or_insert(None);
            }
            if locations.len() > MAX_PAGES {
                return Err(SelectionError::Limit("4096 cell pages"));
            }
        }
        if locations.is_empty()
            && let Some(page) = inherited
        {
            locations.insert(page, cell.get("box").and_then(parse_rect).filter(|r| valid_rect(*r)).map(normalized));
        } else if let Some(page) = inherited
            && let Some(rect) = cell.get("box").and_then(parse_rect).filter(|r| valid_rect(*r))
        {
            locations.insert(page, Some(normalized(rect)));
        }
        let split = locations.len() > 1;
        let mut fragments = Vec::new();
        for (page, rect) in locations {
            let text = if split {
                let mut text = String::new();
                for line in cell.get("lines").and_then(Value::as_array).into_iter().flatten() {
                    self.visit()?;
                    self.lines = self.lines.saturating_add(1);
                    if self.lines > MAX_LINES {
                        return Err(SelectionError::Limit("50000 lines"));
                    }
                    if direct_page(line).or(inherited) == Some(page) {
                        let part = self.content(line, 0)?;
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        self.charge(part.len().saturating_add(1))?;
                        text.push_str(&part);
                    }
                }
                text
            } else {
                self.content(cell, 0)?
            };
            self.charge(2 * std::mem::size_of::<TableCell>())?;
            fragments.push((page, TableCell { row: 0, column: 0, row_span: 1, column_span: 1, rect, text }));
        }
        Ok(fragments)
    }
}

/// Use actual source boundaries, including merged-cell edges, rather than giving
/// every logical column equal width (a two-column merge need not occupy 2/3).
fn table_column_widths(value: &Value, cells: &std::collections::BTreeMap<usize, Vec<TableCell>>) -> Vec<u32> {
    let count = cells.values().flatten().map(|cell| cell.column.saturating_add(cell.column_span)).max().unwrap_or_default();
    if count == 0 || count > MAX_COLUMN_WIDTHS {
        return Vec::new();
    }
    let Some(rect) = value
        .get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|location| location.get("box").and_then(parse_rect))
        .find(|rect| valid_rect(*rect))
        .map(normalized)
    else {
        return Vec::new();
    };
    let mut edges = vec![None; count.saturating_add(1)];
    if let Some(first) = edges.first_mut() {
        *first = Some(rect[0]);
    }
    if let Some(last) = edges.last_mut() {
        *last = Some(rect[2]);
    }
    if let Some(columns) =
        value.get("grid").and_then(|grid| grid.get("columns")).and_then(Value::as_array).filter(|columns| columns.len() == count.saturating_sub(1))
    {
        for (slot, boundary) in edges.iter_mut().skip(1).zip(columns) {
            *slot = json_number(boundary);
        }
    } else {
        for cell in cells.values().flatten() {
            let Some(rect) = cell.rect else { continue };
            if let Some(slot) = edges.get_mut(cell.column) {
                slot.get_or_insert(rect[0]);
            }
            if let Some(slot) = edges.get_mut(cell.column.saturating_add(cell.column_span)) {
                slot.get_or_insert(rect[2]);
            }
        }
    }
    let total = f64::from(rect[2]) - f64::from(rect[0]);
    let mut widths = Vec::with_capacity(count);
    for pair in edges.windows(2) {
        let (Some(Some(left)), Some(Some(right))) = (pair.first(), pair.get(1)) else { return Vec::new() };
        let width = (f64::from(*right) - f64::from(*left)) / total;
        if !width.is_finite() || width <= 0.0 || width > 1.0 {
            return Vec::new();
        }
        widths.push((width * 1_000_000.0).round().max(1.0) as u32);
    }
    widths
}

fn direct_page(value: &Value) -> Option<usize> {
    for key in ["page_index", "pageIndex"] {
        if let Some(page) = value.get(key).and_then(Value::as_u64).and_then(|page| usize::try_from(page).ok()) {
            return (page < 100_000).then_some(page);
        }
    }
    for key in ["page", "page_number", "pageNumber"] {
        if let Some(page) = value.get(key).and_then(Value::as_u64).and_then(|page| usize::try_from(page).ok()).and_then(|page| page.checked_sub(1)) {
            return (page < 100_000).then_some(page);
        }
    }
    None
}

fn is_table(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str).is_some_and(|kind| kind.eq_ignore_ascii_case("table")) || value.get("table_body").is_some()
}

fn grid_key(key: &str) -> Option<(usize, usize)> {
    let (row, column) = key.split_once('-')?;
    // Sparse coordinates allocate no grid. Bounds belong to copy-time expansion;
    // discarding distant cells here would silently truncate a large table.
    Some((row.parse::<usize>().ok()?, column.parse::<usize>().ok()?))
}

type GridSpans = std::collections::BTreeMap<(usize, usize), (usize, usize)>;

fn merged_spans(value: &Value, work: &mut usize) -> Result<GridSpans, SelectionError> {
    let mut spans = std::collections::BTreeMap::new();
    if let Some(groups) = value.get("merged").and_then(Value::as_array) {
        for group in groups {
            *work = work.saturating_add(1);
            if *work > MAX_WORK {
                return Err(SelectionError::WorkLimit("500000 geometry nodes"));
            }
            let Some(positions) = group.as_array() else { continue };
            let (mut row, mut column, mut end_row, mut end_column) = (usize::MAX, usize::MAX, 0, 0);
            for position in positions {
                *work = work.saturating_add(1);
                if *work > MAX_WORK {
                    return Err(SelectionError::WorkLimit("500000 geometry nodes"));
                }
                let Some(pair) = position.as_array().filter(|pair| pair.len() == 2) else { continue };
                let (Some(r), Some(c)) = (pair.first().and_then(Value::as_u64), pair.get(1).and_then(Value::as_u64)) else { continue };
                let (Ok(r), Ok(c)) = (usize::try_from(r), usize::try_from(c)) else { continue };
                row = row.min(r);
                column = column.min(c);
                end_row = end_row.max(r);
                end_column = end_column.max(c);
            }
            if row != usize::MAX {
                spans.insert((row, column), (end_row.saturating_sub(row).saturating_add(1), end_column.saturating_sub(column).saturating_add(1)));
            }
        }
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn complete_block_content_comes_from_text_content_or_lines_without_characters() {
        for (payload, expected) in [
            (json!({"text":"整段 😀"}), "整段 😀"),
            (json!({"content":"content"}), "content"),
            (json!({"latex":r"\frac{a}{b}"}), r"\frac{a}{b}"),
            (json!({"lines":[{"text":"first"},{"text":"second"}]}), "first\nsecond"),
        ] {
            let mut item = json!({"type":"paragraph","locations":[{"page":1,"box":[1,2,90,40]}]});
            item.as_object_mut().unwrap().extend(payload.as_object().unwrap().clone());
            let parsed = document(&json!({"items":[item]})).unwrap().unwrap();
            assert_eq!(parsed.layout[0].text.as_ref(), expected);
        }
    }
    #[test]
    fn character_payloads_are_ignored_and_never_supply_block_content() {
        let parsed = document(&json!({"items":[{"type":"text", "chars":[{"text":"wrong","box":[0,0,10,10]}],
            "lines":[{"chars":[{"text":"wrong"}]}], "locations":[{"page":1,"box":[0,0,100,100]}]}]}))
        .unwrap()
        .unwrap();
        assert!(parsed.layout[0].text.is_empty());
    }
    #[test]
    fn multiple_locations_share_complete_content_and_element_identity() {
        let parsed = document(
            &json!({"items":[{"type":"paragraph","text":"complete", "locations":[{"page":1,"box":[1,2,30,40]},{"page":2,"box":[1,2,30,40]}]}]}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(parsed.layout.len(), 2);
        assert_eq!(parsed.layout[0].element, parsed.layout[1].element);
        assert!(std::sync::Arc::ptr_eq(&parsed.layout[0].text, &parsed.layout[1].text));
    }
    #[test]
    fn html_table_needs_no_cells_or_character_geometry() {
        let parsed = document(&json!({"items":[{"type":"table","table_body":"<table><tr><td>A</td><td></td></tr><tr><td>B</td><td>C</td></tr></table>","locations":[{"page":1,"box":[0,0,100,100]}]}]})).unwrap().unwrap();
        assert_eq!(parsed.tables[0].source.expand(&[0]).unwrap()[0].rows, vec![vec!["A", ""], vec!["B", "C"]]);
        assert_eq!(parsed.layout[0].table, Some(0));
    }
    #[test]
    fn invalid_rotation_and_budget_exhaustion_return_classified_errors() {
        assert!(matches!(document(&json!({"page_info":{"1":{"rotation":"bad"}}})), Err(SelectionError::Geometry(_))));
        let mut parser = Parser { bytes: MAX_SELECTION_BYTES, ..Default::default() };
        assert!(matches!(parser.content(&json!("x"), 0), Err(SelectionError::MemoryLimit(_))));
        let mut parser = Parser { work: MAX_WORK, ..Default::default() };
        assert!(matches!(parser.content(&json!("x"), 0), Err(SelectionError::WorkLimit(_))));
    }
}

#[cfg(test)]
mod block_table_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cells_without_any_geometry_keep_complete_text_and_logical_rows() {
        let parsed = document(&json!({"items":[{"type":"table","locations":[{"page":1,"box":[0,0,100,100]}],
            "cells":{"0-0":{"text":"A"},"0-1":{"text":""},"1-0":{"lines":[{"text":"B"}]},"1-1":{"text":"C"}}}]}))
        .unwrap()
        .unwrap();
        assert_eq!(parsed.tables[0].source.expand(&[0]).unwrap()[0].rows, vec![vec!["A", ""], vec!["B", "C"]]);
        assert!(parsed.tables[0].source.column_widths.is_empty());
    }
}
