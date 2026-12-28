//! Readable Unicode mathematical plain-text renderer for LaTeX ASTs.

use super::symbols::{blackboard_char, unicode_subscript, unicode_superscript};
use super::{AccentKind, MathNode, MathStyle, MatrixEnv, SpaceKind};

pub(super) fn render(node: &MathNode) -> String {
    let mut out = String::new();
    write_node(node, &mut out, false);
    out.trim().to_owned()
}

pub(super) fn write_plain_node(node: &MathNode, out: &mut String, compact: bool) {
    write_node(node, out, compact);
}

fn write_node(node: &MathNode, out: &mut String, compact: bool) {
    match node {
        MathNode::Row(items) => write_row(items, out, compact),
        MathNode::Ident(name) | MathNode::Number(name) | MathNode::Text(name) => out.push_str(name),
        MathNode::Op(op) => out.push_str(op),
        MathNode::Styled { style, body } => write_styled(*style, body, out, compact),
        MathNode::Frac { num, den, barless } => write_frac(num, den, *barless, out, compact),
        MathNode::Sqrt { index, radicand } => write_sqrt(index.as_deref(), radicand, out, compact),
        MathNode::Script { base, sub, sup } => write_script(base, sub.as_deref(), sup.as_deref(), out, compact),
        MathNode::Limits { base, under, over } => write_script(base, under.as_deref(), over.as_deref(), out, compact),
        MathNode::Delim { left, right, body } => {
            out.push_str(left);
            write_node(body, out, compact);
            out.push_str(right);
        }
        MathNode::Accent { kind, body } => write_accent(*kind, body, out, compact),
        MathNode::Matrix { env, rows } => write_matrix(*env, rows, out, compact),
        MathNode::Space(space) => write_space(*space, out, compact),
    }
}

fn write_row(items: &[MathNode], out: &mut String, compact: bool) {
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
                out.push_str(sign);
                continue;
            }
            if is_infix_op(op) {
                if !compact {
                    trim_trailing_space(out);
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push(' ');
                    }
                    out.push_str(if op == "−" { "-" } else { op.as_str() });
                    if next.is_some() {
                        out.push(' ');
                    }
                } else {
                    out.push_str(if op == "−" { "-" } else { op.as_str() });
                }
                continue;
            }
            if matches!(op.as_str(), "," | ";") && !compact {
                trim_trailing_space(out);
                out.push_str(op);
                if next.is_some() {
                    out.push(' ');
                }
                continue;
            }
            if !compact && matches!(op.as_str(), "(" | "[" | "{" | "⟨") && matches!(prev, Some(MathNode::Frac { .. } | MathNode::Limits { .. })) {
                out.push(' ');
            }
            out.push_str(if op == "−" { "-" } else { op.as_str() });
            continue;
        }
        if let Some(prev) = prev
            && needs_term_space(prev, item, out, compact)
        {
            out.push(' ');
        }
        write_node(item, out, compact);
    }
}

fn is_unary_context(prev: Option<&MathNode>) -> bool {
    match prev {
        None => true,
        Some(MathNode::Op(op)) => is_infix_op(op) || matches!(op.as_str(), "(" | "[" | "{" | "⟨" | "⌈" | "⌊" | "|" | "‖" | "," | ";" | ":"),
        Some(MathNode::Space(_)) => false,
        Some(_) => false,
    }
}

