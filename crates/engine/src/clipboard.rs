//! UI-independent representations of one immutable selection snapshot.
//!
//! Callers must check copy permission before reading a document's selection. This module
//! only serializes supplied fragments; it never reads a document or the system clipboard.
//! Plain text is required and never truncated. Rich formats have independent byte budgets.

/// Maximum bytes in each generated representation, including escaping and delimiters.
pub const MAX_FORMAT_BYTES: usize = 8 * 1024 * 1024;
const MAX_FRAGMENTS: usize = 4096;
const MAX_ROWS: usize = 4096;
pub(crate) const MAX_CELLS: usize = 32_768;
// Word's interoperable table limit. Other formats can still represent wider selections.
const MAX_RTF_COLUMNS: usize = 63;
// One physical width in both rich formats: 450 pt / 600 CSS px.
const TABLE_WIDTH_TWIPS: usize = 9000;
// Office Word pastes HTML/RTF tables without visible borders unless each cell specifies them.
const HTML_CELL_BORDER_STYLE: &str = "border:1px solid #000";
const RTF_ROW_BORDERS: &str = "\\trbrdrt\\brdrs\\brdrw10\\brdrcf1\\trbrdrl\\brdrs\\brdrw10\\brdrcf1\\trbrdrb\\brdrs\\brdrw10\\brdrcf1\\trbrdrr\\brdrs\\brdrw10\\brdrcf1\\trbrdrh\\brdrs\\brdrw10\\brdrcf1\\trbrdrv\\brdrs\\brdrw10\\brdrcf1";
const RTF_CELL_BORDERS: &str =
    "\\clbrdrt\\brdrs\\brdrw10\\brdrcf1\\clbrdrl\\brdrs\\brdrw10\\brdrcf1\\clbrdrb\\brdrs\\brdrw10\\brdrcf1\\clbrdrr\\brdrs\\brdrw10\\brdrcf1";
pub(crate) mod math;
mod tables;
pub use math::RichSegment;

/// Owned selected content in reading order, without any unselected source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardFragment {
    Text(String),
    /// Mixed text and LaTeX math segments (used for NanoDoc formulas and inline-math blocks).
    Rich(Vec<RichSegment>),
    /// Rows and cells in selection order. Empty cells supplied by the caller stay empty.
    Table(Vec<Vec<String>>),
    /// Rectangular logical grid; covered slots are empty and rich formats retain merges.
    SpannedTable {
        rows: Vec<Vec<String>>,
        spans: Vec<ClipboardTableSpan>,
    },
    /// Selected source grid, retaining logical coordinates across page boundaries.
    StructuredTable(ClipboardTable),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardTable {
    pub rows: Vec<Vec<String>>,
    pub spans: Vec<ClipboardTableSpan>,
    /// Positive relative widths for these columns, or empty for equal defaults.
    pub column_widths: Vec<u32>,
    pub source: Option<ClipboardTableSource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardTableSource {
    pub table: usize,
    pub page: usize,
    pub row: usize,
    pub column: usize,
}

/// A merged range anchored at a zero-based logical row/column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardTableSpan {
    pub row: usize,
    pub column: usize,
    pub row_span: usize,
    pub column_span: usize,
}

impl ClipboardFragment {
    fn table_rows(&self) -> Option<&[Vec<String>]> {
        match self {
            Self::Text(_) | Self::Rich(_) => None,
            Self::Table(rows) | Self::SpannedTable { rows, .. } => Some(rows),
            Self::StructuredTable(table) => Some(&table.rows),
        }
    }

    fn spans(&self) -> &[ClipboardTableSpan] {
        match self {
            Self::SpannedTable { spans, .. } => spans,
            Self::StructuredTable(table) => &table.spans,
            _ => &[],
        }
    }

    fn column_widths(&self) -> &[u32] {
        match self {
            Self::StructuredTable(table) => &table.column_widths,
            _ => &[],
        }
    }

    fn has_text(&self) -> bool {
        match self {
            Self::Text(text) => !text.is_empty(),
            Self::Rich(segments) => segments.iter().any(|segment| match segment {
                RichSegment::Text(text) => !text.is_empty(),
                RichSegment::Math { latex, .. } => !latex.trim().is_empty(),
            }),
            Self::Table(rows) | Self::SpannedTable { rows, .. } | Self::StructuredTable(ClipboardTable { rows, .. }) => {
                rows.len() > 1 || rows.iter().any(|row| row.len() > 1 || row.iter().any(|cell| !cell.is_empty()))
            }
        }
    }

