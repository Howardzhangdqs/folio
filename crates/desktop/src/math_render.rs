use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::{
    InlineElement, InlineRenderContext, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast,
};
use gpui_kit::{AnyElement, App, FontWeight, IntoElement, ParentElement, Styled, Window, div, px};

use crate::theme;

#[derive(Debug, Clone, PartialEq)]
pub enum MathExpr {
    Seq(Vec<MathExpr>),
    Text(String),
    Ident(String),
    Number(String),
    Operator(String),
    Frac {
        num: Box<MathExpr>,
        den: Box<MathExpr>,
    },
    SupSub {
        base: Box<MathExpr>,
        sup: Option<Box<MathExpr>>,
        sub: Option<Box<MathExpr>>,
    },
    Delimited {
        left: String,
        right: String,
        body: Box<MathExpr>,
    },
    Sqrt {
        index: Option<Box<MathExpr>>,
        body: Box<MathExpr>,
    },
    Accent {
        symbol: String,
        body: Box<MathExpr>,
    },
    BigOp {
        symbol: String,
        sub: Option<Box<MathExpr>>,
        sup: Option<Box<MathExpr>>,
    },
    Matrix {
        left: String,
        right: String,
        rows: Vec<Vec<MathExpr>>,
    },
    Space(f32),
}

pub fn parse_latex_math(input: &str) -> MathExpr {
    let mut p = LatexParser::new(input);
    p.parse_seq(None)
}

pub fn format_latex_plain_unicode(raw: &str) -> String {
    let ast = parse_latex_math(raw);
    let mut out = String::new();
    format_expr_unicode(&ast, &mut out);
    normalize_spaces(&out)
}

fn normalize_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct LatexParser<'a> {
    src: &'a str,
    chars: Vec<(usize, char)>,
    pos: usize,
}

