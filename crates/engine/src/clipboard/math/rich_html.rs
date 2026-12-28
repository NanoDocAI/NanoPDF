//! Clean standard HTML renderer (`<sub>`, `<sup>`, `<b>`, Unicode math) for LaTeX ASTs.
//!
//! Unlike `<m:oMath>` conditional comments or `<math>` tags—which WPS Writer, WPS Spreadsheets,
//! and Excel can discard when pasting `public.html` / `CF_HTML`—standard HTML markup with
//! `<sub>` / `<sup>` and Unicode math symbols pastes reliably across WPS, Word, Excel, and Notes.

use super::mathml::push_xml_escaped;
use super::symbols::blackboard_char;
use super::{AccentKind, MathNode, MathStyle, MatrixEnv, SpaceKind};

pub(super) fn render(node: &MathNode, in_cell: bool) -> String {
    let mut out = String::new();
    write_node(node, &mut out, in_cell, false);
    out.trim().to_owned()
}

fn write_node(node: &MathNode, out: &mut String, in_cell: bool, compact: bool) {
    match node {
        MathNode::Row(items) => write_row(items, out, in_cell, compact),
        MathNode::Ident(name) | MathNode::Number(name) | MathNode::Text(name) => push_html_escaped(name, out, in_cell),
        MathNode::Op(op) => push_html_escaped(if op == "−" { "-" } else { op.as_str() }, out, in_cell),
        MathNode::Styled { style, body } => write_styled(*style, body, out, in_cell, compact),
        MathNode::Frac { num, den, barless } => write_frac(num, den, *barless, out, in_cell, compact),
        MathNode::Sqrt { index, radicand } => write_sqrt(index.as_deref(), radicand, out, in_cell, compact),
        MathNode::Script { base, sub, sup } => write_script(base, sub.as_deref(), sup.as_deref(), out, in_cell, compact),
        MathNode::Limits { base, under, over } => write_script(base, under.as_deref(), over.as_deref(), out, in_cell, compact),
        MathNode::Delim { left, right, body } => {
            push_html_escaped(left, out, in_cell);
            write_node(body, out, in_cell, compact);
            push_html_escaped(right, out, in_cell);
        }
        MathNode::Accent { kind, body } => write_accent(*kind, body, out, in_cell, compact),
        MathNode::Matrix { env, rows } => write_matrix(*env, rows, out, in_cell, compact),
        MathNode::Space(space) => write_space(*space, out, compact),
    }
}

fn write_row(items: &[MathNode], out: &mut String, in_cell: bool, compact: bool) {
    for (index, item) in items.iter().enumerate() {
        let prev = index.checked_sub(1).and_then(|i| items.get(i));
        let next = items.get(index.saturating_add(1));
        if let MathNode::Op(op) = item {
            let unary = is_unary_context(prev) && matches!(op.as_str(), "−" | "+" | "±" | "∓");
            if unary {
                let sign = if op == "−" { "-" } else { op.as_str() };
                if needs_space_before_unary(out) {
                    out.push(' ');
                }
                push_html_escaped(sign, out, in_cell);
                continue;
            }
            if is_infix_op(op) {
                let sym = if op == "−" { "-" } else { op.as_str() };
                if !compact {
                    trim_trailing_space(out);
                    if (!out.is_empty() && !out.ends_with('>'))
                        || out.ends_with("</sub>")
                        || out.ends_with("</sup>")
                        || out.ends_with("</b>")
                        || out.ends_with("</i>")
                    {
                        out.push(' ');
                    }
                    push_html_escaped(sym, out, in_cell);
                    if next.is_some() {
                        out.push(' ');
                    }
                } else {
                    push_html_escaped(sym, out, in_cell);
                }
                continue;
            }
            if matches!(op.as_str(), "," | ";") && !compact {
                trim_trailing_space(out);
                push_html_escaped(op, out, in_cell);
                if next.is_some() {
                    out.push(' ');
                }
                continue;
            }
            if !compact && matches!(op.as_str(), "(" | "[" | "{" | "⟨") && matches!(prev, Some(MathNode::Frac { .. } | MathNode::Limits { .. })) {
                out.push(' ');
            }
            push_html_escaped(if op == "−" { "-" } else { op.as_str() }, out, in_cell);
            continue;
        }
        if let Some(prev) = prev
            && needs_term_space(prev, item, out, compact)
        {
            out.push(' ');
        }
        write_node(item, out, in_cell, compact);
    }
}