    fn text_bytes(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Rich(segments) => segments.iter().fold(0usize, |bytes, segment| {
                bytes.saturating_add(match segment {
                    RichSegment::Text(text) => text.len(),
                    RichSegment::Math { latex, .. } => latex.len(),
                })
            }),
            Self::Table(rows) | Self::SpannedTable { rows, .. } | Self::StructuredTable(ClipboardTable { rows, .. }) => {
                rows.iter().fold(rows.len().saturating_sub(1), |bytes, row| {
                    row.iter().fold(bytes.saturating_add(row.len().saturating_sub(1)), |bytes, cell| bytes.saturating_add(cell.len()))
                })
            }
        }
    }
}

/// A bounded immutable-content snapshot, assembled in reading order (including across pages).
/// Extending consumes the previous snapshot, so a failed extension cannot publish a prefix.
#[derive(Default)]
pub struct ClipboardSelection {
    fragments: Vec<ClipboardFragment>,
    bytes: usize,
    rows: usize,
    cells: usize,
}

impl ClipboardSelection {
    pub fn extend(mut self, fragments: Vec<ClipboardFragment>) -> Result<Self, ClipboardError> {
        for fragment in fragments {
            validate(std::slice::from_ref(&fragment))?;
            if !fragment.has_text() {
                continue;
            }
            self.bytes = self.bytes.saturating_add(fragment.text_bytes()).saturating_add(usize::from(!self.fragments.is_empty()));
            if self.bytes > MAX_FORMAT_BYTES {
                return Err(ClipboardError::ByteLimit { limit: MAX_FORMAT_BYTES });
            }
            if let Some(rows) = fragment.table_rows() {
                self.rows = self.rows.saturating_add(rows.len());
                self.cells = rows.iter().fold(self.cells, |cells, row| cells.saturating_add(row.len()));
            }
            if self.fragments.len() >= MAX_FRAGMENTS || self.rows > MAX_ROWS || self.cells > MAX_CELLS {
                return Err(ClipboardError::StructureLimit);
            }
            self.fragments.push(fragment);
        }
        Ok(self)
    }

    pub fn build(&self) -> Result<ClipboardBuild, ClipboardError> {
        build(&self.fragments)
    }

    /// Explicit HTML source export, separate from clipboard plain text and rich formats.
    pub fn markup(&self) -> Result<String, ClipboardError> {
        markup(&self.fragments)
    }
}

/// Equivalent content ready for a platform writer. Missing formats must not reuse old data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardPayload {
    /// Readable prose, with table rows separated by newlines and cells by tabs.
    pub plain_text: String,
    pub html: Option<String>,
    /// Unicode RTF with paragraphs and actual table rows/cells (up to 63 columns).
    pub rtf: Option<String>,
    /// TSV quotes fields containing tabs, line breaks or double quotes.
    pub tsv: Option<String>,
}

/// The rich representation omitted from a successful build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardFormat {
    Html,
    Rtf,
    Tsv,
}

impl ClipboardFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Rtf => "rtf",
            Self::Tsv => "tsv",
        }
    }
}

/// A build cannot provide complete readable text, or an optional representation exceeded a limit.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ClipboardError {
    #[error("the selection contains no copyable text")]
    EmptySelection,
    #[error("the clipboard representation exceeds {limit} bytes; copy a smaller selection")]
    ByteLimit { limit: usize },
    #[error("the selection exceeds {MAX_FRAGMENTS} fragments, {MAX_ROWS} table rows or {MAX_CELLS} cells; copy a smaller selection")]
    StructureLimit,
    #[error("RTF table rows must contain from 1 to {MAX_RTF_COLUMNS} cells; copy a narrower selection or supply an empty cell for an empty row")]
    RtfTableShape,
    #[error("merged table ranges must be non-overlapping, within a bounded rectangular grid, and cover only empty continuation slots")]
    TableSpanShape,
}

/// A format-specific failure that does not invalidate the other representations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardDiagnostic {
    pub format: ClipboardFormat,
    pub error: ClipboardError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardBuild {
    pub payload: ClipboardPayload,
    pub diagnostics: Vec<ClipboardDiagnostic>,
}