impl<'a> LatexParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            chars: src.char_indices().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).map(|(_, c)| *c)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn current_byte_offset(&self) -> usize {
        self.chars
            .get(self.pos)
            .map(|(b, _)| *b)
            .unwrap_or(self.src.len())
    }

    fn starts_with(&self, pat: &str) -> bool {
        let offset = self.current_byte_offset();
        self.src[offset..].starts_with(pat)
    }

    fn advance_bytes(&mut self, bytes: usize) {
        let target = self.current_byte_offset() + bytes;
        while self.pos < self.chars.len() && self.chars[self.pos].0 < target {
            self.pos += 1;
        }
    }

    fn parse_seq(&mut self, stop_delim: Option<char>) -> MathExpr {
        self.parse_seq_until(stop_delim, &[])
    }

    fn parse_seq_until(&mut self, stop_delim: Option<char>, stop_tokens: &[&str]) -> MathExpr {
        let mut items: Vec<MathExpr> = Vec::new();
        loop {
            self.skip_ws();
            let Some(ch) = self.peek() else {
                break;
            };
            if let Some(stop) = stop_delim
                && ch == stop
            {
                break;
            }
            if stop_tokens.iter().any(|tok| self.starts_with(tok)) {
                break;
            }
            let atom = self.parse_atom_with_scripts();
            items.push(atom);
        }
        compact_seq(items)
    }

    fn parse_atom_with_scripts(&mut self) -> MathExpr {
        let mut base = self.parse_primary();
        let mut sup: Option<Box<MathExpr>> = None;
        let mut sub: Option<Box<MathExpr>> = None;

        loop {
            self.skip_ws();
            match self.peek() {
                Some('^') if sup.is_none() => {
                    self.bump();
                    let arg = self.parse_script_arg();
                    sup = Some(Box::new(arg));
                }
                Some('_') if sub.is_none() => {
                    self.bump();
                    let arg = self.parse_script_arg();
                    sub = Some(Box::new(arg));
                }
                _ => break,
            }
        }

        if sup.is_some() || sub.is_some() {
            if let MathExpr::Operator(op) = &base
                && is_big_op_symbol(op)
            {
                return MathExpr::BigOp {
                    symbol: op.clone(),
                    sub,
                    sup,
                };
            }
            base = MathExpr::SupSub {
                base: Box::new(base),
                sup,
                sub,
            };
        }

        base
    }

    fn parse_script_arg(&mut self) -> MathExpr {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.parse_braced_group(),
            _ => self.parse_primary(),
        }
    }

    fn parse_braced_group(&mut self) -> MathExpr {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.bump();
            let inner = self.parse_seq(Some('}'));
            if self.peek() == Some('}') {
                self.bump();
            }
            inner
        } else {
            self.parse_primary()
        }
    }

    fn parse_raw_braced_string(&mut self) -> String {
        self.skip_ws();
        if self.peek() != Some('{') {
            return match self.bump() {
                Some(c) => c.to_string(),
                None => String::new(),
            };
        }
        self.bump();
        let start = self.current_byte_offset();
        let mut depth = 1usize;
        let mut end = start;
        while self.pos < self.chars.len() {
            let (byte_pos, ch) = self.chars[self.pos];
            if ch == '\\' {
                self.pos += 1;
                if self.pos < self.chars.len() {
                    self.pos += 1;
                }
                end = self.current_byte_offset();
                continue;
            }
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    end = byte_pos;
                    self.pos += 1;
                    break;
                }
            }
            self.pos += 1;
            end = self.current_byte_offset();
        }
        self.src[start..end].to_string()
    }

    fn parse_primary(&mut self) -> MathExpr {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return MathExpr::Seq(Vec::new());
        };

        if ch == '{' {
            return self.parse_braced_group();
        }
        if ch == '}' {
            self.bump();
            return MathExpr::Seq(Vec::new());
        }
        if ch == '\\' {
            return self.parse_command();
        }
        if ch.is_ascii_digit() {
            let start = self.current_byte_offset();
            while let Some(c) = self.peek() {
                if c.is_ascii_digit() || c == '.' {
                    self.bump();
                } else {
                    break;
                }
            }
            let end = self.current_byte_offset();
            return MathExpr::Number(self.src[start..end].to_string());
        }
        if ch.is_ascii_alphabetic() {
            let start = self.current_byte_offset();
            while let Some(c) = self.peek() {
                if c.is_ascii_alphabetic() {
                    self.bump();
                } else {
                    break;
                }
            }
            let end = self.current_byte_offset();
            return MathExpr::Ident(self.src[start..end].to_string());
        }
        if !ch.is_ascii() {
            if is_unicode_operator_or_symbol(ch) {
                self.bump();
                return MathExpr::Operator(ch.to_string());
            }
            let start = self.current_byte_offset();
            while let Some(c) = self.peek() {
                if !c.is_ascii() && !c.is_whitespace() && !is_unicode_operator_or_symbol(c) {
                    self.bump();
                } else {
                    break;
                }
            }
            let end = self.current_byte_offset();
            return MathExpr::Text(self.src[start..end].to_string());
        }

        self.bump();
        match ch {
            '-' => MathExpr::Operator("−".to_string()),
            '+' | '=' | '<' | '>' | '*' | '/' => MathExpr::Operator(ch.to_string()),
            '(' | ')' | '[' | ']' | '|' | ',' | ';' | ':' | '!' | '?' => {
                MathExpr::Operator(ch.to_string())
            }
            _ => MathExpr::Text(ch.to_string()),
        }
    }

    fn read_command_name(&mut self) -> String {
        self.bump(); // skip '\'
        let Some(first) = self.peek() else {
            return String::new();
        };
        if !first.is_ascii_alphabetic() {
            self.bump();
            return first.to_string();
        }
        let start = self.current_byte_offset();
        while let Some(c) = self.peek() {
            if c.is_ascii_alphabetic() {
                self.bump();
            } else {
                break;
            }
        }
        let end = self.current_byte_offset();
        self.src[start..end].to_string()
    }

    fn read_delimiter_token(&mut self) -> String {
        self.skip_ws();
        match self.peek() {
            Some('\\') => {
                let cmd = self.read_command_name();
                match cmd.as_str() {
                    "{" => "{".to_string(),
                    "}" => "}".to_string(),
                    "|" => "‖".to_string(),
                    "langle" => "⟨".to_string(),
                    "rangle" => "⟩".to_string(),
                    "lfloor" => "⌊".to_string(),
                    "rfloor" => "⌋".to_string(),
                    "lceil" => "⌈".to_string(),
                    "rceil" => "⌉".to_string(),
                    "lbrace" => "{".to_string(),
                    "rbrace" => "}".to_string(),
                    "." => String::new(),
                    other => other.to_string(),
                }
            }
            Some('.') => {
                self.bump();
                String::new()
            }
            Some(c) => {
                self.bump();
                c.to_string()
            }
            None => String::new(),
        }
    }

    fn parse_command(&mut self) -> MathExpr {
        let cmd = self.read_command_name();
        match cmd.as_str() {
            "" => MathExpr::Seq(Vec::new()),
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.parse_braced_group();
                let den = self.parse_braced_group();
                MathExpr::Frac {
                    num: Box::new(num),
                    den: Box::new(den),
                }
            }
            "sqrt" => {
                self.skip_ws();
                let index = if self.peek() == Some('[') {
                    self.bump();
                    let idx_expr = self.parse_seq(Some(']'));
                    if self.peek() == Some(']') {
                        self.bump();
                    }
                    Some(Box::new(idx_expr))
                } else {
                    None
                };
                let body = self.parse_braced_group();
                MathExpr::Sqrt {
                    index,
                    body: Box::new(body),
                }
            }
            "text" | "textrm" | "mathrm" | "mathbf" | "textbf" | "textit" | "mathit"
            | "operatorname" | "mathbb" | "mathcal" | "mathsf" | "mathtt" | "mbox" => {
                let raw = self.parse_raw_braced_string();
                let cleaned = clean_escaped_text(&raw);
                MathExpr::Text(cleaned)
            }
            "left" => {
                let left = self.read_delimiter_token();
                let body = self.parse_seq_until(None, &["\\right"]);
                if self.starts_with("\\right") {
                    self.advance_bytes("\\right".len());
                    let right = self.read_delimiter_token();
                    MathExpr::Delimited {
                        left,
                        right,
                        body: Box::new(body),
                    }
                } else {
                    MathExpr::Delimited {
                        left,
                        right: String::new(),
                        body: Box::new(body),
                    }
                }
            }
            "right" => {
                let right = self.read_delimiter_token();
                MathExpr::Operator(right)
            }
            "bar" | "overline" => {
                let body = self.parse_braced_group();
                MathExpr::Accent {
                    symbol: "¯".to_string(),
                    body: Box::new(body),
                }
            }
            "hat" | "widehat" => {
                let body = self.parse_braced_group();
                MathExpr::Accent {
                    symbol: "^".to_string(),
                    body: Box::new(body),
                }
            }
            "tilde" | "widetilde" => {
                let body = self.parse_braced_group();
                MathExpr::Accent {
                    symbol: "~".to_string(),
                    body: Box::new(body),
                }
            }
            "vec" => {
                let body = self.parse_braced_group();
                MathExpr::Accent {
                    symbol: "→".to_string(),
                    body: Box::new(body),
                }
            }
            "begin" => self.parse_environment(),
            "end" => {
                let _ = self.parse_raw_braced_string();
                MathExpr::Seq(Vec::new())
            }
            "," => MathExpr::Space(2.0),
            ":" | ";" => MathExpr::Space(3.5),
            "quad" => MathExpr::Space(8.0),
            "qquad" => MathExpr::Space(14.0),
            "!" => MathExpr::Space(0.0),
            "\\" => MathExpr::Space(4.0),
            "%" | "$" | "{" | "}" | "#" | "&" | "_" => MathExpr::Text(cmd),
            "|" => MathExpr::Operator("‖".to_string()),
            " " => MathExpr::Space(4.0),
            "limits" | "nolimits" | "displaystyle" | "textstyle" | "scriptstyle" => {
                MathExpr::Seq(Vec::new())
            }
            _ => {
                if let Some(sym) = map_latex_symbol(&cmd) {
                    MathExpr::Operator(sym.to_string())
                } else {
                    MathExpr::Text(cmd)
                }
            }
        }
    }

    fn parse_environment(&mut self) -> MathExpr {
        let env_name = self.parse_raw_braced_string();
        let end_tag = format!("\\end{{{env_name}}}");
        let (left, right) = match env_name.as_str() {
            "cases" => ("{".to_string(), String::new()),
            "pmatrix" => ("(".to_string(), ")".to_string()),
            "bmatrix" => ("[".to_string(), "]".to_string()),
            "Bmatrix" => ("{".to_string(), "}".to_string()),
            "vmatrix" => ("|".to_string(), "|".to_string()),
            "Vmatrix" => ("‖".to_string(), "‖".to_string()),
            _ => (String::new(), String::new()),
        };

        let mut rows: Vec<Vec<MathExpr>> = Vec::new();
        let mut current_row: Vec<MathExpr> = Vec::new();

        loop {
            let cell = self.parse_seq_until(None, &["&", "\\\\", &end_tag]);
            current_row.push(cell);
            if self.starts_with("&") {
                self.advance_bytes(1);
                continue;
            }
            if self.starts_with("\\\\") {
                self.advance_bytes(2);
                rows.push(current_row);
                current_row = Vec::new();
                continue;
            }
            if self.starts_with(&end_tag) {
                self.advance_bytes(end_tag.len());
                rows.push(current_row);
                break;
            }
            rows.push(current_row);
            break;
        }

        MathExpr::Matrix { left, right, rows }
    }
}

