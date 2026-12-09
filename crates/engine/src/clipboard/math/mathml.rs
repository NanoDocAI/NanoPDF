//! Presentation MathML renderer for LaTeX ASTs.

use super::symbols::blackboard_char;
use super::{AccentKind, MathNode, MathStyle, MatrixEnv, SpaceKind};

pub(super) fn render(node: &MathNode, display: bool) -> String {
    let mut out = String::from("<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"");
    out.push_str(if display { "block" } else { "inline" });
    out.push_str("\">");
    write_node(node, &mut out);
    out.push_str("</math>");
    out
}

fn write_node(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(items) => write_row(items, out),
        MathNode::Ident(text) => write_tag("mi", None, text, out),
        MathNode::Number(text) => write_tag("mn", None, text, out),
        MathNode::Op(text) => write_tag("mo", None, text, out),
        MathNode::Text(text) => write_tag("mtext", None, text, out),
        MathNode::Styled { style, body } => write_styled(*style, body, out),
        MathNode::Frac { num, den, barless } => {
            out.push_str(if *barless { "<mfrac linethickness=\"0\">" } else { "<mfrac>" });
            write_wrapped(num, out);
            write_wrapped(den, out);
            out.push_str("</mfrac>");
        }
        MathNode::Sqrt { index, radicand } => {
            if let Some(index) = index {
                out.push_str("<mroot>");
                write_wrapped(radicand, out);
                write_wrapped(index, out);
                out.push_str("</mroot>");
            } else {
                out.push_str("<msqrt>");
                write_row_contents(radicand, out);
                out.push_str("</msqrt>");
            }
        }
        MathNode::Script { base, sub, sup } => write_scripts("msub", "msup", "msubsup", base, sub.as_deref(), sup.as_deref(), out),
        MathNode::Limits { base, under, over } => write_scripts("munder", "mover", "munderover", base, under.as_deref(), over.as_deref(), out),
        MathNode::Delim { left, right, body } => {
            out.push_str("<mrow>");
            if !left.is_empty() {
                write_tag("mo", Some("stretchy=\"true\""), left, out);
            }
            write_row_contents(body, out);
            if !right.is_empty() {
                write_tag("mo", Some("stretchy=\"true\""), right, out);
            }
            out.push_str("</mrow>");
        }
        MathNode::Accent { kind, body } => write_accent(*kind, body, out),
        MathNode::Matrix { env, rows } => write_matrix(*env, rows, out),
        MathNode::Space(space) => {
            let width = match space {
                SpaceKind::Thin => "0.167em",
                SpaceKind::Medium => "0.222em",
                SpaceKind::Thick => "0.278em",
                SpaceKind::Quad => "1em",
                SpaceKind::QQuad => "2em",
                SpaceKind::NegThin => "-0.167em",
            };
            out.push_str(&format!("<mspace width=\"{width}\"/>"));
        }
    }
}

fn write_row(items: &[MathNode], out: &mut String) {
    if items.len() == 1
        && let Some(only) = items.first()
    {
        write_node(only, out);
        return;
    }
    out.push_str("<mrow>");
    for item in items {
        write_node(item, out);
    }
    out.push_str("</mrow>");
}

fn write_row_contents(node: &MathNode, out: &mut String) {
    if let MathNode::Row(items) = node {
        for item in items {
            write_node(item, out);
        }
    } else {
        write_node(node, out);
    }
}

fn write_wrapped(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Row(items) if items.is_empty() => out.push_str("<mrow/>"),
        MathNode::Row(_) => write_node(node, out),
        _ => write_node(node, out),
    }
}

fn write_scripts(sub_tag: &str, sup_tag: &str, both_tag: &str, base: &MathNode, sub: Option<&MathNode>, sup: Option<&MathNode>, out: &mut String) {
    match (sub, sup) {
        (Some(sub), Some(sup)) => {
            out.push('<');
            out.push_str(both_tag);
            out.push('>');
            write_wrapped(base, out);
            write_wrapped(sub, out);
            write_wrapped(sup, out);
            out.push_str("</");
            out.push_str(both_tag);
            out.push('>');
        }
        (Some(sub), None) => {
            out.push('<');
            out.push_str(sub_tag);
            out.push('>');
            write_wrapped(base, out);
            write_wrapped(sub, out);
            out.push_str("</");
            out.push_str(sub_tag);
            out.push('>');
        }
        (None, Some(sup)) => {
            out.push('<');
            out.push_str(sup_tag);
            out.push('>');
            write_wrapped(base, out);
            write_wrapped(sup, out);
            out.push_str("</");
            out.push_str(sup_tag);
            out.push('>');
        }
        (None, None) => write_node(base, out),
    }
}

