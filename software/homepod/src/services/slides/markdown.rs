//! Small Markdown parser that turns a cheat sheet into blocks for the screen.

use super::*;

/// Inline Markdown to plain text: `**bold**`, `__bold__`, `` `code` `` lose their marks, links keep their
/// text, images their alt text, `<br>` becomes a space, `\|` a pipe.
pub fn clean_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' if next.is_some_and(|n| "\\`*_[]()#+-.!|<>".contains(n)) => {
                out.push(next.unwrap_or(c));
                i += 2;
                continue;
            }
            '*' | '_' if next == Some(c) => {
                i += 2;
                continue;
            }
            '`' => {
                i += 1;
                continue;
            }
            '!' if next == Some('[') => {
                i += 1;
                continue;
            }
            '[' => {
                // [text](url) -> text
                if let Some(close) = chars[i + 1..]
                    .iter()
                    .position(|&ch| ch == ']')
                    .map(|p| p + i + 1)
                {
                    if chars.get(close + 1) == Some(&'(') {
                        if let Some(end) = chars[close + 2..]
                            .iter()
                            .position(|&ch| ch == ')')
                            .map(|p| p + close + 2)
                        {
                            out.extend(&chars[i + 1..close]);
                            i = end + 1;
                            continue;
                        }
                    }
                }
            }
            '<' => {
                let rest: String = chars[i..]
                    .iter()
                    .take(6)
                    .collect::<String>()
                    .to_ascii_lowercase();
                if let Some(tag) = ["<br/>", "<br />", "<br>"]
                    .iter()
                    .find(|t| rest.starts_with(*t))
                {
                    out.push(' ');
                    i += tag.len();
                    continue;
                }
            }
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

pub(super) fn table_cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    // Split on pipes that are not escaped.
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut prev = ' ';
    for c in t.chars() {
        if c == '|' && prev != '\\' {
            cells.push(clean_inline(&cur));
            cur.clear();
        } else {
            cur.push(c);
        }
        prev = c;
    }
    cells.push(clean_inline(&cur));
    cells
}

pub(super) fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.contains('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Rows as monospace text: columns padded to the same width, a dashed line under the header.
pub(super) fn format_table(rows: &[Vec<String>]) -> String {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0usize; cols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let line = |row: &Vec<String>| {
        let mut s = String::new();
        for (i, w) in widths.iter().enumerate() {
            let cell = row.get(i).map(String::as_str).unwrap_or("");
            s.push_str(cell);
            if i + 1 < cols {
                s.push_str(&" ".repeat(w - cell.chars().count() + 2));
            }
        }
        s.trim_end().to_owned()
    };
    let mut out = Vec::with_capacity(rows.len() + 1);
    for (i, row) in rows.iter().enumerate() {
        out.push(line(row));
        if i == 0 && rows.len() > 1 {
            let total = widths.iter().sum::<usize>() + 2 * cols.saturating_sub(1);
            out.push("-".repeat(total));
        }
    }
    out.join("\n")
}

/// List marker of a line: (indent depth, marker text, rest).
pub(super) fn list_item(line: &str) -> Option<(u8, String, String)> {
    let indent = line.len() - line.trim_start().len();
    let t = line.trim_start();
    let depth = (indent / 2).min(4) as u8;
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(m) {
            return Some((depth, "•".into(), rest.to_owned()));
        }
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && digits.len() <= 3 {
        let rest = &t[digits.len()..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((depth, format!("{digits}."), r.to_owned()));
        }
    }
    None
}

/// Block-level Markdown: headings (levels above 3 count as 3), paragraphs, bullet and numbered
/// lists (nested by indent), fenced code, pipe tables (as aligned monospace text), rules and quotes.
pub fn parse_markdown(text: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<MdBlock> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<MdBlock>| {
        if !para.is_empty() {
            out.push(MdBlock::new(
                MdKind::Paragraph,
                clean_inline(&para.join(" ")),
            ));
            para.clear();
        }
    };
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i].trim_end();
        let t = raw.trim_start();
        // Fenced code
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut para, &mut out);
            let fence = &t[..3];
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with(fence) {
                code.push(lines[i].trim_end().replace('\t', "    "));
                i += 1;
            }
            out.push(MdBlock::new(MdKind::Code, code.join("\n")));
            i += 1;
            continue;
        }
        if t.is_empty() {
            flush(&mut para, &mut out);
            i += 1;
            continue;
        }
        // Heading
        let hashes = t.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
            flush(&mut para, &mut out);
            let mut b = MdBlock::new(
                MdKind::Heading,
                clean_inline(t[hashes..].trim().trim_end_matches('#')),
            );
            b.level = hashes.min(3) as u8;
            out.push(b);
            i += 1;
            continue;
        }
        // Table: a pipe row followed by a separator row
        if t.starts_with('|') && i + 1 < lines.len() && is_table_separator(lines[i + 1]) {
            flush(&mut para, &mut out);
            let mut rows = vec![table_cells(t)];
            i += 2;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(table_cells(lines[i]));
                i += 1;
            }
            out.push(MdBlock::new(MdKind::Table, format_table(&rows)));
            continue;
        }
        if is_rule(t) && para.is_empty() {
            out.push(MdBlock::new(MdKind::Rule, ""));
            i += 1;
            continue;
        }
        if let Some(q) = t.strip_prefix('>') {
            flush(&mut para, &mut out);
            let q = clean_inline(q);
            match out.last_mut() {
                Some(b)
                    if b.kind == MdKind::Quote
                        && i > 0
                        && lines[i - 1].trim_start().starts_with('>') =>
                {
                    b.text.push(' ');
                    b.text.push_str(&q);
                }
                _ => out.push(MdBlock::new(MdKind::Quote, q)),
            }
            i += 1;
            continue;
        }
        if let Some((depth, marker, rest)) = list_item(raw) {
            flush(&mut para, &mut out);
            let kind = if marker == "•" {
                MdKind::Bullet
            } else {
                MdKind::Numbered
            };
            out.push(MdBlock {
                kind,
                text: clean_inline(&rest),
                level: depth,
                marker,
            });
            i += 1;
            continue;
        }
        // An indented line right after a list item continues it.
        let indented = raw.len() - t.len() >= 2;
        if indented && para.is_empty() {
            if let Some(b) = out
                .last_mut()
                .filter(|b| matches!(b.kind, MdKind::Bullet | MdKind::Numbered))
            {
                b.text.push(' ');
                b.text.push_str(&clean_inline(t));
                i += 1;
                continue;
            }
        }
        para.push(t.to_owned());
        i += 1;
    }
    flush(&mut para, &mut out);
    out
}