fn compact_seq(mut items: Vec<MathExpr>) -> MathExpr {
    items.retain(|it| !matches!(it, MathExpr::Seq(v) if v.is_empty()));
    if items.len() == 1 {
        items.pop().unwrap()
    } else {
        MathExpr::Seq(items)
    }
}

fn clean_escaped_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && matches!(next, '%' | '$' | '&' | '_' | '#' | '{' | '}')
        {
            out.push(next);
            chars.next();
            continue;
        }
        out.push(c);
    }
    out
}

fn is_unicode_operator_or_symbol(ch: char) -> bool {
    matches!(
        ch,
        '×' | '÷'
            | '±'
            | '∓'
            | '≈'
            | '≠'
            | '≤'
            | '≥'
            | '∑'
            | '∏'
            | '∫'
            | '√'
            | '∞'
            | '→'
            | '←'
            | '⇒'
            | '⇔'
            | '·'
            | '−'
            | '∈'
            | '∉'
            | '⊂'
            | '⊆'
            | '∪'
            | '∩'
    )
}

fn is_big_op_symbol(op: &str) -> bool {
    matches!(op, "∑" | "∏" | "∫" | "lim" | "max" | "min" | "sup" | "inf")
}

fn map_latex_symbol(cmd: &str) -> Option<&'static str> {
    match cmd {
        "times" => Some("×"),
        "cdot" => Some("·"),
        "div" => Some("÷"),
        "pm" => Some("±"),
        "mp" => Some("∓"),
        "approx" => Some("≈"),
        "sim" => Some("∼"),
        "simeq" => Some("≃"),
        "cong" => Some("≅"),
        "equiv" => Some("≡"),
        "neq" | "ne" => Some("≠"),
        "le" | "leq" => Some("≤"),
        "ge" | "geq" => Some("≥"),
        "ll" => Some("≪"),
        "gg" => Some("≫"),
        "propto" => Some("∝"),
        "infty" => Some("∞"),
        "partial" => Some("∂"),
        "nabla" => Some("∇"),
        "to" | "rightarrow" => Some("→"),
        "leftarrow" => Some("←"),
        "leftrightarrow" => Some("↔"),
        "Rightarrow" | "implies" => Some("⇒"),
        "Leftarrow" => Some("⇐"),
        "Leftrightarrow" | "iff" => Some("⇔"),
        "mapsto" => Some("↦"),
        "in" => Some("∈"),
        "notin" => Some("∉"),
        "ni" => Some("∋"),
        "subset" => Some("⊂"),
        "subseteq" => Some("⊆"),
        "supset" => Some("⊃"),
        "supseteq" => Some("⊇"),
        "cup" => Some("∪"),
        "cap" => Some("∩"),
        "emptyset" | "varnothing" => Some("∅"),
        "forall" => Some("∀"),
        "exists" => Some("∃"),
        "neg" | "lnot" => Some("¬"),
        "land" | "wedge" => Some("∧"),
        "lor" | "vee" => Some("∨"),
        "oplus" => Some("⊕"),
        "otimes" => Some("⊗"),
        "ldots" | "cdots" | "dots" => Some("…"),
        "vdots" => Some("⋮"),
        "ddots" => Some("⋱"),
        "sum" => Some("∑"),
        "prod" => Some("∏"),
        "int" => Some("∫"),
        "oint" => Some("∮"),
        "lim" => Some("lim"),
        "max" => Some("max"),
        "min" => Some("min"),
        "sup" => Some("sup"),
        "inf" => Some("inf"),
        "angle" => Some("∠"),
        "perp" => Some("⊥"),
        "parallel" => Some("∥"),
        "degree" => Some("°"),
        "prime" => Some("′"),
        // 希腊字母
        "alpha" => Some("α"),
        "beta" => Some("β"),
        "gamma" => Some("γ"),
        "delta" => Some("δ"),
        "epsilon" | "varepsilon" => Some("ε"),
        "zeta" => Some("ζ"),
        "eta" => Some("η"),
        "theta" | "vartheta" => Some("θ"),
        "iota" => Some("ι"),
        "kappa" => Some("κ"),
        "lambda" => Some("λ"),
        "mu" => Some("μ"),
        "nu" => Some("ν"),
        "xi" => Some("ξ"),
        "pi" | "varpi" => Some("π"),
        "rho" | "varrho" => Some("ρ"),
        "sigma" | "varsigma" => Some("σ"),
        "tau" => Some("τ"),
        "upsilon" => Some("υ"),
        "phi" | "varphi" => Some("φ"),
        "chi" => Some("χ"),
        "psi" => Some("ψ"),
        "omega" => Some("ω"),
        "Gamma" => Some("Γ"),
        "Delta" => Some("Δ"),
        "Theta" => Some("Θ"),
        "Lambda" => Some("Λ"),
        "Xi" => Some("Ξ"),
        "Pi" => Some("Π"),
        "Sigma" => Some("Σ"),
        "Upsilon" => Some("Υ"),
        "Phi" => Some("Φ"),
        "Psi" => Some("Ψ"),
        "Omega" => Some("Ω"),
        _ => None,
    }
}

