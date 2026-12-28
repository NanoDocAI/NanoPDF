//! Office Math Markup Language (OMML) renderer for Microsoft Word and WPS Writer.

use super::mathml::push_xml_escaped;
use super::symbols::{blackboard_char, is_nary_char};
use super::{AccentKind, MathNode, MathStyle, MatrixEnv, SpaceKind};

const OMML_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

pub(super) fn render(node: &MathNode, display: bool) -> String {
    let mut out = String::new();
    if display {
        out.push_str(&format!("<m:oMathPara xmlns:m=\"{OMML_NS}\"><m:oMath>"));
        write_node(node, &mut out, None);
        out.push_str("</m:oMath></m:oMathPara>");
    } else {
        out.push_str(&format!("<m:oMath xmlns:m=\"{OMML_NS}\">"));
        write_node(node, &mut out, None);
        out.push_str("</m:oMath>");
    }
    out
}

fn write_node(node: &MathNode, out: &mut String, style: Option<MathStyle>) {
    match node {
        MathNode::Row(items) => write_row(items, out, style),
        MathNode::Ident(text) => write_run(text, out, style, false),
        MathNode::Number(text) => write_run(text, out, style, false),
        MathNode::Op(text) => write_run(if text == "−" { "-" } else { text.as_str() }, out, style, false),
        MathNode::Text(text) => write_run(text, out, style, true),
        MathNode::Styled { style: inner, body } => write_styled(*inner, body, out),
        MathNode::Frac { num, den, barless } => {
            out.push_str("<m:f>");
            if *barless {
                out.push_str("<m:fPr><m:type m:val=\"noBar\"/></m:fPr>");
            }
            out.push_str("<m:num>");
            write_non_empty(num, out, style);
            out.push_str("</m:num><m:den>");
            write_non_empty(den, out, style);
            out.push_str("</m:den></m:f>");
        }
        MathNode::Sqrt { index, radicand } => {
            out.push_str("<m:rad>");
            if let Some(index) = index {
                out.push_str("<m:deg>");
                write_non_empty(index, out, style);
                out.push_str("</m:deg>");
            } else {
                out.push_str("<m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/>");
            }
            out.push_str("<m:e>");
            write_non_empty(radicand, out, style);
            out.push_str("</m:e></m:rad>");
        }
        MathNode::Script { base, sub, sup } => write_script(base, sub.as_deref(), sup.as_deref(), out, style),
        MathNode::Limits { base, under, over } => write_limits(base, under.as_deref(), over.as_deref(), out, style),
        MathNode::Delim { left, right, body } => {
            out.push_str("<m:d><m:dPr><m:begChr m:val=\"");
            push_xml_escaped(left, out);
            out.push_str("\"/><m:endChr m:val=\"");
            push_xml_escaped(right, out);
            out.push_str("\"/></m:dPr><m:e>");
            write_non_empty(body, out, style);
            out.push_str("</m:e></m:d>");
        }
        MathNode::Accent { kind, body } => write_accent(*kind, body, out, style),
        MathNode::Matrix { env, rows } => write_matrix(*env, rows, out, style),
        MathNode::Space(space) => {
            let text = match space {
                SpaceKind::NegThin => "",
                SpaceKind::Quad => "    ",
                SpaceKind::QQuad => "        ",
                SpaceKind::Thin | SpaceKind::Medium | SpaceKind::Thick => " ",
            };
            if !text.is_empty() {
                write_run(text, out, style, true);
            }
        }
    }
}

fn write_row(items: &[MathNode], out: &mut String, style: Option<MathStyle>) {
    let mut index = 0usize;
    while let Some(item) = items.get(index) {
        if let Some((op, sub, sup, lim_loc)) = as_nary(item) {
            let tail = items.get(index.saturating_add(1)..).unwrap_or(&[]);
            let span = nary_body_len(tail);
            if span > 0
                && let Some(body) = tail.get(..span)
            {
                write_nary(op, sub, sup, lim_loc, body, out, style);
                index = index.saturating_add(1 + span);
                continue;
            }
        }
        write_node(item, out, style);
        index = index.saturating_add(1);
    }
}

fn as_nary(node: &MathNode) -> Option<(&str, Option<&MathNode>, Option<&MathNode>, &'static str)> {
    match node {
        MathNode::Limits { base, under, over } => {
            let MathNode::Op(op) = base.as_ref() else { return None };
            is_nary_char(op).then_some((op.as_str(), under.as_deref(), over.as_deref(), "undOvr"))
        }
        MathNode::Script { base, sub, sup } => {
            let MathNode::Op(op) = base.as_ref() else { return None };
            is_nary_char(op).then_some((op.as_str(), sub.as_deref(), sup.as_deref(), "subSup"))
        }
        _ => None,
    }
}