fn needs_space_before_unary(out: &str) -> bool {
    !out.is_empty() && !out.ends_with([' ', '\n', '(', '[', '{', '⟨', '⌈', '⌊', '|', '‖'])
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

fn write_styled(style: MathStyle, body: &MathNode, out: &mut String, compact: bool) {
    if style == MathStyle::Blackboard {
        let mut buf = String::new();
        write_node(body, &mut buf, compact);
        for ch in buf.chars() {
            out.push(blackboard_char(ch).unwrap_or(ch));
        }
        return;
    }
    write_node(body, out, compact);
}

fn write_frac(num: &MathNode, den: &MathNode, barless: bool, out: &mut String, compact: bool) {
    let mut num_str = String::new();
    let mut den_str = String::new();
    write_node(num, &mut num_str, compact);
    write_node(den, &mut den_str, compact);
    if barless {
        out.push_str("binom(");
        out.push_str(num_str.trim());
        out.push_str(", ");
        out.push_str(den_str.trim());
        out.push(')');
        return;
    }
    if needs_parens(num, &num_str) {
        out.push('(');
        out.push_str(num_str.trim());
        out.push(')');
    } else {
        out.push_str(num_str.trim());
    }
    out.push('/');
    if needs_parens(den, &den_str) {
        out.push('(');
        out.push_str(den_str.trim());
        out.push(')');
    } else {
        out.push_str(den_str.trim());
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

fn write_sqrt(index: Option<&MathNode>, radicand: &MathNode, out: &mut String, compact: bool) {
    let mut body = String::new();
    write_node(radicand, &mut body, compact);
    let body_trimmed = body.trim();
    if let Some(index) = index {
        let mut idx = String::new();
        write_node(index, &mut idx, true);
        match idx.trim() {
            "3" => out.push('∛'),
            "4" => out.push('∜'),
            other => {
                if let Some(sup) = to_unicode_script(other, true) {
                    out.push_str(&sup);
                    out.push('√');
                } else {
                    out.push_str("root(");
                    out.push_str(other);
                    out.push_str(", ");
                    out.push_str(body_trimmed);
                    out.push(')');
                    return;
                }
            }
        }
    } else {
        out.push('√');
    }
    if body_trimmed.chars().count() == 1 && body_trimmed.chars().all(char::is_alphanumeric) {
        out.push_str(body_trimmed);
    } else {
        out.push('(');
        out.push_str(body_trimmed);
        out.push(')');
    }
}

fn write_script(base: &MathNode, sub: Option<&MathNode>, sup: Option<&MathNode>, out: &mut String, compact: bool) {
    write_node(base, out, compact);
    if let Some(sub) = sub {
        let mut rendered = String::new();
        write_node(sub, &mut rendered, true);
        let text = rendered.trim();
        if !text.is_empty() {
            if let Some(uni) = to_unicode_script(text, false) {
                out.push_str(&uni);
            } else if is_simple_token(sub, text) {
                out.push('_');
                out.push_str(text);
            } else {
                out.push_str("_{");
                out.push_str(text);
                out.push('}');
            }
        }
    }
    if let Some(sup) = sup {
        let mut rendered = String::new();
        write_node(sup, &mut rendered, true);
        let text = rendered.trim();
        if !text.is_empty() {
            if text.chars().all(|ch| matches!(ch, '′' | '″' | '‴')) {
                out.push_str(text);
            } else if let Some(uni) = to_unicode_script(text, true) {
                out.push_str(&uni);
            } else if is_simple_token(sup, text) {
                out.push('^');
                out.push_str(text);
            } else {
                out.push_str("^(");
                out.push_str(text);
                out.push(')');
            }
        }
    }
}

fn to_unicode_script(text: &str, super_script: bool) -> Option<String> {
    if text.contains(['^', '_', ' ']) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let mapped = if super_script { unicode_superscript(ch) } else { unicode_subscript(ch) }?;
        out.push(mapped);
    }
    (!out.is_empty()).then_some(out)
}

fn is_simple_token(node: &MathNode, rendered: &str) -> bool {
    matches!(node, MathNode::Ident(_) | MathNode::Number(_) | MathNode::Text(_))
        && !rendered.contains([' ', '_', '^', '/', '+', '-', '=', '(', ')', '|'])
}

fn write_accent(kind: AccentKind, body: &MathNode, out: &mut String, compact: bool) {
    let mut rendered = String::new();
    write_node(body, &mut rendered, compact);
    let trimmed = rendered.trim();
    if trimmed.chars().count() == 1 {
        out.push_str(trimmed);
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
    out.push_str(trimmed);
    out.push(')');
}

fn write_matrix(env: MatrixEnv, rows: &[Vec<MathNode>], out: &mut String, compact: bool) {
    if env == MatrixEnv::Aligned {
        let mut emitted = false;
        for row in rows {
            let mut row_text = String::new();
            for (col_idx, cell) in row.iter().enumerate() {
                let mut cell_text = String::new();
                write_node(cell, &mut cell_text, compact);
                let trimmed = cell_text.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if col_idx > 0 && !row_text.is_empty() {
                    row_text.push(' ');
                }
                row_text.push_str(trimmed);
            }
            if row_text.is_empty() {
                continue;
            }
            if emitted {
                out.push('\n');
            }
            out.push_str(&row_text);
            emitted = true;
        }
        return;
    }
    let (left, right) = match env {
        MatrixEnv::Plain => ("", ""),
        MatrixEnv::Paren => ("(", ")"),
        MatrixEnv::Bracket => ("[", "]"),
        MatrixEnv::Brace | MatrixEnv::Cases => ("{", "}"),
        MatrixEnv::Bar => ("|", "|"),
        MatrixEnv::DoubleBar => ("‖", "‖"),
        MatrixEnv::Aligned => ("", ""),
    };
    let rendered_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    let mut s = String::new();
                    write_node(cell, &mut s, compact);
                    s.trim().to_owned()
                })
                .collect()
        })
        .collect();
    if compact || rendered_rows.len() <= 1 {
        out.push_str(left);
        for (r, row) in rendered_rows.iter().enumerate() {
            if r > 0 {
                out.push_str("; ");
            }
            out.push_str(&row.join(", "));
        }
        out.push_str(right);
        return;
    }
    for (r, row) in rendered_rows.iter().enumerate() {
        if r > 0 {
            out.push('\n');
        }
        out.push_str(left);
        out.push(' ');
        out.push_str(&row.join("  "));
        if env != MatrixEnv::Cases {
            out.push(' ');
            out.push_str(right);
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

fn trim_trailing_space(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
}