fn superscript_unicode(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len() * 2);
    for ch in s.chars() {
        let mapped = match ch {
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
            't' => 'ᵗ',
            _ => return None,
        };
        out.push(mapped);
    }
    Some(out)
}

fn subscript_unicode(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len() * 2);
    for ch in s.chars() {
        let mapped = match ch {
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
            'o' => 'ₒ',
            'x' => 'ₓ',
            'i' => 'ᵢ',
            'j' => 'ⱼ',
            'k' => 'ₖ',
            'm' => 'ₘ',
            'n' => 'ₙ',
            'p' => 'ₚ',
            'r' => 'ᵣ',
            's' => 'ₛ',
            't' => 'ₜ',
            _ => return None,
        };
        out.push(mapped);
    }
    Some(out)
}

fn is_atomic_for_slash(expr: &MathExpr) -> bool {
    matches!(
        expr,
        MathExpr::Text(_) | MathExpr::Ident(_) | MathExpr::Number(_) | MathExpr::Delimited { .. }
    )
}

fn format_expr_unicode(expr: &MathExpr, out: &mut String) {
    match expr {
        MathExpr::Seq(items) => {
            for (idx, item) in items.iter().enumerate() {
                if idx > 0
                    && matches!(
                        items[idx - 1],
                        MathExpr::Text(_) | MathExpr::Ident(_) | MathExpr::Number(_)
                    )
                    && matches!(item, MathExpr::Text(_) | MathExpr::Ident(_))
                {
                    out.push(' ');
                }
                format_expr_unicode(item, out);
            }
        }
        MathExpr::Text(t) => out.push_str(t),
        MathExpr::Ident(id) => out.push_str(id),
        MathExpr::Number(num) => out.push_str(num),
        MathExpr::Operator(op) => {
            if matches!(
                op.as_str(),
                "=" | "+"
                    | "−"
                    | "×"
                    | "÷"
                    | "≈"
                    | "≠"
                    | "≤"
                    | "≥"
                    | "→"
                    | "⇒"
                    | "⇔"
                    | "<"
                    | ">"
            ) {
                out.push(' ');
                out.push_str(op);
                out.push(' ');
            } else if op == "," || op == ";" {
                out.push_str(op);
                out.push(' ');
            } else {
                out.push_str(op);
            }
        }
        MathExpr::Frac { num, den } => {
            if is_atomic_for_slash(num) {
                format_expr_unicode(num, out);
            } else {
                out.push('(');
                format_expr_unicode(num, out);
                out.push(')');
            }
            out.push_str(" / ");
            if is_atomic_for_slash(den) {
                format_expr_unicode(den, out);
            } else {
                out.push('(');
                format_expr_unicode(den, out);
                out.push(')');
            }
        }
        MathExpr::SupSub { base, sup, sub } => {
            format_expr_unicode(base, out);
            if let Some(sub_expr) = sub {
                let mut sub_str = String::new();
                format_expr_unicode(sub_expr, &mut sub_str);
                let trimmed = sub_str.trim();
                if let Some(uni) = subscript_unicode(trimmed) {
                    out.push_str(&uni);
                } else {
                    out.push('_');
                    if trimmed.chars().count() > 1 {
                        out.push('(');
                        out.push_str(trimmed);
                        out.push(')');
                    } else {
                        out.push_str(trimmed);
                    }
                }
            }
            if let Some(sup_expr) = sup {
                let mut sup_str = String::new();
                format_expr_unicode(sup_expr, &mut sup_str);
                let trimmed = sup_str.trim();
                if let Some(uni) = superscript_unicode(trimmed) {
                    out.push_str(&uni);
                } else {
                    out.push('^');
                    if trimmed.chars().count() > 1 {
                        out.push('(');
                        out.push_str(trimmed);
                        out.push(')');
                    } else {
                        out.push_str(trimmed);
                    }
                }
            }
        }
        MathExpr::Delimited { left, right, body } => {
            out.push_str(left);
            format_expr_unicode(body, out);
            out.push_str(right);
        }
        MathExpr::Sqrt { index, body } => {
            if let Some(idx) = index {
                let mut idx_str = String::new();
                format_expr_unicode(idx, &mut idx_str);
                if let Some(uni) = superscript_unicode(idx_str.trim()) {
                    out.push_str(&uni);
                } else {
                    out.push_str(idx_str.trim());
                }
            }
            out.push('√');
            out.push('(');
            format_expr_unicode(body, out);
            out.push(')');
        }
        MathExpr::Accent { symbol, body } => {
            format_expr_unicode(body, out);
            if symbol == "¯" {
                out.push('\u{0304}');
            } else if symbol == "^" {
                out.push('\u{0302}');
            } else if symbol == "~" {
                out.push('\u{0303}');
            }
        }
        MathExpr::BigOp { symbol, sub, sup } => {
            out.push_str(symbol);
            if let Some(s) = sub {
                out.push('_');
                out.push('(');
                format_expr_unicode(s, out);
                out.push(')');
            }
            if let Some(s) = sup {
                out.push('^');
                out.push('(');
                format_expr_unicode(s, out);
                out.push(')');
            }
            out.push(' ');
        }
        MathExpr::Matrix { left, right, rows } => {
            out.push_str(left);
            for (r_idx, row) in rows.iter().enumerate() {
                if r_idx > 0 {
                    out.push_str("; ");
                }
                for (c_idx, cell) in row.iter().enumerate() {
                    if c_idx > 0 {
                        out.push_str(", ");
                    }
                    format_expr_unicode(cell, out);
                }
            }
            out.push_str(right);
        }
        MathExpr::Space(w) => {
            if *w >= 1.5 {
                out.push(' ');
            }
        }
    }
}