fn is_unary_context(prev: Option<&MathNode>) -> bool {
    match prev {
        None => true,
        Some(MathNode::Op(op)) => is_infix_op(op) || matches!(op.as_str(), "(" | "[" | "{" | "⟨" | "⌈" | "⌊" | "|" | "‖" | "," | ";" | ":"),
        Some(_) => false,
    }
}

fn needs_space_before_unary(out: &str) -> bool {
    !out.is_empty() && !out.ends_with([' ', '\n', '(', '[', '{', '⟨', '⌈', '⌊', '|', '‖', '>'])
}

fn is_infix_op(op: &str) -> bool {
    matches!(
        op,
        "=" | "+"
            | "−"
            | "±"
            | "∓"
            | "×"
            | "÷"
            | "·"
            | "∗"
            | "⋆"
            | "∘"
            | "⊕"
            | "⊖"
            | "⊗"
            | "⊘"
            | "⊙"
            | "∧"
            | "∨"
            | "∩"
            | "∪"
            | "∖"
            | "<"
            | ">"
            | "≤"
            | "≥"
            | "≪"
            | "≫"
            | "≠"
            | "≈"
            | "≡"
            | "≅"
            | "≃"
            | "∼"
            | "∝"
            | "⊂"
            | "⊆"
            | "⊃"
            | "⊇"
            | "∈"
            | "∉"
            | "∋"
            | "⊥"
            | "∥"
            | "∣"
            | "∤"
            | "⊢"
            | "⊨"
            | "≺"
            | "≻"
            | "⪯"
            | "⪰"
            | "→"
            | "←"
            | "↔"
            | "⇒"
            | "⇐"
            | "⇔"
            | "⟹"
            | "⟺"
            | "↦"
            | "⟶"
            | "⟵"
    )
}

fn needs_term_space(prev: &MathNode, next: &MathNode, out: &str, compact: bool) -> bool {
    if compact || out.is_empty() || out.ends_with([' ', '\n', '(', '[', '{', '⟨', '⌈', '⌊', '|', '‖', '/', '-']) {
        return false;
    }
    if matches!(next, MathNode::Text(t) if t.starts_with(' ')) || is_closing_delim_base(next) {
        return false;
    }
    match (prev, next) {
        (MathNode::Limits { .. }, _) => true,
        (MathNode::Op(op), _) if matches!(op.as_str(), ")" | "]" | "}" | "⟩") => !matches!(next, MathNode::Op(_)),
        (MathNode::Text(_), MathNode::Delim { .. }) => false,
        (MathNode::Text(_), _) | (_, MathNode::Text(_)) => true,
        (MathNode::Frac { .. }, _) | (_, MathNode::Frac { .. }) => true,
        (MathNode::Delim { .. }, MathNode::Delim { .. }) => true,
        (MathNode::Script { .. }, MathNode::Script { .. } | MathNode::Ident(_) | MathNode::Delim { .. }) => true,
        _ => false,
    }
}

fn is_closing_delim_base(node: &MathNode) -> bool {
    match node {
        MathNode::Op(op) => matches!(op.as_str(), ")" | "]" | "}" | "⟩" | "⌉" | "⌋"),
        MathNode::Script { base, .. } => is_closing_delim_base(base),
        _ => false,
    }
}

