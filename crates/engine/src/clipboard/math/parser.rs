//! Bounded recursive-descent LaTeX math parser producing [`super::MathNode`].

use super::symbols::{
    SymbolKind, accent_kind, delimiter_token, function_name, greek_or_symbol, is_ignored_command, is_text_command, math_style, matrix_env,
    space_kind, text_accent,
};
use super::{MAX_DEPTH, MAX_LATEX_BYTES, MAX_NODES, MathError, MathNode};

pub(super) fn parse(input: &str) -> Result<MathNode, MathError> {
    if input.len() > MAX_LATEX_BYTES {
        return Err(MathError::TooLarge);
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(MathError::Empty);
    }
    let mut nodes = 0usize;
    parse_trimmed(trimmed, 0, &mut nodes)
}

fn parse_trimmed(trimmed: &str, depth: usize, nodes: &mut usize) -> Result<MathNode, MathError> {
    if depth > MAX_DEPTH {
        return Err(MathError::DepthLimit);
    }
    let mut parser = Parser { src: trimmed, pos: 0, nodes: *nodes };
    let result = parser.parse_sequence(depth, None);
    *nodes = parser.nodes;
    let node = result?;
    if matches!(&node, MathNode::Row(items) if items.is_empty()) {
        return Err(MathError::Empty);
    }
    Ok(node)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopAt<'a> {
    Brace,
    RightDelim,
    EndEnv(&'a str),
}

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn charge(&mut self) -> Result<(), MathError> {
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > MAX_NODES { Err(MathError::NodeLimit) } else { Ok(()) }
    }

    fn rest(&self) -> &'a str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn peek_char(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.peek_char()?;
        self.pos = self.pos.saturating_add(ch.len_utf8());
        Some(ch)
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek_char() {
            if ch.is_whitespace() {
                self.pos = self.pos.saturating_add(ch.len_utf8());
            } else if self.rest().starts_with('%') {
                while let Some(next) = self.bump_char() {
                    if next == '\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn read_command_name(&mut self) -> &'a str {
        let start = self.pos;
        let Some(first) = self.peek_char() else { return "" };
        if !first.is_ascii_alphabetic() {
            self.pos = self.pos.saturating_add(first.len_utf8());
            return self.src.get(start..self.pos).unwrap_or("");
        }
        while let Some(ch) = self.peek_char() {
            if ch.is_ascii_alphabetic() || ch == '*' {
                self.pos = self.pos.saturating_add(ch.len_utf8());
            } else {
                break;
            }
        }
        self.src.get(start..self.pos).unwrap_or("")
    }

    fn read_braced_raw(&mut self) -> Option<&'a str> {
        self.skip_whitespace();
        if !self.starts_with("{") {
            return None;
        }
        self.pos = self.pos.saturating_add(1);
        let start = self.pos;
        let mut depth = 1usize;
        while let Some(ch) = self.peek_char() {
            if ch == '\\' {
                self.pos = self.pos.saturating_add(1);
                let _ = self.bump_char();
                continue;
            }
            if ch == '{' {
                depth = depth.saturating_add(1);
            } else if ch == '}' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let end = self.pos;
                    self.pos = self.pos.saturating_add(1);
                    return self.src.get(start..end);
                }
            }
            self.pos = self.pos.saturating_add(ch.len_utf8());
        }
        self.src.get(start..)
    }

    fn parse_sequence(&mut self, depth: usize, stop: Option<StopAt<'_>>) -> Result<MathNode, MathError> {
        if depth > MAX_DEPTH {
            return Err(MathError::DepthLimit);
        }
        let mut items = Vec::new();
        let mut infix_cmd: Option<&str> = None;
        let mut left_side: Vec<MathNode> = Vec::new();
        loop {
            self.skip_whitespace();
            if self.at_stop(stop) {
                break;
            }
            if let Some(cmd) = self.consume_infix_command() {
                left_side = std::mem::take(&mut items);
                infix_cmd = Some(cmd);
                continue;
            }
            if let Some(atom) = self.parse_scripted_atom(depth)? {
                items.push(atom);
            } else {
                // Ensure forward progress on unexpected tokens without panicking.
                if self.bump_char().is_none() {
                    break;
                }
            }
        }
        if let Some(cmd) = infix_cmd {
            self.charge()?;
            return Ok(MathNode::Frac {
                num: Box::new(collapse_row(left_side)),
                den: Box::new(collapse_row(items)),
                barless: cmd == "choose" || cmd == "atop",
            });
        }
        Ok(collapse_row(items))
    }

    fn at_stop(&self, stop: Option<StopAt<'_>>) -> bool {
        let rest = self.rest();
        if rest.is_empty() {
            return true;
        }
        match stop {
            None => false,
            Some(StopAt::Brace) => rest.starts_with('}'),
            Some(StopAt::RightDelim) => is_command_ahead(rest, "right"),
            Some(StopAt::EndEnv(env)) => is_end_env_ahead(rest, env) || rest.starts_with("\\\\") || rest.starts_with('&'),
        }
    }

    fn consume_infix_command(&mut self) -> Option<&'static str> {
        let rest = self.rest();
        for cmd in ["over", "choose", "atop"] {
            if is_command_ahead(rest, cmd) {
                self.pos = self.pos.saturating_add(1 + cmd.len());
                return Some(cmd);
            }
        }
        None
    }

    fn parse_scripted_atom(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        let Some(base) = self.parse_atom(depth)? else {
            return Ok(None);
        };
        let mut sub: Option<MathNode> = None;
        let mut sup: Option<MathNode> = None;
        let mut force_limits = false;
        let mut force_nolimits = false;
        loop {
            self.skip_whitespace();
            if is_command_ahead(self.rest(), "limits") {
                self.pos = self.pos.saturating_add(7);
                force_limits = true;
            } else if is_command_ahead(self.rest(), "nolimits") {
                self.pos = self.pos.saturating_add(9);
                force_nolimits = true;
            } else if self.starts_with("'") {
                let primes = self.read_primes();
                self.charge()?;
                sup = Some(append_node(sup, MathNode::Ident(primes)));
            } else if self.starts_with("_") {
                self.pos = self.pos.saturating_add(1);
                let arg = self.parse_arg(depth.saturating_add(1))?;
                sub = Some(arg);
            } else if self.starts_with("^") {
                self.pos = self.pos.saturating_add(1);
                let arg = self.parse_arg(depth.saturating_add(1))?;
                sup = Some(arg);
            } else {
                break;
            }
        }
        if sub.is_none() && sup.is_none() {
            return Ok(Some(base));
        }
        self.charge()?;
        let is_limit_base = matches!(&base, MathNode::Op(op) if super::symbols::is_nary_char(op))
            || matches!(&base, MathNode::Text(name) if function_name(name).is_some_and(|(_, lim)| lim));
        if (is_limit_base && !force_nolimits) || force_limits {
            Ok(Some(MathNode::Limits { base: Box::new(base), under: sub.map(Box::new), over: sup.map(Box::new) }))
        } else {
            Ok(Some(MathNode::Script { base: Box::new(base), sub: sub.map(Box::new), sup: sup.map(Box::new) }))
        }
    }

    fn read_primes(&mut self) -> String {
        let mut count = 0usize;
        while self.starts_with("'") {
            self.pos = self.pos.saturating_add(1);
            count = count.saturating_add(1);
        }
        match count {
            1 => "′".to_owned(),
            2 => "″".to_owned(),
            3 => "‴".to_owned(),
            _ => "′".repeat(count.min(8)),
        }
    }

    fn parse_arg(&mut self, depth: usize) -> Result<MathNode, MathError> {
        if depth > MAX_DEPTH {
            return Err(MathError::DepthLimit);
        }
        self.skip_whitespace();
        if self.starts_with("{") {
            self.pos = self.pos.saturating_add(1);
            let inner = self.parse_sequence(depth.saturating_add(1), Some(StopAt::Brace))?;
            self.skip_whitespace();
            if self.starts_with("}") {
                self.pos = self.pos.saturating_add(1);
            }
            return Ok(inner);
        }
        self.parse_atom(depth).map(|node| node.unwrap_or_else(|| MathNode::Row(Vec::new())))
    }

    fn parse_atom(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        if depth > MAX_DEPTH {
            return Err(MathError::DepthLimit);
        }
        self.skip_whitespace();
        let Some(ch) = self.peek_char() else { return Ok(None) };
        match ch {
            '{' => {
                self.pos = self.pos.saturating_add(1);
                let inner = self.parse_sequence(depth.saturating_add(1), Some(StopAt::Brace))?;
                self.skip_whitespace();
                if self.starts_with("}") {
                    self.pos = self.pos.saturating_add(1);
                }
                Ok(Some(inner))
            }
            '}' | '&' => Ok(None),
            '\\' => self.parse_command(depth),
            '0'..='9' => self.parse_number(),
            '_' | '^' => Ok(Some(MathNode::Row(Vec::new()))),
            '+' | '-' | '=' | '<' | '>' | ',' | ';' | ':' | '!' | '?' | '/' | '*' | '(' | ')' | '[' | ']' | '|' | '.' => {
                self.bump_char();
                self.charge()?;
                let s = if ch == '-' { "−".to_owned() } else { ch.to_string() };
                Ok(Some(MathNode::Op(s)))
            }
            _ => {
                self.bump_char();
                self.charge()?;
                if ch.is_alphabetic() { Ok(Some(MathNode::Ident(ch.to_string()))) } else { Ok(Some(MathNode::Op(ch.to_string()))) }
            }
        }
    }

    fn parse_number(&mut self) -> Result<Option<MathNode>, MathError> {
        let start = self.pos;
        while let Some(ch) = self.peek_char() {
            if ch.is_ascii_digit() || (ch == '.' && self.rest().get(1..).and_then(|s| s.chars().next()).is_some_and(|n| n.is_ascii_digit())) {
                self.pos = self.pos.saturating_add(ch.len_utf8());
            } else {
                break;
            }
        }
        let num = self.src.get(start..self.pos).unwrap_or("");
        self.charge()?;
        Ok(Some(MathNode::Number(num.to_owned())))
    }

    fn parse_command(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        self.pos = self.pos.saturating_add(1);
        let cmd = self.read_command_name();
        if cmd.is_empty() {
            return Ok(None);
        }
        if is_ignored_command(cmd) {
            return self.parse_atom(depth.saturating_add(1));
        }
        if let Some(space) = space_kind(cmd) {
            self.charge()?;
            return Ok(Some(MathNode::Space(space)));
        }
        if let Some((sym, kind)) = greek_or_symbol(cmd) {
            self.charge()?;
            return Ok(Some(match kind {
                SymbolKind::Ident => MathNode::Ident(sym.to_owned()),
                SymbolKind::Op | SymbolKind::Nary => MathNode::Op(sym.to_owned()),
            }));
        }
        if let Some((name, _)) = function_name(cmd) {
            self.charge()?;
            return Ok(Some(MathNode::Text(name.to_owned())));
        }
        if let Some(style) = math_style(cmd) {
            let arg = self.parse_arg(depth.saturating_add(1))?;
            self.charge()?;
            return Ok(Some(MathNode::Styled { style, body: Box::new(arg) }));
        }
        if let Some(kind) = accent_kind(cmd) {
            let arg = self.parse_arg(depth.saturating_add(1))?;
            self.charge()?;
            return Ok(Some(MathNode::Accent { kind, body: Box::new(arg) }));
        }
        if is_text_command(cmd) {
            if cmd == "operatorname" {
                self.skip_whitespace();
                if self.starts_with("*") {
                    self.pos = self.pos.saturating_add(1);
                }
            }
            let text = self.read_braced_raw().map(decode_text_mode).unwrap_or_default();
            self.charge()?;
            return Ok(Some(MathNode::Text(text)));
        }
        self.parse_structural_command(cmd, depth)
    }

    fn parse_structural_command(&mut self, cmd: &str, depth: usize) -> Result<Option<MathNode>, MathError> {
        match cmd {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let num = self.parse_arg(depth.saturating_add(1))?;
                let den = self.parse_arg(depth.saturating_add(1))?;
                self.charge()?;
                let barless = matches!(cmd, "binom" | "dbinom" | "tbinom");
                let frac = MathNode::Frac { num: Box::new(num), den: Box::new(den), barless };
                if barless { Ok(Some(MathNode::Delim { left: "(".into(), right: ")".into(), body: Box::new(frac) })) } else { Ok(Some(frac)) }
            }
            "sqrt" => self.parse_sqrt(depth),
            "left" => self.parse_left_right(depth),
            "right" => Ok(None),
            "begin" => self.parse_environment(depth),
            "overset" | "stackrel" => {
                let over = self.parse_arg(depth.saturating_add(1))?;
                let base = self.parse_arg(depth.saturating_add(1))?;
                self.charge()?;
                Ok(Some(MathNode::Limits { base: Box::new(base), under: None, over: Some(Box::new(over)) }))
            }
            "underset" => {
                let under = self.parse_arg(depth.saturating_add(1))?;
                let base = self.parse_arg(depth.saturating_add(1))?;
                self.charge()?;
                Ok(Some(MathNode::Limits { base: Box::new(base), under: Some(Box::new(under)), over: None }))
            }
            "overbrace" | "underbrace" => {
                let body = self.parse_arg(depth.saturating_add(1))?;
                Ok(Some(body))
            }
            "label" | "hspace" | "hspace*" | "vspace" | "vspace*" => {
                let _ = self.read_braced_raw();
                self.parse_atom(depth.saturating_add(1))
            }
            "tag" | "tag*" => {
                let label = self.read_braced_raw().map(decode_text_mode).unwrap_or_default();
                self.charge()?;
                Ok(Some(MathNode::Text(format!(" ({label})"))))
            }
            "not" => self.parse_not_operator(depth),
            "{" | "}" | "$" | "%" | "&" | "#" | "_" => {
                self.charge()?;
                Ok(Some(MathNode::Op(cmd.to_owned())))
            }
            _ => {
                self.charge()?;
                Ok(Some(MathNode::Ident(format!("\\{cmd}"))))
            }
        }
    }

    fn parse_sqrt(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        self.skip_whitespace();
        let index = if self.starts_with("[") {
            self.pos = self.pos.saturating_add(1);
            let start = self.pos;
            while let Some(ch) = self.peek_char() {
                if ch == ']' {
                    break;
                }
                self.pos = self.pos.saturating_add(ch.len_utf8());
            }
            let raw = self.src.get(start..self.pos).unwrap_or("");
            if self.starts_with("]") {
                self.pos = self.pos.saturating_add(1);
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Some(Box::new(MathNode::Text(raw.to_owned())))
            } else {
                match parse_trimmed(trimmed, depth.saturating_add(1), &mut self.nodes) {
                    Ok(node) => Some(Box::new(node)),
                    Err(MathError::Empty) => Some(Box::new(MathNode::Text(raw.to_owned()))),
                    Err(err) => return Err(err),
                }
            }
        } else {
            None
        };
        let radicand = self.parse_arg(depth.saturating_add(1))?;
        self.charge()?;
        Ok(Some(MathNode::Sqrt { index, radicand: Box::new(radicand) }))
    }

    fn parse_left_right(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        let left = self.read_delimiter().unwrap_or("(").to_owned();
        let body = self.parse_sequence(depth.saturating_add(1), Some(StopAt::RightDelim))?;
        self.skip_whitespace();
        let right = if is_command_ahead(self.rest(), "right") {
            self.pos = self.pos.saturating_add(6);
            self.read_delimiter().unwrap_or(")").to_owned()
        } else {
            String::new()
        };
        self.charge()?;
        Ok(Some(MathNode::Delim { left, right, body: Box::new(body) }))
    }

    fn read_delimiter(&mut self) -> Option<&'static str> {
        self.skip_whitespace();
        let rest = self.rest();
        if rest.starts_with('\\') {
            let after = rest.get(1..)?;
            let name_len = if after.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic()) {
                after.chars().take_while(|ch| ch.is_ascii_alphabetic()).map(char::len_utf8).sum()
            } else {
                after.chars().next().map_or(0, char::len_utf8)
            };
            let token = rest.get(..1 + name_len)?;
            if let Some(delim) = delimiter_token(token) {
                self.pos = self.pos.saturating_add(token.len());
                return Some(delim);
            }
            return None;
        }
        let ch = self.peek_char()?;
        let token = rest.get(..ch.len_utf8())?;
        if let Some(delim) = delimiter_token(token) {
            self.pos = self.pos.saturating_add(token.len());
            return Some(delim);
        }
        None
    }

    fn parse_not_operator(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        self.skip_whitespace();
        if is_command_ahead(self.rest(), "in") {
            self.pos = self.pos.saturating_add(3);
            self.charge()?;
            return Ok(Some(MathNode::Op("∉".to_owned())));
        }
        if self.starts_with("=") {
            self.pos = self.pos.saturating_add(1);
            self.charge()?;
            return Ok(Some(MathNode::Op("≠".to_owned())));
        }
        self.parse_atom(depth.saturating_add(1))
    }

    fn parse_environment(&mut self, depth: usize) -> Result<Option<MathNode>, MathError> {
        let env_name = self.read_braced_raw().unwrap_or("").trim();
        let Some(env) = matrix_env(env_name) else {
            // Equation wrappers: unwrap content transparently.
            if matches!(env_name, "equation" | "equation*") {
                let body = self.parse_sequence(depth.saturating_add(1), Some(StopAt::EndEnv(env_name)))?;
                self.consume_end_env(env_name);
                return Ok(Some(body));
            }
            self.charge()?;
            return Ok(Some(MathNode::Text(env_name.to_owned())));
        };
        if env_name == "array" {
            self.skip_optional_bracket_arg();
            let _ = self.read_braced_raw();
        }
        let mut rows = Vec::new();
        let mut current_row = Vec::new();
        loop {
            let cell = self.parse_sequence(depth.saturating_add(1), Some(StopAt::EndEnv(env_name)))?;
            current_row.push(cell);
            self.skip_whitespace();
            if self.starts_with("&") {
                self.pos = self.pos.saturating_add(1);
                continue;
            }
            if self.starts_with("\\\\") {
                self.pos = self.pos.saturating_add(2);
                self.skip_optional_bracket_arg();
                rows.push(std::mem::take(&mut current_row));
                continue;
            }
            break;
        }
        if !current_row.is_empty() {
            rows.push(current_row);
        }
        self.consume_end_env(env_name);
        self.charge()?;
        Ok(Some(MathNode::Matrix { env, rows }))
    }

    fn skip_optional_bracket_arg(&mut self) {
        self.skip_whitespace();
        if self.starts_with("[") {
            while let Some(ch) = self.bump_char() {
                if ch == ']' {
                    break;
                }
            }
        }
    }

    fn consume_end_env(&mut self, env: &str) {
        self.skip_whitespace();
        if is_end_env_ahead(self.rest(), env) {
            self.pos = self.pos.saturating_add(4);
            let _ = self.read_braced_raw();
        }
    }
}