#[derive(Debug, Clone)]
struct ParsedMathData {
    scroll_id: u64,
    expr: MathExpr,
}

fn contains_tall_construct(expr: &MathExpr) -> bool {
    match expr {
        MathExpr::Frac { .. } | MathExpr::BigOp { .. } | MathExpr::Matrix { .. } => true,
        MathExpr::Seq(items) => items.iter().any(contains_tall_construct),
        MathExpr::SupSub { base, sup, sub } => {
            contains_tall_construct(base)
                || sup.as_deref().is_some_and(contains_tall_construct)
                || sub.as_deref().is_some_and(contains_tall_construct)
        }
        MathExpr::Delimited { body, .. }
        | MathExpr::Sqrt { body, .. }
        | MathExpr::Accent { body, .. } => contains_tall_construct(body),
        _ => false,
    }
}

fn expr_depth_score(expr: &MathExpr) -> usize {
    match expr {
        MathExpr::Frac { num, den } => 1 + expr_depth_score(num).max(expr_depth_score(den)),
        MathExpr::Matrix { rows, .. } => rows.len().max(1),
        MathExpr::BigOp { .. } => 1,
        MathExpr::Seq(items) => items.iter().map(expr_depth_score).max().unwrap_or(0),
        MathExpr::Delimited { body, .. }
        | MathExpr::Sqrt { body, .. }
        | MathExpr::Accent { body, .. } => expr_depth_score(body),
        MathExpr::SupSub { base, .. } => expr_depth_score(base),
        _ => 0,
    }
}