fn write_styled(style: MathStyle, body: &MathNode, out: &mut String, in_cell: bool, compact: bool) {
    match style {
        MathStyle::Bold => {
            out.push_str("<b>");
            write_node(body, out, in_cell, compact);
            out.push_str("</b>");
        }
        MathStyle::Italic => {
            out.push_str("<i>");
            write_node(body, out, in_cell, compact);
            out.push_str("</i>");
        }
        MathStyle::Blackboard => {
            let mut buf = String::new();
            super::unicode::write_plain_node(body, &mut buf, compact);
            for ch in buf.chars() {
                let mapped = blackboard_char(ch).unwrap_or(ch);
                let mut utf8 = [0u8; 4];
                push_html_escaped(mapped.encode_utf8(&mut utf8), out, in_cell);
            }
        }
        _ => write_node(body, out, in_cell, compact),
    }
}

fn write_frac(num: &MathNode, den: &MathNode, barless: bool, out: &mut String, in_cell: bool, compact: bool) {
    if barless {
        out.push_str("binom(");
        write_node(num, out, in_cell, compact);
        out.push_str(", ");
        write_node(den, out, in_cell, compact);
        out.push(')');
        return;
    }
    let mut num_plain = String::new();
    let mut den_plain = String::new();
    super::unicode::write_plain_node(num, &mut num_plain, compact);
    super::unicode::write_plain_node(den, &mut den_plain, compact);
    if needs_parens(num, &num_plain) {
        out.push('(');
        write_node(num, out, in_cell, compact);
        out.push(')');
    } else {
        write_node(num, out, in_cell, compact);
    }
    out.push('/');
    if needs_parens(den, &den_plain) {
        out.push('(');
        write_node(den, out, in_cell, compact);
        out.push(')');
    } else {
        write_node(den, out, in_cell, compact);
    }
}

fn needs_parens(node: &MathNode, rendered: &str) -> bool {
    if matches!(node, MathNode::Frac { .. }) {
        return true;
    }
    let s = rendered.trim();
    if s.starts_with('(') && s.ends_with(')') {
        return false;
    }
    s.contains(' ') || s.contains('+') || s.trim_start_matches('-').contains('-')
}

fn write_sqrt(index: Option<&MathNode>, radicand: &MathNode, out: &mut String, in_cell: bool, compact: bool) {
    let mut plain = String::new();
    super::unicode::write_plain_node(radicand, &mut plain, compact);
    let trimmed = plain.trim();
    if let Some(index) = index {
        let mut idx = String::new();
        super::unicode::write_plain_node(index, &mut idx, true);
        match idx.trim() {
            "3" => out.push('∛'),
            "4" => out.push('∜'),
            _ => {
                out.push_str("<sup>");
                write_node(index, out, in_cell, true);
                out.push_str("</sup>√");
            }
        }
    } else {
        out.push('√');
    }
    if trimmed.chars().count() == 1 && trimmed.chars().all(char::is_alphanumeric) {
        write_node(radicand, out, in_cell, compact);
    } else {
        out.push('(');
        write_node(radicand, out, in_cell, compact);
        out.push(')');
    }
}

fn write_script(base: &MathNode, sub: Option<&MathNode>, sup: Option<&MathNode>, out: &mut String, in_cell: bool, compact: bool) {
    write_node(base, out, in_cell, compact);
    if let Some(sub) = sub {
        let mut inner = String::new();
        write_node(sub, &mut inner, in_cell, true);
        if !inner.trim().is_empty() {
            out.push_str("<sub>");
            out.push_str(inner.trim());
            out.push_str("</sub>");
        }
    }
    if let Some(sup) = sup {
        let mut inner = String::new();
        write_node(sup, &mut inner, in_cell, true);
        let trimmed = inner.trim();
        if !trimmed.is_empty() {
            if trimmed.chars().all(|ch| matches!(ch, '′' | '″' | '‴')) {
                out.push_str(trimmed);
            } else {
                out.push_str("<sup>");
                out.push_str(trimmed);
                out.push_str("</sup>");
            }
        }
    }
}

