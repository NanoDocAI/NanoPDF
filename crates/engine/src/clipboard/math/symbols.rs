//! Lookup tables for LaTeX math symbols, delimiters, functions, accents, and Unicode scripts.

use super::{AccentKind, MathStyle, MatrixEnv, SpaceKind};

pub(super) fn greek_or_symbol(name: &str) -> Option<(&'static str, SymbolKind)> {
    Some(match name {
        // Lowercase Greek
        "alpha" => ("α", SymbolKind::Ident),
        "beta" => ("β", SymbolKind::Ident),
        "gamma" => ("γ", SymbolKind::Ident),
        "delta" => ("δ", SymbolKind::Ident),
        "epsilon" => ("ϵ", SymbolKind::Ident),
        "varepsilon" => ("ε", SymbolKind::Ident),
        "zeta" => ("ζ", SymbolKind::Ident),
        "eta" => ("η", SymbolKind::Ident),
        "theta" => ("θ", SymbolKind::Ident),
        "vartheta" => ("ϑ", SymbolKind::Ident),
        "iota" => ("ι", SymbolKind::Ident),
        "kappa" => ("κ", SymbolKind::Ident),
        "varkappa" => ("ϰ", SymbolKind::Ident),
        "lambda" => ("λ", SymbolKind::Ident),
        "mu" => ("μ", SymbolKind::Ident),
        "nu" => ("ν", SymbolKind::Ident),
        "xi" => ("ξ", SymbolKind::Ident),
        "pi" => ("π", SymbolKind::Ident),
        "varpi" => ("ϖ", SymbolKind::Ident),
        "rho" => ("ρ", SymbolKind::Ident),
        "varrho" => ("ϱ", SymbolKind::Ident),
        "sigma" => ("σ", SymbolKind::Ident),
        "varsigma" => ("ς", SymbolKind::Ident),
        "tau" => ("τ", SymbolKind::Ident),
        "upsilon" => ("υ", SymbolKind::Ident),
        "phi" => ("ϕ", SymbolKind::Ident),
        "varphi" => ("φ", SymbolKind::Ident),
        "chi" => ("χ", SymbolKind::Ident),
        "psi" => ("ψ", SymbolKind::Ident),
        "omega" => ("ω", SymbolKind::Ident),
        // Uppercase Greek
        "Gamma" => ("Γ", SymbolKind::Ident),
        "Delta" => ("Δ", SymbolKind::Ident),
        "Theta" => ("Θ", SymbolKind::Ident),
        "Lambda" => ("Λ", SymbolKind::Ident),
        "Xi" => ("Ξ", SymbolKind::Ident),
        "Pi" => ("Π", SymbolKind::Ident),
        "Sigma" => ("Σ", SymbolKind::Ident),
        "Upsilon" => ("Υ", SymbolKind::Ident),
        "Phi" => ("Φ", SymbolKind::Ident),
        "Psi" => ("Ψ", SymbolKind::Ident),
        "Omega" => ("Ω", SymbolKind::Ident),
        // Letterlike / constants
        "infty" => ("∞", SymbolKind::Ident),
        "partial" => ("∂", SymbolKind::Ident),
        "nabla" => ("∇", SymbolKind::Ident),
        "hbar" => ("ℏ", SymbolKind::Ident),
        "hslash" => ("ℏ", SymbolKind::Ident),
        "ell" => ("ℓ", SymbolKind::Ident),
        "imath" => ("ı", SymbolKind::Ident),
        "jmath" => ("ȷ", SymbolKind::Ident),
        "Re" => ("ℜ", SymbolKind::Ident),
        "Im" => ("ℑ", SymbolKind::Ident),
        "wp" => ("℘", SymbolKind::Ident),
        "aleph" => ("ℵ", SymbolKind::Ident),
        "emptyset" | "varnothing" => ("∅", SymbolKind::Ident),
        "angle" => ("∠", SymbolKind::Ident),
        "triangle" => ("△", SymbolKind::Ident),
        "square" | "blacksquare" => ("□", SymbolKind::Ident),
        "prime" => ("′", SymbolKind::Ident),
        "dagger" => ("†", SymbolKind::Op),
        "ddagger" => ("‡", SymbolKind::Op),
        "checkmark" => ("✓", SymbolKind::Ident),
        "degree" => ("°", SymbolKind::Ident),
        // N-ary / big operators
        "sum" => ("∑", SymbolKind::Nary),
        "prod" => ("∏", SymbolKind::Nary),
        "coprod" => ("∐", SymbolKind::Nary),
        "int" => ("∫", SymbolKind::Nary),
        "iint" => ("∬", SymbolKind::Nary),
        "iiint" => ("∭", SymbolKind::Nary),
        "oint" => ("∮", SymbolKind::Nary),
        "bigcup" => ("⋃", SymbolKind::Nary),
        "bigcap" => ("⋂", SymbolKind::Nary),
        "bigoplus" => ("⨁", SymbolKind::Nary),
        "bigotimes" => ("⨂", SymbolKind::Nary),
        "bigvee" => ("⋁", SymbolKind::Nary),
        "bigwedge" => ("⋀", SymbolKind::Nary),
        "bigsqcup" => ("⨆", SymbolKind::Nary),
        // Binary & logical operators
        "pm" => ("±", SymbolKind::Op),
        "mp" => ("∓", SymbolKind::Op),
        "times" => ("×", SymbolKind::Op),
        "div" => ("÷", SymbolKind::Op),
        "cdot" => ("·", SymbolKind::Op),
        "ast" => ("∗", SymbolKind::Op),
        "star" => ("⋆", SymbolKind::Op),
        "circ" => ("∘", SymbolKind::Op),
        "bullet" => ("•", SymbolKind::Op),
        "oplus" => ("⊕", SymbolKind::Op),
        "ominus" => ("⊖", SymbolKind::Op),
        "otimes" => ("⊗", SymbolKind::Op),
        "oslash" => ("⊘", SymbolKind::Op),
        "odot" => ("⊙", SymbolKind::Op),
        "wedge" | "land" => ("∧", SymbolKind::Op),
        "vee" | "lor" => ("∨", SymbolKind::Op),
        "cap" => ("∩", SymbolKind::Op),
        "cup" => ("∪", SymbolKind::Op),
        "setminus" => ("∖", SymbolKind::Op),
        "forall" => ("∀", SymbolKind::Op),
        "exists" => ("∃", SymbolKind::Op),
        "nexists" => ("∄", SymbolKind::Op),
        "neg" | "lnot" => ("¬", SymbolKind::Op),
        "therefore" => ("∴", SymbolKind::Op),
        "because" => ("∵", SymbolKind::Op),
        // Relations
        "le" | "leq" | "leqslant" => ("≤", SymbolKind::Op),
        "ge" | "geq" | "geqslant" => ("≥", SymbolKind::Op),
        "ll" => ("≪", SymbolKind::Op),
        "gg" => ("≫", SymbolKind::Op),
        "neq" | "ne" => ("≠", SymbolKind::Op),
        "approx" => ("≈", SymbolKind::Op),
        "equiv" => ("≡", SymbolKind::Op),
        "cong" => ("≅", SymbolKind::Op),
        "simeq" => ("≃", SymbolKind::Op),
        "sim" => ("∼", SymbolKind::Op),
        "propto" => ("∝", SymbolKind::Op),
        "subset" => ("⊂", SymbolKind::Op),
        "subseteq" => ("⊆", SymbolKind::Op),
        "supset" => ("⊃", SymbolKind::Op),
        "supseteq" => ("⊇", SymbolKind::Op),
        "in" => ("∈", SymbolKind::Op),
        "notin" => ("∉", SymbolKind::Op),
        "ni" => ("∋", SymbolKind::Op),
        "perp" => ("⊥", SymbolKind::Op),
        "parallel" => ("∥", SymbolKind::Op),
        "mid" => ("∣", SymbolKind::Op),
        "nmid" => ("∤", SymbolKind::Op),
        "vdash" => ("⊢", SymbolKind::Op),
        "models" => ("⊨", SymbolKind::Op),
        "prec" => ("≺", SymbolKind::Op),
        "succ" => ("≻", SymbolKind::Op),
        "preceq" => ("⪯", SymbolKind::Op),
        "succeq" => ("⪰", SymbolKind::Op),
        "colon" => (":", SymbolKind::Op),
        // Arrows
        "to" | "rightarrow" => ("→", SymbolKind::Op),
        "leftarrow" | "gets" => ("←", SymbolKind::Op),
        "leftrightarrow" => ("↔", SymbolKind::Op),
        "Rightarrow" => ("⇒", SymbolKind::Op),
        "Leftarrow" => ("⇐", SymbolKind::Op),
        "Leftrightarrow" => ("⇔", SymbolKind::Op),
        "implies" => ("⟹", SymbolKind::Op),
        "iff" => ("⟺", SymbolKind::Op),
        "mapsto" => ("↦", SymbolKind::Op),
        "uparrow" => ("↑", SymbolKind::Op),
        "downarrow" => ("↓", SymbolKind::Op),
        "longrightarrow" => ("⟶", SymbolKind::Op),
        "longleftarrow" => ("⟵", SymbolKind::Op),
        // Ellipses
        "cdots" => ("⋯", SymbolKind::Op),
        "ldots" | "dots" => ("…", SymbolKind::Op),
        "vdots" => ("⋮", SymbolKind::Op),
        "ddots" => ("⋱", SymbolKind::Op),
        // Standalone delimiters
        "langle" => ("⟨", SymbolKind::Op),
        "rangle" => ("⟩", SymbolKind::Op),
        "lceil" => ("⌈", SymbolKind::Op),
        "rceil" => ("⌉", SymbolKind::Op),
        "lfloor" => ("⌊", SymbolKind::Op),
        "rfloor" => ("⌋", SymbolKind::Op),
        "lvert" | "rvert" => ("|", SymbolKind::Op),
        "lVert" | "rVert" | "|" => ("‖", SymbolKind::Op),
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SymbolKind {
    Ident,
    Op,
    Nary,
}

pub(super) fn function_name(name: &str) -> Option<(&str, bool)> {
    Some(match name {
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "arcsin" | "arccos" | "arctan" | "sinh" | "cosh" | "tanh" | "coth" | "log" | "ln" | "lg"
        | "exp" | "arg" | "deg" | "dim" | "hom" | "ker" | "Tr" | "tr" | "mod" | "bmod" => (if name == "bmod" { "mod" } else { name }, false),
        "lim" | "limsup" | "liminf" | "sup" | "inf" | "max" | "min" | "det" | "gcd" | "Pr" => (name, true),
        _ => return None,
    })
}

pub(super) fn math_style(name: &str) -> Option<MathStyle> {
    Some(match name {
        "mathrm" => MathStyle::Roman,
        "mathbf" | "boldsymbol" | "bm" => MathStyle::Bold,
        "mathit" => MathStyle::Italic,
        "mathbb" => MathStyle::Blackboard,
        "mathcal" => MathStyle::Calligraphic,
        "mathfrak" => MathStyle::Fraktur,
        "mathsf" => MathStyle::SansSerif,
        "mathtt" => MathStyle::Monospace,
        _ => return None,
    })
}

pub(super) fn accent_kind(name: &str) -> Option<AccentKind> {
    Some(match name {
        "hat" => AccentKind::Hat,
        "widehat" => AccentKind::WideHat,
        "bar" => AccentKind::Bar,
        "overline" => AccentKind::Overline,
        "underline" => AccentKind::Underline,
        "vec" | "overrightarrow" => AccentKind::Vec,
        "tilde" => AccentKind::Tilde,
        "widetilde" => AccentKind::WideTilde,
        "dot" => AccentKind::Dot,
        "ddot" => AccentKind::Ddot,
        _ => return None,
    })
}

pub(super) fn space_kind(name: &str) -> Option<SpaceKind> {
    Some(match name {
        "," => SpaceKind::Thin,
        ":" | ">" => SpaceKind::Medium,
        ";" | " " => SpaceKind::Thick,
        "quad" => SpaceKind::Quad,
        "qquad" => SpaceKind::QQuad,
        "!" => SpaceKind::NegThin,
        _ => return None,
    })
}

pub(super) fn matrix_env(name: &str) -> Option<MatrixEnv> {
    Some(match name {
        "matrix" | "smallmatrix" | "array" => MatrixEnv::Plain,
        "pmatrix" => MatrixEnv::Paren,
        "bmatrix" => MatrixEnv::Bracket,
        "Bmatrix" => MatrixEnv::Brace,
        "vmatrix" => MatrixEnv::Bar,
        "Vmatrix" => MatrixEnv::DoubleBar,
        "cases" => MatrixEnv::Cases,
        "aligned" | "align" | "align*" | "gathered" | "gather" | "gather*" | "split" | "multline" | "multline*" => MatrixEnv::Aligned,
        _ => return None,
    })
}

pub(super) fn delimiter_token(token: &str) -> Option<&'static str> {
    Some(match token {
        "(" => "(",
        ")" => ")",
        "[" | "\\lbrack" => "[",
        "]" | "\\rbrack" => "]",
        "\\{" | "\\lbrace" => "{",
        "\\}" | "\\rbrace" => "}",
        "|" | "\\lvert" | "\\rvert" => "|",
        "\\|" | "\\lVert" | "\\rVert" => "‖",
        "\\langle" => "⟨",
        "\\rangle" => "⟩",
        "\\lceil" => "⌈",
        "\\rceil" => "⌉",
        "\\lfloor" => "⌊",
        "\\rfloor" => "⌋",
        "/" => "/",
        "\\backslash" => "\\",
        "." => "",
        _ => return None,
    })
}

pub(super) fn is_ignored_command(name: &str) -> bool {
    matches!(
        name,
        "big"
            | "Big"
            | "bigg"
            | "Bigg"
            | "bigl"
            | "bigr"
            | "bigm"
            | "Bigl"
            | "Bigr"
            | "Bigm"
            | "biggl"
            | "biggr"
            | "biggm"
            | "Biggl"
            | "Biggr"
            | "Biggm"
            | "displaystyle"
            | "textstyle"
            | "scriptstyle"
            | "scriptscriptstyle"
            | "nonumber"
            | "notag"
            | "relax"
    )
}

pub(super) fn is_text_command(name: &str) -> bool {
    matches!(name, "text" | "textrm" | "textbf" | "textit" | "textsf" | "texttt" | "mbox" | "hbox" | "operatorname")
}

pub(super) fn is_nary_char(ch: &str) -> bool {
    matches!(ch, "∑" | "∏" | "∐" | "∫" | "∬" | "∭" | "∮" | "⋃" | "⋂" | "⨁" | "⨂" | "⋁" | "⋀" | "⨆")
}

pub(super) fn blackboard_char(ch: char) -> Option<char> {
    Some(match ch {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        _ => return None,
    })
}

pub(super) fn unicode_superscript(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        _ => return None,
    })
}

pub(super) fn unicode_subscript(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'h' => 'ₕ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'l' => 'ₗ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        _ => return None,
    })
}

pub(super) fn text_accent(command: char, base: char) -> Option<char> {
    Some(match (command, base) {
        ('\'', 'e') => 'é',
        ('\'', 'E') => 'É',
        ('\'', 'a') => 'á',
        ('\'', 'o') => 'ó',
        ('\'', 'u') => 'ú',
        ('\'', 'i') => 'í',
        ('`', 'e') => 'è',
        ('`', 'a') => 'à',
        ('"', 'a') => 'ä',
        ('"', 'o') => 'ö',
        ('"', 'u') => 'ü',
        ('"', 'A') => 'Ä',
        ('"', 'O') => 'Ö',
        ('"', 'U') => 'Ü',
        ('^', 'e') => 'ê',
        ('^', 'o') => 'ô',
        ('~', 'n') => 'ñ',
        _ => return None,
    })
}