fn nary_body_len(rest: &[MathNode]) -> usize {
    let mut len = 0usize;
    for node in rest {
        if let MathNode::Op(op) = node
            && (len > 0 || !matches!(op.as_str(), "+" | "−"))
            && matches!(op.as_str(), "=" | "+" | "−" | "<" | ">" | "≤" | "≥" | "≠" | "≈" | "≡" | "→" | "←" | "↔" | "," | ";" | ")" | "]" | "}" | "⟩")
        {
            break;
        }
        len = len.saturating_add(1);
    }
    len
}

fn write_nary(
    op: &str,
    sub: Option<&MathNode>,
    sup: Option<&MathNode>,
    lim_loc: &str,
    body: &[MathNode],
    out: &mut String,
    style: Option<MathStyle>,
) {
    out.push_str("<m:nary><m:naryPr><m:chr m:val=\"");
    push_xml_escaped(op, out);
    out.push_str("\"/><m:limLoc m:val=\"");
    out.push_str(lim_loc);
    out.push_str("\"/>");
    if sub.is_none() {
        out.push_str("<m:subHide m:val=\"1\"/>");
    }
    if sup.is_none() {
        out.push_str("<m:supHide m:val=\"1\"/>");
    }
    out.push_str("</m:naryPr><m:sub>");
    if let Some(sub) = sub {
        write_non_empty(sub, out, style);
    }
    out.push_str("</m:sub><m:sup>");
    if let Some(sup) = sup {
        write_non_empty(sup, out, style);
    }
    out.push_str("</m:sup><m:e>");
    write_row(body, out, style);
    out.push_str("</m:e></m:nary>");
}

fn write_script(base: &MathNode, sub: Option<&MathNode>, sup: Option<&MathNode>, out: &mut String, style: Option<MathStyle>) {
    match (sub, sup) {
        (Some(sub), Some(sup)) => {
            out.push_str("<m:sSubSup><m:e>");
            write_non_empty(base, out, style);
            out.push_str("</m:e><m:sub>");
            write_non_empty(sub, out, style);
            out.push_str("</m:sub><m:sup>");
            write_non_empty(sup, out, style);
            out.push_str("</m:sup></m:sSubSup>");
        }
        (Some(sub), None) => {
            out.push_str("<m:sSub><m:e>");
            write_non_empty(base, out, style);
            out.push_str("</m:e><m:sub>");
            write_non_empty(sub, out, style);
            out.push_str("</m:sub></m:sSub>");
        }
        (None, Some(sup)) => {
            out.push_str("<m:sSup><m:e>");
            write_non_empty(base, out, style);
            out.push_str("</m:e><m:sup>");
            write_non_empty(sup, out, style);
            out.push_str("</m:sup></m:sSup>");
        }
        (None, None) => write_node(base, out, style),
    }
}

fn write_limits(base: &MathNode, under: Option<&MathNode>, over: Option<&MathNode>, out: &mut String, style: Option<MathStyle>) {
    if let Some(over) = over
        && let Some(under) = under
    {
        out.push_str("<m:limUpp><m:e><m:limLow><m:e>");
        write_non_empty(base, out, style);
        out.push_str("</m:e><m:lim>");
        write_non_empty(under, out, style);
        out.push_str("</m:lim></m:limLow></m:e><m:lim>");
        write_non_empty(over, out, style);
        out.push_str("</m:lim></m:limUpp>");
    } else if let Some(under) = under {
        out.push_str("<m:limLow><m:e>");
        write_non_empty(base, out, style);
        out.push_str("</m:e><m:lim>");
        write_non_empty(under, out, style);
        out.push_str("</m:lim></m:limLow>");
    } else if let Some(over) = over {
        out.push_str("<m:limUpp><m:e>");
        write_non_empty(base, out, style);
        out.push_str("</m:e><m:lim>");
        write_non_empty(over, out, style);
        out.push_str("</m:lim></m:limUpp>");
    } else {
        write_node(base, out, style);
    }
}

fn write_styled(style: MathStyle, body: &MathNode, out: &mut String) {
    if style == MathStyle::Blackboard {
        let mut mapped = String::new();
        collect_plain(body, &mut mapped);
        if !mapped.is_empty() {
            let text: String = mapped.chars().map(|ch| blackboard_char(ch).unwrap_or(ch)).collect();
            write_run(&text, out, Some(MathStyle::Roman), false);
            return;
        }
    }
    write_node(body, out, Some(style));
}