/// Serialize exactly these fragments into readable text, HTML, Unicode RTF and quoted TSV.
///
/// The borrowed slice is the shared snapshot for every serializer. A failed optional format
/// is omitted in full, with a diagnostic; failure to produce complete plain text is an error.
pub fn build(fragments: &[ClipboardFragment]) -> Result<ClipboardBuild, ClipboardError> {
    build_with_limit(fragments, MAX_FORMAT_BYTES)
}

fn build_with_limit(fragments: &[ClipboardFragment], limit: usize) -> Result<ClipboardBuild, ClipboardError> {
    validate(fragments)?;
    let fragments = tables::normalize(fragments)?;
    let fragments = fragments.as_ref();
    let plain_text = serialize_text(fragments, limit, false)?;
    if plain_text.is_empty() {
        return Err(ClipboardError::EmptySelection);
    }
    let mut diagnostics = Vec::new();
    let mut optional = |format, result| match result {
        Ok(text) => Some(text),
        Err(error) => {
            diagnostics.push(ClipboardDiagnostic { format, error });
            None
        }
    };
    let html = optional(ClipboardFormat::Html, serialize_html(fragments, limit, false));
    let rtf = optional(ClipboardFormat::Rtf, serialize_rtf(fragments, limit));
    let tsv = optional(ClipboardFormat::Tsv, serialize_text(fragments, limit, true));
    Ok(ClipboardBuild { payload: ClipboardPayload { plain_text, html, rtf, tsv }, diagnostics })
}

fn validate(fragments: &[ClipboardFragment]) -> Result<(), ClipboardError> {
    if fragments.len() > MAX_FRAGMENTS {
        return Err(ClipboardError::StructureLimit);
    }
    let (mut rows, mut cells) = (0usize, 0usize);
    for fragment in fragments {
        if let Some(table) = fragment.table_rows() {
            if matches!(fragment, ClipboardFragment::SpannedTable { .. } | ClipboardFragment::StructuredTable(_)) {
                SpanGrid::new(table, fragment.spans())?;
            }
            let widths = fragment.column_widths();
            if !widths.is_empty() && (widths.len() != table.iter().map(Vec::len).max().unwrap_or_default() || widths.contains(&0)) {
                return Err(ClipboardError::TableSpanShape);
            }
            rows = rows.saturating_add(table.len());
            if rows > MAX_ROWS {
                return Err(ClipboardError::StructureLimit);
            }
            for row in table {
                cells = cells.saturating_add(row.len());
                if cells > MAX_CELLS {
                    return Err(ClipboardError::StructureLimit);
                }
            }
        }
    }
    Ok(())
}

/// Explicit HTML source export for complete elements and native selections.
pub(crate) fn markup(fragments: &[ClipboardFragment]) -> Result<String, ClipboardError> {
    validate(fragments)?;
    serialize_html(&tables::normalize(fragments)?, MAX_FORMAT_BYTES, true)
}

/// Bounded logical-slot ownership shared by HTML and RTF. No remote markup is retained.
struct SpanGrid {
    columns: usize,
    owners: Vec<Option<usize>>,
}

impl SpanGrid {
    fn new(rows: &[Vec<String>], spans: &[ClipboardTableSpan]) -> Result<Self, ClipboardError> {
        let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
        if spans.is_empty() {
            return Ok(Self { columns, owners: Vec::new() });
        }
        let slots = rows.len().checked_mul(columns).filter(|slots| *slots <= MAX_CELLS).ok_or(ClipboardError::StructureLimit)?;
        if spans.len() > MAX_CELLS {
            return Err(ClipboardError::StructureLimit);
        }
        if columns == 0 || rows.iter().any(|row| row.len() != columns) {
            return Err(ClipboardError::TableSpanShape);
        }
        let mut owners = vec![None; slots];
        for (index, span) in spans.iter().enumerate() {
            let end_row = span.row.checked_add(span.row_span).filter(|end| *end <= rows.len()).ok_or(ClipboardError::TableSpanShape)?;
            let end_column = span.column.checked_add(span.column_span).filter(|end| *end <= columns).ok_or(ClipboardError::TableSpanShape)?;
            if span.row_span == 0 || span.column_span == 0 {
                return Err(ClipboardError::TableSpanShape);
            }
            for row in span.row..end_row {
                for column in span.column..end_column {
                    let slot = owners.get_mut(row.saturating_mul(columns).saturating_add(column)).ok_or(ClipboardError::TableSpanShape)?;
                    if slot.is_some()
                        || ((row, column) != (span.row, span.column)
                            && rows.get(row).and_then(|row| row.get(column)).is_none_or(|text| !text.is_empty()))
                    {
                        return Err(ClipboardError::TableSpanShape);
                    }
                    *slot = Some(index);
                }
            }
        }
        Ok(Self { columns, owners })
    }