fn write_styled(style: MathStyle, body: &MathNode, out: &mut String) {
    if style == MathStyle::Blackboard
        && let Some(text) = single_ident_text(body)
    {
        let mapped: String = text.chars().map(|ch| blackboard_char(ch).unwrap_or(ch)).collect();
        write_tag("mi", Some("mathvariant=\"double-struck\""), &mapped, out);
        return;
    }
    let variant = match style {
        MathStyle::Roman => "normal",
        MathStyle::Bold => "bold",
        MathStyle::Italic => "italic",
        MathStyle::Blackboard => "double-struck",
        MathStyle::Calligraphic => "script",
        MathStyle::Fraktur => "fraktur",
        MathStyle::SansSerif => "sans-serif",
        MathStyle::Monospace => "monospace",
    };
    if let Some(text) = single_ident_text(body) {
        write_tag("mi", Some(&format!("mathvariant=\"{variant}\"")), text, out);
        return;
    }
    out.push_str(&format!("<mstyle mathvariant=\"{variant}\">"));
    write_row_contents(body, out);
    out.push_str("</mstyle>");
}

fn single_ident_text(node: &MathNode) -> Option<&str> {
    match node {
        MathNode::Ident(text) => Some(text.as_str()),
        MathNode::Row(items) if items.len() == 1 => items.first().and_then(|item| single_ident_text(item)),
        _ => None,
    }
}

fn write_accent(kind: AccentKind, body: &MathNode, out: &mut String) {
    let (tag, mark) = match kind {
        AccentKind::Hat | AccentKind::WideHat => ("mover", "^"),
        AccentKind::Bar | AccentKind::Overline => ("mover", "¯"),
        AccentKind::Underline => ("munder", "_"),
        AccentKind::Vec => ("mover", "→"),
        AccentKind::Tilde | AccentKind::WideTilde => ("mover", "~"),
        AccentKind::Dot => ("mover", "˙"),
        AccentKind::Ddot => ("mover", "¨"),
    };
    out.push('<');
    out.push_str(tag);
    out.push_str(" accent=\"true\">");
    write_wrapped(body, out);
    write_tag("mo", None, mark, out);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn write_matrix(env: MatrixEnv, rows: &[Vec<MathNode>], out: &mut String) {
    let (left, right) = match env {
        MatrixEnv::Plain | MatrixEnv::Aligned => ("", ""),
        MatrixEnv::Paren => ("(", ")"),
        MatrixEnv::Bracket => ("[", "]"),
        MatrixEnv::Brace => ("{", "}"),
        MatrixEnv::Bar => ("|", "|"),
        MatrixEnv::DoubleBar => ("‖", "‖"),
        MatrixEnv::Cases => ("{", ""),
    };
    if !left.is_empty() || !right.is_empty() {
        out.push_str("<mrow>");
        if !left.is_empty() {
            write_tag("mo", Some("stretchy=\"true\""), left, out);
        }
    }
    let align = if env == MatrixEnv::Cases { " columnalign=\"left\"" } else { "" };
    out.push_str(&format!("<mtable{align}>"));
    for row in rows {
        out.push_str("<mtr>");
        for cell in row {
            out.push_str("<mtd>");
            write_row_contents(cell, out);
            out.push_str("</mtd>");
        }
        out.push_str("</mtr>");
    }
    out.push_str("</mtable>");
    if !left.is_empty() || !right.is_empty() {
        if !right.is_empty() {
            write_tag("mo", Some("stretchy=\"true\""), right, out);
        }
        out.push_str("</mrow>");
    }
}

fn write_tag(tag: &str, attrs: Option<&str>, content: &str, out: &mut String) {
    out.push('<');
    out.push_str(tag);
    if let Some(attrs) = attrs {
        out.push(' ');
        out.push_str(attrs);
    }
    out.push('>');
    push_xml_escaped(content, out);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

pub(super) fn push_xml_escaped(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
}