fn collect_plain(node: &MathNode, out: &mut String) {
    match node {
        MathNode::Ident(s) | MathNode::Number(s) | MathNode::Text(s) | MathNode::Op(s) => out.push_str(s),
        MathNode::Row(items) => {
            for item in items {
                collect_plain(item, out);
            }
        }
        _ => {}
    }
}

fn write_accent(kind: AccentKind, body: &MathNode, out: &mut String, style: Option<MathStyle>) {
    match kind {
        AccentKind::Overline => {
            out.push_str("<m:bar><m:barPr><m:pos m:val=\"top\"/></m:barPr><m:e>");
            write_non_empty(body, out, style);
            out.push_str("</m:e></m:bar>");
        }
        AccentKind::Underline => {
            out.push_str("<m:bar><m:barPr><m:pos m:val=\"bot\"/></m:barPr><m:e>");
            write_non_empty(body, out, style);
            out.push_str("</m:e></m:bar>");
        }
        _ => {
            let chr = match kind {
                AccentKind::Hat | AccentKind::WideHat => "\u{0302}",
                AccentKind::Bar => "\u{0304}",
                AccentKind::Vec => "\u{20D7}",
                AccentKind::Tilde | AccentKind::WideTilde => "\u{0303}",
                AccentKind::Dot => "\u{0307}",
                AccentKind::Ddot => "\u{0308}",
                AccentKind::Overline | AccentKind::Underline => "\u{0304}",
            };
            out.push_str("<m:acc><m:accPr><m:chr m:val=\"");
            out.push_str(chr);
            out.push_str("\"/></m:accPr><m:e>");
            write_non_empty(body, out, style);
            out.push_str("</m:e></m:acc>");
        }
    }
}

fn write_matrix(env: MatrixEnv, rows: &[Vec<MathNode>], out: &mut String, style: Option<MathStyle>) {
    if env == MatrixEnv::Aligned {
        out.push_str("<m:eqArr>");
        for row in rows {
            out.push_str("<m:e>");
            for cell in row {
                write_node(cell, out, style);
            }
            out.push_str("</m:e>");
        }
        out.push_str("</m:eqArr>");
        return;
    }
    let (left, right) = match env {
        MatrixEnv::Plain | MatrixEnv::Aligned => ("", ""),
        MatrixEnv::Paren => ("(", ")"),
        MatrixEnv::Bracket => ("[", "]"),
        MatrixEnv::Brace => ("{", "}"),
        MatrixEnv::Bar => ("|", "|"),
        MatrixEnv::DoubleBar => ("‖", "‖"),
        MatrixEnv::Cases => ("{", ""),
    };
    let wrapped = !left.is_empty() || !right.is_empty();
    if wrapped {
        out.push_str("<m:d><m:dPr><m:begChr m:val=\"");
        push_xml_escaped(left, out);
        out.push_str("\"/><m:endChr m:val=\"");
        push_xml_escaped(right, out);
        out.push_str("\"/></m:dPr><m:e>");
    }
    out.push_str("<m:m>");
    for row in rows {
        out.push_str("<m:mr>");
        for cell in row {
            out.push_str("<m:e>");
            write_non_empty(cell, out, style);
            out.push_str("</m:e>");
        }
        out.push_str("</m:mr>");
    }
    out.push_str("</m:m>");
    if wrapped {
        out.push_str("</m:e></m:d>");
    }
}

fn write_non_empty(node: &MathNode, out: &mut String, style: Option<MathStyle>) {
    if matches!(node, MathNode::Row(items) if items.is_empty()) {
        write_run(" ", out, style, true);
    } else {
        write_node(node, out, style);
    }
}

fn write_run(text: &str, out: &mut String, style: Option<MathStyle>, normal_text: bool) {
    if text.is_empty() {
        return;
    }
    out.push_str("<m:r>");
    if normal_text {
        out.push_str("<m:rPr><m:nor/></m:rPr>");
    } else if let Some(style) = style {
        let sty = match style {
            MathStyle::Roman => "p",
            MathStyle::Bold => "b",
            MathStyle::Italic => "i",
            MathStyle::Blackboard | MathStyle::Calligraphic | MathStyle::Fraktur | MathStyle::SansSerif | MathStyle::Monospace => "p",
        };
        out.push_str(&format!("<m:rPr><m:sty m:val=\"{sty}\"/></m:rPr>"));
    }
    let preserve = text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace);
    out.push_str(if preserve { "<m:t xml:space=\"preserve\">" } else { "<m:t>" });
    push_xml_escaped(text, out);
    out.push_str("</m:t></m:r>");
}