    fn span<'a>(&self, row: usize, column: usize, spans: &'a [ClipboardTableSpan]) -> Option<&'a ClipboardTableSpan> {
        self.owners.get(row.checked_mul(self.columns)?.checked_add(column)?).copied().flatten().and_then(|index| spans.get(index))
    }
}

struct Output {
    text: String,
    limit: usize,
}

impl Output {
    fn new(limit: usize) -> Self {
        Self { text: String::new(), limit }
    }

    fn push(&mut self, part: &str) -> Result<(), ClipboardError> {
        if part.len() > self.limit.saturating_sub(self.text.len()) {
            return Err(ClipboardError::ByteLimit { limit: self.limit });
        }
        self.text.push_str(part);
        Ok(())
    }

    fn character(&mut self, ch: char) -> Result<(), ClipboardError> {
        self.push(ch.encode_utf8(&mut [0; 4]))
    }

    fn html(&mut self, text: &str, in_cell: bool) -> Result<(), ClipboardError> {
        for ch in text.chars() {
            match ch {
                '&' => self.push("&amp;")?,
                '<' => self.push("&lt;")?,
                '>' => self.push("&gt;")?,
                '"' => self.push("&quot;")?,
                '\'' => self.push("&#39;")?,
                // Excel otherwise imports a break as another spreadsheet row,
                // merging adjacent cells vertically to match the HTML layout.
                '\n' if in_cell => self.push("<br style=\"mso-data-placement:same-cell\">")?,
                '\n' => self.push("<br>")?,
                _ => self.character(ch)?,
            }
        }
        Ok(())
    }

    fn field(&mut self, text: &str, quoted: bool) -> Result<(), ClipboardError> {
        if !quoted || !text.contains(['\t', '\n', '\r', '"']) {
            return self.push(text);
        }
        self.push("\"")?;
        for ch in text.chars() {
            if ch == '"' {
                self.push("\"")?;
            }
            self.character(ch)?;
        }
        self.push("\"")
    }

    fn table_column(&mut self, element: &str, column: usize, boundaries: &[usize], span: Option<&ClipboardTableSpan>) -> Result<(), ClipboardError> {
        // Reuse RTF's physical boundaries, including rounding remainders.
        let left = boundaries.get(column).copied().ok_or(ClipboardError::TableSpanShape)?;
        let right = boundaries.get(column.saturating_add(span.map_or(1, |span| span.column_span))).copied().ok_or(ClipboardError::TableSpanShape)?;
        let width = right.saturating_sub(left);
        let pixels = (right / 15).saturating_sub(left / 15);
        self.push(&format!("<{element} width=\"{pixels}\" style=\"width:{}.{:02}pt", width / 20, (width % 20) * 5))?;
        if element == "td" {
            self.push(";")?;
            self.push(HTML_CELL_BORDER_STYLE)?;
        }
        self.push("\"")?;
        if let Some(span) = span {
            if span.row_span > 1 {
                self.push(&format!(" rowspan=\"{}\"", span.row_span))?;
            }
            if span.column_span > 1 {
                self.push(&format!(" colspan=\"{}\"", span.column_span))?;
            }
        }
        self.push(">")
    }
}

fn serialize_text(fragments: &[ClipboardFragment], limit: usize, quoted: bool) -> Result<String, ClipboardError> {
    let mut out = Output::new(limit);
    for fragment in fragments.iter().filter(|fragment| fragment.has_text()) {
        if !out.text.is_empty() {
            out.push("\n")?;
        }
        match fragment {
            ClipboardFragment::Text(text) => out.field(text, quoted)?,
            ClipboardFragment::Rich(segments) => {
                let text = math::segments_to_plain_text(segments);
                out.field(&text, quoted)?;
            }
            ClipboardFragment::Table(rows)
            | ClipboardFragment::SpannedTable { rows, .. }
            | ClipboardFragment::StructuredTable(ClipboardTable { rows, .. }) => {
                let convert_math = matches!(fragment, ClipboardFragment::StructuredTable(_));
                for (index, row) in rows.iter().enumerate() {
                    if index > 0 {
                        out.push("\n")?;
                    }
                    for (column, cell) in row.iter().enumerate() {
                        if column > 0 {
                            out.push("\t")?;
                        }
                        if convert_math && math::has_inline_math(cell) {
                            let converted = math::segments_to_plain_text(&math::split_inline_math(cell));
                            out.field(&converted, quoted)?;
                        } else {
                            out.field(cell, quoted)?;
                        }
                    }
                }
            }
        }
    }
    Ok(out.text)
}

