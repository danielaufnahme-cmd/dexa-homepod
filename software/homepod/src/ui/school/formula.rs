//! Readable formulas: turns TeX-like text into Unicode with super- and subscripts.

/// LaTeX command (without the backslash) → what is shown. Unknown commands keep their name (`\sin` → `sin`).
fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" => "π",
        "rho" => "ρ",
        "sigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "int" => "∫",
        "sum" => "∑",
        "prod" => "∏",
        "cdot" => "·",
        "times" => "×",
        "div" => "÷",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "propto" => "∝",
        "pm" => "±",
        "mp" => "∓",
        "infty" => "∞",
        "rightarrow" | "to" => "→",
        "leftarrow" => "←",
        "Rightarrow" => "⇒",
        "leftrightarrow" => "↔",
        "partial" => "∂",
        "nabla" => "∇",
        "circ" | "degree" => "°",
        "in" => "∈",
        "hbar" => "ħ",
        "ldots" | "cdots" | "dots" => "…",
        "quad" | "qquad" => "  ",
        "left" | "right" | "displaystyle" | "limits" | "big" | "Big" => "",
        _ => return None,
    })
}

/// Superscript and subscript glyphs. Only the ones the bundled mono font draws; anything else stays `^(…)` / `_(…)`.
fn raised(c: char) -> Option<char> {
    Some(match c {
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        _ => return None,
    })
}

fn lowered(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' => char::from_u32('₀' as u32 + (c as u32 - '0' as u32))?,
        'x' => 'ₓ',
        _ => return None,
    })
}

/// One argument after `^`, `_` or a command: a `{…}` group or a single character / command. Returns it converted.
fn take_arg(chars: &[char], i: &mut usize) -> String {
    while *i < chars.len() && chars[*i] == ' ' {
        *i += 1;
    }
    if *i >= chars.len() {
        return String::new();
    }
    match chars[*i] {
        '{' => {
            let mut depth = 0usize;
            let start = *i + 1;
            let mut end = chars.len();
            for (k, &c) in chars.iter().enumerate().skip(*i) {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = k;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            *i = (end + 1).min(chars.len());
            convert(&chars[start..end.max(start)])
        }
        '\\' => {
            let start = *i;
            *i += 1;
            while *i < chars.len() && chars[*i].is_ascii_alphabetic() {
                *i += 1;
            }
            if *i == start + 1 && *i < chars.len() {
                *i += 1;
            }
            convert(&chars[start..*i])
        }
        c => {
            *i += 1;
            c.to_string()
        }
    }
}

/// `^arg` / `_arg` as small glyphs when every character has one, else in brackets.
fn script(arg: &str, mark: char, map: fn(char) -> Option<char>) -> String {
    if !arg.is_empty() && arg.chars().all(|c| map(c).is_some()) {
        return arg.chars().filter_map(map).collect();
    }
    if arg.chars().count() <= 1 {
        format!("{mark}{arg}")
    } else {
        format!("{mark}({arg})")
    }
}

fn convert(chars: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '$' => i += 1,
            '{' | '}' => i += 1,
            '^' => {
                i += 1;
                let arg = take_arg(chars, &mut i);
                out.push_str(&script(&arg, '^', raised));
            }
            '_' => {
                i += 1;
                let arg = take_arg(chars, &mut i);
                out.push_str(&script(&arg, '_', lowered));
            }
            '\\' => {
                i += 1;
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if i == start {
                    // `\,` `\;` `\!` `\ ` are spacing, `\\` a line break, `\{` `\%` … the character itself.
                    if let Some(&n) = chars.get(i) {
                        i += 1;
                        match n {
                            ',' | ';' | ':' | ' ' | '\\' => out.push(' '),
                            '!' => {}
                            other => out.push(other),
                        }
                    }
                    continue;
                }
                let name: String = chars[start..i].iter().collect();
                match name.as_str() {
                    "frac" | "dfrac" | "tfrac" => {
                        let a = take_arg(chars, &mut i);
                        let b = take_arg(chars, &mut i);
                        out.push_str(&format!("({a})/({b})"));
                    }
                    "sqrt" => {
                        // `\sqrt[3]{x}`: the root index in front.
                        if chars.get(i) == Some(&'[') {
                            let close = chars[i..]
                                .iter()
                                .position(|&c| c == ']')
                                .map(|p| i + p)
                                .unwrap_or(chars.len());
                            let idx: String = chars[i + 1..close].iter().collect();
                            i = (close + 1).min(chars.len());
                            out.push_str(script(&idx, '^', raised).trim_start_matches('^'));
                        }
                        let a = take_arg(chars, &mut i);
                        out.push_str(&format!("√({a})"));
                    }
                    "text" | "mathrm" | "mathbf" | "mathit" | "textbf" | "vec" | "hat" | "bar"
                    | "overline" | "operatorname" => {
                        let a = take_arg(chars, &mut i);
                        out.push_str(&a);
                    }
                    _ => match symbol(&name) {
                        Some(s) => out.push_str(s),
                        None => out.push_str(&name),
                    },
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Common LaTeX as readable Unicode: `\frac{a}{b}` → `(a)/(b)`, `x^2` → `x²`, `v_1` → `v₁`, `\alpha` → `α`,
/// `\sqrt{x}` → `√(x)`; `$`, `\left` and `\right` are dropped.
pub fn pretty_formula(latex: &str) -> String {
    let chars: Vec<char> = latex.chars().collect();
    let raw = convert(&chars);
    // One space between words, none at the ends or inside brackets.
    let mut out = String::with_capacity(raw.len());
    let mut last_space = true;
    for c in raw.chars() {
        if c == ' ' || c == '\t' {
            if !last_space {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(c);
            last_space = c == '\n';
        }
    }
    out.trim().replace("( ", "(").replace(" )", ")")
}

/// Plain text with inline `$…$` (or `\(…\)`) formulas made readable. A lone `$` (a price) stays.
pub fn pretty_inline(text: &str) -> String {
    let text = text
        .replace("\\(", "$")
        .replace("\\)", "$")
        .replace("$$", "$");
    if !text.contains('$') {
        return text;
    }
    let parts: Vec<&str> = text.split('$').collect();
    // An odd number of `$` means one of them is not a delimiter: leave the text alone.
    if parts.len().is_multiple_of(2) {
        return text;
    }
    parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i % 2 == 1 {
                pretty_formula(p)
            } else {
                (*p).to_string()
            }
        })
        .collect()
}