fn render_math_expr(expr: &MathExpr, font_px: f32, display: bool) -> AnyElement {
    let script_px = (font_px * 0.72).max(9.5);
    match expr {
        MathExpr::Seq(items) => {
            let mut row = div().flex().items_center().gap(px(1.5));
            for (idx, item) in items.iter().enumerate() {
                if idx > 0
                    && matches!(
                        items[idx - 1],
                        MathExpr::Text(_) | MathExpr::Ident(_) | MathExpr::Number(_)
                    )
                    && matches!(item, MathExpr::Text(_) | MathExpr::Ident(_))
                {
                    row = row.child(div().w(px(2.5)));
                }
                row = row.child(render_math_expr(item, font_px, display));
            }
            row.into_any_element()
        }
        MathExpr::Text(t) => div()
            .text_size(px(font_px))
            .line_height(px(font_px * 1.25))
            .text_color(theme::text_primary())
            .whitespace_nowrap()
            .child(t.clone())
            .into_any_element(),
        MathExpr::Ident(id) => div()
            .text_size(px(font_px))
            .line_height(px(font_px * 1.25))
            .font_family(theme::mono_font())
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::text_primary())
            .whitespace_nowrap()
            .child(id.clone())
            .into_any_element(),
        MathExpr::Number(num) => div()
            .text_size(px(font_px))
            .line_height(px(font_px * 1.25))
            .font_family(theme::mono_font())
            .text_color(theme::text_primary())
            .whitespace_nowrap()
            .child(num.clone())
            .into_any_element(),
        MathExpr::Operator(op) => {
            let needs_wide_pad = matches!(
                op.as_str(),
                "=" | "+"
                    | "−"
                    | "×"
                    | "÷"
                    | "≈"
                    | "≠"
                    | "≤"
                    | "≥"
                    | "→"
                    | "⇒"
                    | "⇔"
                    | "<"
                    | ">"
            );
            let mut el = div()
                .text_size(px(font_px))
                .line_height(px(font_px * 1.25))
                .text_color(theme::text_secondary())
                .whitespace_nowrap()
                .child(op.clone());
            if needs_wide_pad {
                el = el.px(px(if display { 4.5 } else { 2.5 }));
            } else if op == "," || op == ";" {
                el = el.pr(px(3.0));
            }
            el.into_any_element()
        }
        MathExpr::Frac { num, den } => {
            let sub_font = (font_px * 0.84).max(10.0);
            div()
                .mx(px(if display { 3.5 } else { 2.0 }))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .px(px(3.0))
                        .pb(px(1.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_math_expr(num, sub_font, false)),
                )
                .child(div().w_full().h(px(1.0)).bg(theme::text_primary()))
                .child(
                    div()
                        .px(px(3.0))
                        .pt(px(1.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(render_math_expr(den, sub_font, false)),
                )
                .into_any_element()
        }
        MathExpr::SupSub { base, sup, sub } => {
            let mut row = div()
                .flex()
                .items_center()
                .child(render_math_expr(base, font_px, display));
            if sup.is_some() || sub.is_some() {
                let mut scripts = div().pl(px(1.0)).flex().flex_col().justify_between();
                if let Some(s) = sup {
                    scripts = scripts.child(
                        div()
                            .pb(px(2.0))
                            .flex()
                            .items_start()
                            .child(render_math_expr(s, script_px, false)),
                    );
                } else {
                    scripts = scripts.child(div().h(px(script_px * 0.65)));
                }
                if let Some(s) = sub {
                    scripts = scripts.child(
                        div()
                            .pt(px(2.0))
                            .flex()
                            .items_end()
                            .child(render_math_expr(s, script_px, false)),
                    );
                } else {
                    scripts = scripts.child(div().h(px(script_px * 0.65)));
                }
                row = row.child(scripts);
            }
            row.into_any_element()
        }
        MathExpr::Delimited { left, right, body } => {
            let tall = contains_tall_construct(body);
            let depth = expr_depth_score(body);
            let paren_px = if tall {
                (font_px * (1.55 + 0.3 * (depth.min(2) as f32))).min(30.0)
            } else {
                font_px
            };
            let mut row = div().flex().items_center();
            if !left.is_empty() {
                row = row.child(
                    div()
                        .pr(px(1.5))
                        .text_size(px(paren_px))
                        .line_height(px(paren_px * 1.02))
                        .font_weight(FontWeight::LIGHT)
                        .text_color(theme::text_secondary())
                        .whitespace_nowrap()
                        .child(left.clone()),
                );
            }
            row = row.child(render_math_expr(body, font_px, display));
            if !right.is_empty() {
                row = row.child(
                    div()
                        .pl(px(1.5))
                        .text_size(px(paren_px))
                        .line_height(px(paren_px * 1.02))
                        .font_weight(FontWeight::LIGHT)
                        .text_color(theme::text_secondary())
                        .whitespace_nowrap()
                        .child(right.clone()),
                );
            }
            row.into_any_element()
        }
        MathExpr::Sqrt { index, body } => {
            let mut row = div().mx(px(1.5)).flex().items_stretch();
            if let Some(idx) = index {
                row = row.child(
                    div()
                        .pr(px(1.0))
                        .pt(px(1.0))
                        .flex()
                        .items_start()
                        .child(render_math_expr(idx, script_px, false)),
                );
            }
            row = row
                .child(
                    div()
                        .pr(px(1.0))
                        .flex()
                        .items_center()
                        .text_size(px(font_px * 1.15))
                        .text_color(theme::text_primary())
                        .child("√"),
                )
                .child(
                    div()
                        .border_t_1()
                        .border_color(theme::text_primary())
                        .pt(px(1.5))
                        .px(px(2.5))
                        .flex()
                        .items_center()
                        .child(render_math_expr(body, font_px, display)),
                );
            row.into_any_element()
        }
        MathExpr::Accent { symbol, body } => {
            let mut col = div().flex().flex_col().items_center().justify_center();
            col = col.child(
                div()
                    .text_size(px(script_px))
                    .line_height(px(script_px * 0.9))
                    .text_color(theme::text_secondary())
                    .child(symbol.clone()),
            );
            col = col.child(render_math_expr(body, font_px, display));
            col.into_any_element()
        }
        MathExpr::BigOp { symbol, sub, sup } => {
            let op_px = if display {
                font_px * 1.35
            } else {
                font_px * 1.1
            };
            if display {
                let mut col = div().mx(px(3.0)).flex().flex_col().items_center();
                if let Some(s) = sup {
                    col = col.child(render_math_expr(s, script_px, false));
                }
                col = col.child(
                    div()
                        .text_size(px(op_px))
                        .line_height(px(op_px * 1.05))
                        .text_color(theme::text_primary())
                        .child(symbol.clone()),
                );
                if let Some(s) = sub {
                    col = col.child(render_math_expr(s, script_px, false));
                }
                col.into_any_element()
            } else {
                let mut row = div().mx(px(2.0)).flex().items_center().child(
                    div()
                        .text_size(px(op_px))
                        .text_color(theme::text_primary())
                        .child(symbol.clone()),
                );
                if sup.is_some() || sub.is_some() {
                    let mut col = div().pl(px(1.5)).flex().flex_col();
                    if let Some(s) = sup {
                        col = col.child(render_math_expr(s, script_px, false));
                    }
                    if let Some(s) = sub {
                        col = col.child(render_math_expr(s, script_px, false));
                    }
                    row = row.child(col);
                }
                row.into_any_element()
            }
        }
        MathExpr::Matrix { left, right, rows } => {
            let mut col = div().flex().flex_col().gap(px(3.0));
            for row in rows {
                let mut r_el = div().flex().items_center().gap(px(8.0));
                for cell in row {
                    r_el = r_el.child(render_math_expr(cell, font_px * 0.92, false));
                }
                col = col.child(r_el);
            }
            let paren_px = (font_px * (1.2 + 0.45 * (rows.len().min(4) as f32))).min(36.0);
            let mut outer = div().flex().items_center();
            if !left.is_empty() {
                outer = outer.child(
                    div()
                        .pr(px(2.5))
                        .text_size(px(paren_px))
                        .font_weight(FontWeight::LIGHT)
                        .text_color(theme::text_secondary())
                        .child(left.clone()),
                );
            }
            outer = outer.child(col);
            if !right.is_empty() {
                outer = outer.child(
                    div()
                        .pl(px(2.5))
                        .text_size(px(paren_px))
                        .font_weight(FontWeight::LIGHT)
                        .text_color(theme::text_secondary())
                        .child(right.clone()),
                );
            }
            outer.into_any_element()
        }
        MathExpr::Space(w) => div().w(px(*w)).into_any_element(),
    }
}

pub struct BlockMathPlugin;

impl MarkdownPlugin for BlockMathPlugin {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "folio-block-math"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::Math(math) = node else {
            return None;
        };
        let expr = parse_latex_math(&math.value);
        let plain = format_latex_plain_unicode(&math.value);

        let mut hasher = DefaultHasher::new();
        math.value.hash(&mut hasher);
        math.position
            .as_ref()
            .map(|p| p.start.offset)
            .unwrap_or(cx.offset())
            .hash(&mut hasher);

        let parsed = ParsedMathData {
            scroll_id: hasher.finish(),
            expr,
        };
        let mut md = MarkdownNode::new(self.name(), parsed).text(plain);
        if let Some(src) = cx.node_source(node) {
            md = md.markdown(src.to_string());
        } else {
            md = md.markdown(format!("$$\n{}\n$$", math.value));
        }
        Some(md)
    }

    fn render(&self, node: &MarkdownNode, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Some(data) = node.data::<ParsedMathData>() else {
            return div().into_any_element();
        };
        let content = render_math_expr(&data.expr, 13.5, true);
        let track = div()
            .min_w_full()
            .px_4()
            .py_2p5()
            .pb(px(theme::SCROLLBAR_GUTTER_PX))
            .flex()
            .items_center()
            .justify_center()
            .child(content);

        div()
            .w_full()
            .min_w_0()
            .my_1p5()
            .rounded_md()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_subtle())
            .overflow_hidden()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_x_scrollbar()
                    .id(("md-math-x", data.scroll_id))
                    .child(track),
            )
            .into_any_element()
    }
}

