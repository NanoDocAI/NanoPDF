//! Bounded LaTeX math parsing and conversion into readable Unicode, MathML, and OMML.
//!
//! NanoDoc returns recognized formulas (and inline math inside prose/tables) as LaTeX
//! source. This module converts each bounded expression from one shared AST into:
//! - readable Unicode mathematical text (`plain_text` / `tsv`);
//! - Word/WPS-compatible Office MathML (`<m:oMath>` / `<m:oMathPara>`) and standard
//!   MathML (`<math>`) embedded via Office conditional comments in clipboard HTML.

mod mathml;
#[cfg_attr(not(test), allow(dead_code))]
mod omml;
mod parser;
mod rich_html;
mod rtf;
mod symbols;
mod unicode;

/// Maximum LaTeX input length accepted for conversion; larger inputs fall back safely.
const MAX_LATEX_BYTES: usize = 256 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 16_384;

/// A logical text or math segment within a paragraph, formula block, or table cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RichSegment {
    Text(String),
    Math { latex: String, display: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MathStyle {
    Roman,
    Bold,
    Italic,
    Blackboard,
    Calligraphic,
    Fraktur,
    SansSerif,
    Monospace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccentKind {
    Hat,
    WideHat,
    Bar,
    Overline,
    Underline,
    Vec,
    Tilde,
    WideTilde,
    Dot,
    Ddot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatrixEnv {
    Plain,
    Paren,
    Bracket,
    Brace,
    Bar,
    DoubleBar,
    Cases,
    Aligned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceKind {
    Thin,
    Medium,
    Thick,
    Quad,
    QQuad,
    NegThin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MathNode {
    Row(Vec<MathNode>),
    Ident(String),
    Number(String),
    Op(String),
    Text(String),
    Styled { style: MathStyle, body: Box<MathNode> },
    Frac { num: Box<MathNode>, den: Box<MathNode>, barless: bool },
    Sqrt { index: Option<Box<MathNode>>, radicand: Box<MathNode> },
    Script { base: Box<MathNode>, sub: Option<Box<MathNode>>, sup: Option<Box<MathNode>> },
    Limits { base: Box<MathNode>, under: Option<Box<MathNode>>, over: Option<Box<MathNode>> },
    Delim { left: String, right: String, body: Box<MathNode> },
    Accent { kind: AccentKind, body: Box<MathNode> },
    Matrix { env: MatrixEnv, rows: Vec<Vec<MathNode>> },
    Space(SpaceKind),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MathError {
    TooLarge,
    DepthLimit,
    NodeLimit,
    Empty,
}

/// Whether a NanoDoc block `type` denotes a standalone formula/equation block.
pub(crate) fn is_formula_kind(kind: &str) -> bool {
    matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "formula" | "equation" | "display_formula" | "inline_formula" | "interline_equation" | "isolated_formula"
    )
}

/// Normalize a standalone formula/equation block into rich segments.
///
/// Unwraps outer LaTeX math delimiters or equation environments and keeps any trailing
/// equation label (e.g. `(1)`) outside the math expression as plain text.
pub(crate) fn normalize_formula_block(raw: &str) -> Vec<RichSegment> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Some((inner, trailing)) = strip_outer_formula_wrapper(trimmed) {
        let mut segments = Vec::new();
        if !inner.trim().is_empty() {
            segments.push(RichSegment::Math { latex: inner.trim().to_owned(), display: true });
        }
        let trailing = trailing.trim();
        if !trailing.is_empty() {
            segments.push(RichSegment::Text(format!(" {trailing}")));
        }
        if !segments.is_empty() {
            return segments;
        }
    }
    let segments = split_inline_math(trimmed);
    if segments.iter().any(|segment| matches!(segment, RichSegment::Math { .. })) {
        return segments;
    }
    vec![RichSegment::Math { latex: trimmed.to_owned(), display: true }]
}

/// Whether text contains at least one delimited inline or display LaTeX formula.
pub(crate) fn has_inline_math(text: &str) -> bool {
    split_inline_math(text).iter().any(|segment| matches!(segment, RichSegment::Math { .. }))
}

/// Split prose or table-cell text into plain text and delimited LaTeX math segments.
///
/// Recognizes `$$...$$`, `\[...\]`, `\(...\)`, and `$...$` while avoiding currency
/// pairs such as `$100 and $200`.
pub(crate) fn split_inline_math(text: &str) -> Vec<RichSegment> {
    let mut out = Vec::new();
    let mut text_start = 0usize;
    let mut index = 0usize;
    while index < text.len() {
        let Some(rest) = text.get(index..) else { break };
        let matched = if rest.starts_with("\\$") {
            index = index.saturating_add(2);
            continue;
        } else if rest.starts_with("$$") {
            find_delimited(text, index.saturating_add(2), "$$", false).map(|(end, next)| (index.saturating_add(2), end, next, true))
        } else if rest.starts_with("\\[") {
            find_delimited(text, index.saturating_add(2), "\\]", false).map(|(end, next)| (index.saturating_add(2), end, next, true))
        } else if rest.starts_with("\\(") {
            find_delimited(text, index.saturating_add(2), "\\)", false).map(|(end, next)| (index.saturating_add(2), end, next, false))
        } else if rest.starts_with('$') {
            find_inline_dollar(text, index).map(|(end, next)| (index.saturating_add(1), end, next, false))
        } else {
            None
        };
        if let Some((body_start, body_end, next_index, display)) = matched {
            if let Some(before) = text.get(text_start..index)
                && !before.is_empty()
            {
                push_text(&mut out, before);
            }
            if let Some(body) = text.get(body_start..body_end) {
                out.push(RichSegment::Math { latex: body.trim().to_owned(), display });
            }
            text_start = next_index;
            index = next_index;
            continue;
        }
        let step = rest.chars().next().map_or(1, char::len_utf8);
        index = index.saturating_add(step);
    }
    if let Some(tail) = text.get(text_start..)
        && !tail.is_empty()
    {
        push_text(&mut out, tail);
    }
    out
}

fn push_text(out: &mut Vec<RichSegment>, chunk: &str) {
    if let Some(RichSegment::Text(existing)) = out.last_mut() {
        existing.push_str(chunk);
    } else {
        out.push(RichSegment::Text(chunk.to_owned()));
    }
}

fn find_delimited(text: &str, start: usize, close: &str, stop_on_blank_line: bool) -> Option<(usize, usize)> {
    let mut index = start;
    while index < text.len() {
        let rest = text.get(index..)?;
        if stop_on_blank_line && rest.starts_with("\n\n") {
            return None;
        }
        if rest.starts_with('\\') && close == "$" {
            let escaped = rest.get(1..)?.chars().next()?;
            index = index.saturating_add(1 + escaped.len_utf8());
            continue;
        }
        if rest.starts_with(close) {
            let body = text.get(start..index)?;
            if body.trim().is_empty() {
                return None;
            }
            return Some((index, index.saturating_add(close.len())));
        }
        let step = rest.chars().next()?.len_utf8();
        index = index.saturating_add(step);
    }
    None
}

fn find_inline_dollar(text: &str, open_index: usize) -> Option<(usize, usize)> {
    let start = open_index.saturating_add(1);
    let after_open = text.get(start..)?.chars().next()?;
    if after_open.is_whitespace() || after_open == '$' {
        return None;
    }
    let (end, next) = find_delimited(text, start, "$", true)?;
    let before_close = text.get(start..end)?.chars().next_back()?;
    if before_close.is_whitespace() {
        return None;
    }
    if text.get(next..)?.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let body = text.get(start..end)?;
    if !looks_like_inline_math(body) {
        return None;
    }
    Some((end, next))
}

/// Reject currency ranges like `$100 to $200` while accepting `$1$`, `$x$`, `$\alpha$`, `$S^z$`.
fn looks_like_inline_math(body: &str) -> bool {
    if body.contains(['\\', '^', '_', '{', '}', '=', '<', '>', '+', '-', '*', '/', '|']) {
        return true;
    }
    let mut chars = body.chars();
    let Some(first) = chars.next() else { return false };
    if first.is_ascii_digit() && body.chars().any(char::is_whitespace) {
        return false;
    }
    !body.contains('\n')
}

fn strip_outer_formula_wrapper(text: &str) -> Option<(&str, &str)> {
    for (open, close) in [("$$", "$$"), ("\\[", "\\]"), ("\\(", "\\)"), ("$", "$")] {
        if let Some(after) = text.strip_prefix(open)
            && let Some(end) = after.rfind(close)
        {
            let inner = after.get(..end)?;
            let trailing = after.get(end.saturating_add(close.len())..)?;
            if trailing.is_empty() || trailing.trim_start().starts_with(['(', '[']) {
                return Some((inner, trailing));
            }
        }
    }
    None
}

/// Convert a LaTeX math string into readable Unicode mathematical text.
pub(crate) fn to_unicode(latex: &str) -> String {
    match parser::parse(latex) {
        Ok(ast) => {
            let rendered = unicode::render(&ast);
            if rendered.trim().is_empty() { latex.to_owned() } else { rendered }
        }
        Err(_) => latex.to_owned(),
    }
}

/// Render a LaTeX math string as clipboard HTML (OMML conditional + MathML) or pure MathML.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn to_html_equation(latex: &str, display: bool, source_only: bool) -> Option<String> {
    let ast = parser::parse(latex).ok()?;
    let mml = mathml::render(&ast, display);
    if source_only {
        return Some(mml);
    }
    let oxml = omml::render(&ast, display);
    Some(format!("<!--[if gte msEquation 12]>{oxml}<![endif]--><!--[if !msEquation]><!-->{mml}<!--<![endif]-->"))
}

/// Render a LaTeX math string into standard HTML (`<sub>`, `<sup>`, `<b>`, Unicode math)
/// compatible with WPS Writer, WPS Spreadsheets, Excel, Word, and Notes.
pub(crate) fn to_rich_html(latex: &str, in_cell: bool) -> Option<String> {
    let ast = parser::parse(latex).ok()?;
    let rendered = rich_html::render(&ast, in_cell);
    (!rendered.is_empty()).then_some(rendered)
}

/// Render a LaTeX math string into standard RTF (`{\sub}`, `{\super}`, `{\b}`, Unicode `\uN?`).
pub(crate) fn to_rtf_text(latex: &str, in_cell: bool) -> Option<String> {
    let ast = parser::parse(latex).ok()?;
    let rendered = rtf::render(&ast, in_cell);
    (!rendered.is_empty()).then_some(rendered)
}

/// Render rich segments as readable plain text.
pub(crate) fn segments_to_plain_text(segments: &[RichSegment]) -> String {
    let mut out = String::new();
    for segment in segments {
        match segment {
            RichSegment::Text(text) => out.push_str(text),
            RichSegment::Math { latex, .. } => out.push_str(&to_unicode(latex)),
        }
    }
    out
}

#[cfg(test)]
mod tests;