fn write_accent(kind: AccentKind, body: &MathNode, out: &mut String, in_cell: bool, compact: bool) {
    let mut plain = String::new();
    super::unicode::write_plain_node(body, &mut plain, compact);
    if plain.trim().chars().count() == 1 {
        write_node(body, out, in_cell, compact);
        match kind {
            AccentKind::Hat | AccentKind::WideHat => out.push('\u{0302}'),
            AccentKind::Bar | AccentKind::Overline => out.push('\u{0304}'),
            AccentKind::Underline => out.push('\u{0332}'),
            AccentKind::Vec => out.push('\u{20D7}'),
            AccentKind::Tilde | AccentKind::WideTilde => out.push('\u{0303}'),
            AccentKind::Dot => out.push('\u{0307}'),
            AccentKind::Ddot => out.push('\u{0308}'),
        }
        return;
    }
    let label = match kind {
        AccentKind::Hat | AccentKind::WideHat => "hat",
        AccentKind::Bar | AccentKind::Overline => "bar",
        AccentKind::Underline => "underline",
        AccentKind::Vec => "vec",
        AccentKind::Tilde | AccentKind::WideTilde => "tilde",
        AccentKind::Dot => "dot",
        AccentKind::Ddot => "ddot",
    };
    out.push_str(label);
    out.push('(');
    write_node(body, out, in_cell, compact);
    out.push(')');
}

fn write_matrix(env: MatrixEnv, rows: &[Vec<MathNode>], out: &mut String, in_cell: bool, compact: bool) {
    let br = if in_cell { "<br style=\"mso-data-placement:same-cell\">" } else { "<br>" };
    if env == MatrixEnv::Aligned {
        let mut emitted = false;
        for row in rows {
            let mut row_html = String::new();
            for (col_idx, cell) in row.iter().enumerate() {
                let mut cell_html = String::new();
                write_node(cell, &mut cell_html, in_cell, compact);
                let cell_trimmed = cell_html.trim();
                if cell_trimmed.is_empty() {
                    continue;
                }
                if col_idx > 0 && !row_html.is_empty() {
                    row_html.push(' ');
                }
                row_html.push_str(cell_trimmed);
            }
            if row_html.is_empty() {
                continue;
            }
            if emitted {
                out.push_str(br);
            }
            out.push_str(&row_html);
            emitted = true;
        }
        return;
    }
    let (left, right) = match env {
        MatrixEnv::Plain | MatrixEnv::Aligned => ("", ""),
        MatrixEnv::Paren => ("(", ")"),
        MatrixEnv::Bracket => ("[", "]"),
        MatrixEnv::Brace | MatrixEnv::Cases => ("{", "}"),
        MatrixEnv::Bar => ("|", "|"),
        MatrixEnv::DoubleBar => ("‖", "‖"),
    };
    let rendered_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    let mut s = String::new();
                    write_node(cell, &mut s, in_cell, compact);
                    s.trim().to_owned()
                })
                .collect()
        })
        .collect();
    if compact || rendered_rows.len() <= 1 {
        push_html_escaped(left, out, in_cell);
        for (r, row) in rendered_rows.iter().enumerate() {
            if r > 0 {
                out.push_str("; ");
            }
            out.push_str(&row.join(", "));
        }
        push_html_escaped(right, out, in_cell);
        return;
    }
    for (r, row) in rendered_rows.iter().enumerate() {
        if r > 0 {
            out.push_str(br);
        }
        push_html_escaped(left, out, in_cell);
        out.push(' ');
        out.push_str(&row.join("  "));
        if env != MatrixEnv::Cases {
            out.push(' ');
            push_html_escaped(right, out, in_cell);
        }
    }
}

fn write_space(space: SpaceKind, out: &mut String, compact: bool) {
    if compact || space == SpaceKind::NegThin {
        return;
    }
    if !out.is_empty() && !out.ends_with([' ', '\n']) {
        out.push(' ');
    }
}

fn push_html_escaped(text: &str, out: &mut String, in_cell: bool) {
    for ch in text.chars() {
        if ch == '\n' {
            out.push_str(if in_cell { "<br style=\"mso-data-placement:same-cell\">" } else { "<br>" });
        } else {
            let mut utf8 = [0u8; 4];
            push_xml_escaped(ch.encode_utf8(&mut utf8), out);
        }
    }
}

fn trim_trailing_space(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
}