pub struct InlineMathPlugin;

impl MarkdownPlugin for InlineMathPlugin {
    fn is_block(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "folio-inline-math"
    }

    fn parse(
        &self,
        node: &markdown_ast::Node,
        cx: &MarkdownParseContext<'_>,
    ) -> Option<MarkdownNode> {
        let markdown_ast::Node::InlineMath(math) = node else {
            return None;
        };
        let expr = parse_latex_math(&math.value);
        let plain = format_latex_plain_unicode(&math.value);
        let parsed = ParsedMathData { scroll_id: 0, expr };
        let mut md = MarkdownNode::new(self.name(), parsed).text(plain);
        if let Some(src) = cx.node_source(node) {
            md = md.markdown(src.to_string());
        } else {
            md = md.markdown(format!("${}$", math.value));
        }
        Some(md)
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<InlineElement> {
        let data = node.data::<ParsedMathData>()?;
        let base_px: f32 = context.font_size().into();
        let line_px: f32 = context.line_height().into();
        let tall = contains_tall_construct(&data.expr);

        let pill = div()
            .px(px(3.0))
            .py(px(if tall { 1.5 } else { 0.5 }))
            .mx(px(1.0))
            .rounded_sm()
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .child(render_math_expr(
                &data.expr,
                if tall {
                    (base_px * 0.92).max(11.0)
                } else {
                    base_px
                },
                false,
            ));

        let mut inline_el = InlineElement::new(pill);
        if !tall {
            inline_el = inline_el.with_baseline(px((line_px * 0.78).max(base_px)));
        }
        Some(inline_el)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fcfe_formula_and_formats_unicode() {
        let raw = r"\text{FCFE} = \text{净利润} \times \left(1 - \frac{g}{ROE}\right)";
        let ast = parse_latex_math(raw);
        let plain = format_latex_plain_unicode(raw);

        assert!(plain.contains("FCFE = 净利润 × (1"));
        assert!(plain.contains("g / ROE"));
        assert!(!plain.contains("\\text"));
        assert!(!plain.contains("\\frac"));
        assert!(!plain.contains("\\left"));

        let MathExpr::Seq(items) = ast else {
            panic!("expected sequence AST");
        };
        assert!(matches!(&items[0], MathExpr::Text(t) if t == "FCFE"));
        assert!(matches!(&items[2], MathExpr::Text(t) if t == "净利润"));
        let has_delimited_frac = items.iter().any(|it| match it {
            MathExpr::Delimited { left, right, body } => {
                left == "(" && right == ")" && contains_tall_construct(body)
            }
            _ => false,
        });
        assert!(has_delimited_frac);
    }

    #[test]
    fn parses_npv_sqrt_and_greek_symbols() {
        let npv = r"\text{NPV} = \sum_{t=1}^{n} \frac{CF_t}{(1+r)^t}";
        let ast = parse_latex_math(npv);
        assert!(contains_tall_construct(&ast));
        let plain = format_latex_plain_unicode(npv);
        assert!(plain.contains("∑"));
        assert!(plain.contains("NPV ="));

        let vol = r"\sqrt{252} \cdot \sigma";
        let vol_plain = format_latex_plain_unicode(vol);
        assert_eq!(vol_plain, "√(252)·σ");

        let capm = r"r_e = r_f + \beta (r_m - r_f)";
        let capm_plain = format_latex_plain_unicode(capm);
        assert!(capm_plain.contains("β"));
        assert!(capm_plain.contains("rₑ"));
        assert!(capm_plain.contains("r_f"));
    }
}