fn serialize_rich_html(out: &mut Output, segments: &[RichSegment], in_cell: bool, source: bool) -> Result<(), ClipboardError> {
    for segment in segments {
        match segment {
            RichSegment::Text(text) => out.html(text, in_cell)?,
            RichSegment::Math { latex, display } => {
                if source && let Some(equation) = math::to_html_equation(latex, *display, true) {
                    out.push(&equation)?;
                } else if !source && let Some(rich) = math::to_rich_html(latex, in_cell) {
                    out.push(&rich)?;
                } else {
                    out.html(&math::to_unicode(latex), in_cell)?;
                }
            }
        }
    }
    Ok(())
}

fn serialize_html(fragments: &[ClipboardFragment], limit: usize, source: bool) -> Result<String, ClipboardError> {
    let mut out = Output::new(limit);
    for fragment in fragments.iter().filter(|fragment| fragment.has_text()) {
        if source && !out.text.is_empty() {
            out.push("\n")?;
        }
        match fragment {
            ClipboardFragment::Text(text) if source => out.push(text)?,
            ClipboardFragment::Text(text) => {
                out.push("<p style=\"white-space:pre-wrap\">")?;
                out.html(text, false)?;
                out.push("</p>")?;
            }
            ClipboardFragment::Rich(segments) => {
                let standalone_display = matches!(segments.as_slice(), [RichSegment::Math { display: true, .. }]);
                if !source {
                    out.push(if standalone_display { "<p>" } else { "<p style=\"white-space:pre-wrap\">" })?;
                }
                serialize_rich_html(&mut out, segments, false, source)?;
                if !source {
                    out.push("</p>")?;
                }
            }
            ClipboardFragment::Table(rows)
            | ClipboardFragment::SpannedTable { rows, .. }
            | ClipboardFragment::StructuredTable(ClipboardTable { rows, .. }) => {
                let convert_math = matches!(fragment, ClipboardFragment::StructuredTable(_));
                out.push(&format!(
                    "<table border=\"1\" cellspacing=\"0\" style=\"white-space:pre-wrap;table-layout:fixed;mso-table-layout-alt:fixed;border-collapse:collapse;{HTML_CELL_BORDER_STYLE};width:{}pt\" width=\"{}\"><colgroup>",
                    TABLE_WIDTH_TWIPS / 20,
                    TABLE_WIDTH_TWIPS / 15
                ))?;
                let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
                let boundaries = tables::boundaries(columns, fragment.column_widths());
                for column in 0..columns {
                    out.table_column("col", column, &boundaries, None)?;
                }
                out.push("</colgroup><tbody>")?;
                let grid = SpanGrid::new(rows, fragment.spans())?;
                for (row_index, row) in rows.iter().enumerate() {
                    out.push("<tr>")?;
                    for (column, cell) in row.iter().enumerate() {
                        // WPS still autofits each fragment when widths are present
                        // only on col elements. Repeat the same widths on the cells.
                        let span = grid.span(row_index, column, fragment.spans());
                        if span.is_some_and(|span| (span.row, span.column) != (row_index, column)) {
                            continue;
                        }
                        out.table_column("td", column, &boundaries, span)?;
                        if convert_math && math::has_inline_math(cell) {
                            let segments = math::split_inline_math(cell);
                            serialize_rich_html(&mut out, &segments, true, source)?;
                        } else {
                            out.html(cell, true)?;
                        }
                        out.push("</td>")?;
                    }
                    out.push("</tr>")?;
                }
                out.push("</tbody></table>")?;
            }
        }
    }
    Ok(out.text)
}

