//! Citations: APA, IEEE and BibTeX output, ISBN checks and Open Library parsing.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Citation {
    /// "First Last" or "Last, First".
    pub authors: Vec<String>,
    pub title: String,
    pub year: String,
    pub publisher: String,
    pub isbn: String,
}

pub(super) fn split_name(name: &str) -> (String, String) {
    let name = name.trim();
    if let Some((last, first)) = name.split_once(',') {
        return (last.trim().to_owned(), first.trim().to_owned());
    }
    match name.rsplit_once(' ') {
        Some((first, last)) => (last.trim().to_owned(), first.trim().to_owned()),
        None => (name.to_owned(), String::new()),
    }
}

pub(super) fn initials(first: &str) -> String {
    first
        .split([' ', '-'])
        .filter_map(|w| w.chars().next())
        .map(|c| format!("{}.", c.to_uppercase()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// APA 7 style book reference.
pub fn apa(c: &Citation) -> String {
    let names: Vec<String> = c
        .authors
        .iter()
        .map(|a| {
            let (last, first) = split_name(a);
            if first.is_empty() {
                last
            } else {
                format!("{last}, {}", initials(&first))
            }
        })
        .collect();
    let authors = match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{}, & {}", names[0], names[1]),
        _ => format!(
            "{}, & {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
    };
    let mut s = String::new();
    if !authors.is_empty() {
        s.push_str(&authors);
        s.push(' ');
    }
    s.push_str(&format!(
        "({}). {}.",
        if c.year.is_empty() { "n.d." } else { &c.year },
        c.title.trim_end_matches('.')
    ));
    if !c.publisher.is_empty() {
        s.push_str(&format!(" {}.", c.publisher.trim_end_matches('.')));
    }
    s
}

/// IEEE style book reference.
pub fn ieee(c: &Citation) -> String {
    let names: Vec<String> = c
        .authors
        .iter()
        .map(|a| {
            let (last, first) = split_name(a);
            if first.is_empty() {
                last
            } else {
                format!("{} {last}", initials(&first))
            }
        })
        .collect();
    let authors = match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{} and {}", names[0], names[1]),
        3..=6 => format!(
            "{}, and {}",
            names[..names.len() - 1].join(", "),
            names[names.len() - 1]
        ),
        _ => format!("{} et al.", names[0]),
    };
    let mut s = String::new();
    if !authors.is_empty() {
        s.push_str(&authors);
        s.push_str(", ");
    }
    s.push_str(c.title.trim_end_matches('.'));
    s.push('.');
    match (c.publisher.is_empty(), c.year.is_empty()) {
        (false, false) => s.push_str(&format!(
            " {}, {}.",
            c.publisher.trim_end_matches('.'),
            c.year
        )),
        (false, true) => s.push_str(&format!(" {}.", c.publisher.trim_end_matches('.'))),
        (true, false) => s.push_str(&format!(" {}.", c.year)),
        _ => {}
    }
    s
}

pub(super) fn bib_escape(s: &str) -> String {
    s.replace('&', "\\&")
        .replace('%', "\\%")
        .replace('#', "\\#")
        .replace('_', "\\_")
}

/// BibTeX `@book` entry with a key like `knuth1968computer`.
pub fn bibtex(c: &Citation) -> String {
    let ascii = |s: &str| -> String {
        s.chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase()
    };
    let last = c
        .authors
        .first()
        .map(|a| ascii(&split_name(a).0))
        .unwrap_or_default();
    let word = c
        .title
        .split_whitespace()
        .map(ascii)
        .find(|w| w.len() > 3 && !matches!(w.as_str(), "the" | "with" | "from" | "this"))
        .unwrap_or_default();
    let key = format!(
        "{}{}{}",
        if last.is_empty() { "ref" } else { &last },
        c.year,
        word
    );
    let mut s = format!("@book{{{key},\n");
    if !c.authors.is_empty() {
        let list: Vec<String> = c
            .authors
            .iter()
            .map(|a| {
                let (last, first) = split_name(a);
                if first.is_empty() {
                    bib_escape(&last)
                } else {
                    format!("{}, {}", bib_escape(&last), bib_escape(&first))
                }
            })
            .collect();
        s.push_str(&format!("  author = {{{}}},\n", list.join(" and ")));
    }
    s.push_str(&format!("  title = {{{}}},\n", bib_escape(&c.title)));
    if !c.publisher.is_empty() {
        s.push_str(&format!(
            "  publisher = {{{}}},\n",
            bib_escape(&c.publisher)
        ));
    }
    if !c.year.is_empty() {
        s.push_str(&format!("  year = {{{}}},\n", c.year));
    }
    if !c.isbn.is_empty() {
        s.push_str(&format!("  isbn = {{{}}},\n", c.isbn));
    }
    if s.ends_with(",\n") {
        s.truncate(s.len() - 2);
        s.push('\n');
    }
    s.push('}');
    s
}

/// Digits and a final X of an ISBN, hyphens and spaces removed.
pub fn isbn_clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, 'x' | 'X'))
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn isbn13_valid(s: &str) -> bool {
    let d = isbn_clean(s);
    if d.len() != 13 || d.contains('X') {
        return false;
    }
    let sum: u32 = d
        .chars()
        .enumerate()
        .map(|(i, c)| c.to_digit(10).unwrap_or(0) * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    sum.is_multiple_of(10)
}

pub fn isbn10_valid(s: &str) -> bool {
    let d = isbn_clean(s);
    if d.len() != 10 || d[..9].contains('X') {
        return false;
    }
    let sum: u32 = d
        .chars()
        .enumerate()
        .map(|(i, c)| {
            (if c == 'X' {
                10
            } else {
                c.to_digit(10).unwrap_or(0)
            }) * (10 - i as u32)
        })
        .sum();
    sum.is_multiple_of(11)
}

pub fn isbn_valid(s: &str) -> bool {
    isbn13_valid(s) || isbn10_valid(s)
}

/// The first valid ISBN inside some text (a vision answer, a pasted line), cleaned.
pub fn extract_isbn(text: &str) -> Option<String> {
    let all = isbn_clean(text);
    if isbn_valid(&all) {
        return Some(all);
    }
    for len in [13usize, 10] {
        for start in 0..=all.len().saturating_sub(len) {
            if let Some(w) = all.get(start..start + len) {
                if (len == 13 && isbn13_valid(w)) || (len == 10 && isbn10_valid(w)) {
                    return Some(w.to_owned());
                }
            }
        }
    }
    None
}

/// What the cite tool was given.
#[derive(Debug, Clone, PartialEq)]
pub enum CiteInput {
    Isbn(String),
    Fields(Citation),
}

/// An ISBN, or `Title | Author and Author | Year | Publisher` (`;` also separates the fields).
pub fn parse_cite_input(text: &str) -> Option<CiteInput> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if isbn_valid(t)
        && t.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ' ' | 'x' | 'X'))
    {
        return Some(CiteInput::Isbn(isbn_clean(t)));
    }
    let sep = if t.contains('|') { '|' } else { ';' };
    let parts: Vec<&str> = t.split(sep).map(str::trim).collect();
    let title = parts.first().copied().unwrap_or("");
    if title.is_empty() {
        return None;
    }
    let authors = parts
        .get(1)
        .map(|a| {
            a.replace(" & ", " and ")
                .split(" and ")
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(CiteInput::Fields(Citation {
        authors,
        title: title.to_owned(),
        year: parts.get(2).copied().unwrap_or("").to_owned(),
        publisher: parts.get(3).copied().unwrap_or("").to_owned(),
        isbn: String::new(),
    }))
}

/// Citation and author keys (`/authors/OL…A`) out of an Open Library `isbn/<isbn>.json` answer.
pub fn parse_openlibrary(json: &str, isbn: &str) -> Option<(Citation, Vec<String>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let mut title = str_field(&v, "title");
    if title.is_empty() {
        return None;
    }
    let sub = str_field(&v, "subtitle");
    if !sub.is_empty() {
        title = format!("{title}: {sub}");
    }
    let publisher = v
        .get("publishers")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let date = str_field(&v, "publish_date");
    let year = date
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| p.len() == 4)
        .unwrap_or("")
        .to_owned();
    let keys = v
        .get("authors")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("key").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Some((
        Citation {
            authors: Vec::new(),
            title,
            year,
            publisher,
            isbn: isbn.to_owned(),
        },
        keys,
    ))
}