fn is_command_ahead(rest: &str, name: &str) -> bool {
    let Some(after) = rest.strip_prefix('\\').and_then(|s| s.strip_prefix(name)) else { return false };
    !after.chars().next().is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '*')
}

fn is_end_env_ahead(rest: &str, env: &str) -> bool {
    let Some(after) = rest.strip_prefix("\\end") else { return false };
    let after = after.trim_start();
    after.strip_prefix('{').and_then(|s| s.strip_prefix(env)).and_then(|s| s.strip_prefix('}')).is_some()
}

fn collapse_row(mut items: Vec<MathNode>) -> MathNode {
    if items.len() == 1 { items.pop().unwrap_or_else(|| MathNode::Row(Vec::new())) } else { MathNode::Row(items) }
}

fn append_node(existing: Option<MathNode>, next: MathNode) -> MathNode {
    match existing {
        None => next,
        Some(MathNode::Row(mut items)) => {
            items.push(next);
            MathNode::Row(items)
        }
        Some(prev) => MathNode::Row(vec![prev, next]),
    }
}

fn decode_text_mode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '\'' | '`' | '"' | '^' | '~')
        {
            chars.next();
            let base = if chars.peek() == Some(&'{') {
                chars.next();
                let b = chars.next();
                if chars.peek() == Some(&'}') {
                    chars.next();
                }
                b
            } else {
                chars.next()
            };
            if let Some(base) = base {
                if let Some(composed) = text_accent(next, base) {
                    out.push(composed);
                } else {
                    out.push(base);
                }
                continue;
            }
        }
        if ch == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '{' | '}' | '$' | '%' | '&' | '_' | '#')
        {
            chars.next();
            out.push(next);
            continue;
        }
        if !matches!(ch, '{' | '}') {
            out.push(ch);
        }
    }
    out
}