fn serialize_rtf(fragments: &[ClipboardFragment], limit: usize) -> Result<String, ClipboardError> {
    let mut out = Output::new(limit);
    out.push("{\\rtf1\\ansi\\uc1 ")?;
    if fragments.iter().any(|fragment| fragment.has_text() && fragment.table_rows().is_some()) {
        out.push("{\\colortbl;\\red0\\green0\\blue0;}")?;
    }
    let (mut emitted, mut previous_table) = (false, false);
    for fragment in fragments.iter().filter(|fragment| fragment.has_text()) {
        let table = fragment.table_rows().is_some();
        // A row already ends its paragraph. Adjacent tables need an intervening non-table
        // paragraph, otherwise rich-text readers can join their rows into one table.
        if emitted && (!previous_table || table) {
            out.push("\\pard\\par\n")?;
        }
        match fragment {
            ClipboardFragment::Text(text) => {
                out.push("\\pard ")?;
                rtf_text(&mut out, text, false)?;
            }
            ClipboardFragment::Rich(segments) => {
                out.push("\\pard ")?;
                serialize_rich_rtf(&mut out, segments, false)?;
            }
            ClipboardFragment::Table(rows)
            | ClipboardFragment::SpannedTable { rows, .. }
            | ClipboardFragment::StructuredTable(ClipboardTable { rows, .. }) => {
                let convert_math = matches!(fragment, ClipboardFragment::StructuredTable(_));
                let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
                if columns == 0 || columns > MAX_RTF_COLUMNS || rows.iter().any(Vec::is_empty) {
                    return Err(ClipboardError::RtfTableShape);
                }
                let grid = SpanGrid::new(rows, fragment.spans())?;
                let boundaries = tables::boundaries(columns, fragment.column_widths());
                for (row_index, row) in rows.iter().enumerate() {
                    // Keep total horizontal padding smaller than even a 63-column cell.
                    out.push(&format!("{{\\trowd\\trgaph36\\trautofit0\\trleft0\\trftsWidth3\\trwWidth{TABLE_WIDTH_TWIPS}{RTF_ROW_BORDERS}"))?;
                    for (column, _) in row.iter().enumerate() {
                        // Boundaries share HTML's source proportions and fixed width.
                        let right = boundaries.get(column.saturating_add(1)).copied().ok_or(ClipboardError::TableSpanShape)?;
                        if let Some(span) = grid.span(row_index, column, fragment.spans()) {
                            if span.column_span > 1 {
                                out.push(if column == span.column { "\\clmgf" } else { "\\clmrg" })?;
                            }
                            if span.row_span > 1 {
                                out.push(if row_index == span.row { "\\clvmgf" } else { "\\clvmrg" })?;
                            }
                        }
                        out.push(RTF_CELL_BORDERS)?;
                        out.push(&format!("\\cellx{right}"))?;
                    }
                    for cell in row {
                        out.push("\\pard\\intbl ")?;
                        if convert_math && math::has_inline_math(cell) {
                            let segments = math::split_inline_math(cell);
                            serialize_rich_rtf(&mut out, &segments, true)?;
                        } else {
                            rtf_text(&mut out, cell, true)?;
                        }
                        out.push("\\cell ")?;
                    }
                    out.push("\\row}\n")?;
                }
            }
        }
        emitted = true;
        previous_table = table;
    }
    out.push("}")?;
    Ok(out.text)
}

/// RTF uses signed UTF-16 code units, including surrogate pairs, with one fallback byte.
fn serialize_rich_rtf(out: &mut Output, segments: &[RichSegment], in_cell: bool) -> Result<(), ClipboardError> {
    for segment in segments {
        match segment {
            RichSegment::Text(text) => rtf_text(out, text, in_cell)?,
            RichSegment::Math { latex, .. } => {
                if let Some(rich) = math::to_rtf_text(latex, in_cell) {
                    out.push(&rich)?;
                } else {
                    rtf_text(out, &math::to_unicode(latex), in_cell)?;
                }
            }
        }
    }
    Ok(())
}

fn rtf_text(out: &mut Output, text: &str, in_cell: bool) -> Result<(), ClipboardError> {
    for ch in text.chars() {
        match ch {
            '\\' | '{' | '}' => {
                out.push("\\")?;
                out.character(ch)?;
            }
            '\n' => out.push(if in_cell { "\\line\n" } else { "\\par\n" })?,
            '\t' => out.push("\\tab ")?,
            ' '..='~' => out.character(ch)?,
            _ => {
                let mut buffer = [0; 2];
                for unit in ch.encode_utf16(&mut buffer) {
                    let signed = i16::from_ne_bytes(unit.to_ne_bytes());
                    out.push(&format!("\\u{signed}?"))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
