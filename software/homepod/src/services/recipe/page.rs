//! Recipe web page handling: HTML stripping for the prompt, image URL extraction and the Claude JSON parser.

use crate::bus::Recipe;
use anyhow::{Context, Result};

/// Cap on the page text sent to Claude.
pub(super) const MAX_STRIPPED_BYTES: usize = 12 * 1024;

pub fn parse_recipe_json(raw: &str) -> Result<Recipe> {
    let trimmed = raw.trim();
    let json_slice = if let Some(start) = trimmed.find('{') {
        if let Some(end) = trimmed.rfind('}') {
            &trimmed[start..=end]
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let recipe: Recipe = serde_json::from_str(json_slice).context("parse recipe JSON")?;
    anyhow::ensure!(!recipe.title.trim().is_empty(), "Recipe title was empty");
    Ok(recipe)
}

pub(super) fn resolve_url_against(raw: &str, base_url: &str) -> Option<String> {
    let clean = decode_html_entities(raw.trim());
    if clean.is_empty() || clean.starts_with("data:") {
        return None;
    }
    if let Ok(base) = reqwest::Url::parse(base_url) {
        if let Ok(joined) = base.join(&clean) {
            return Some(joined.to_string());
        }
    }
    if clean.starts_with("http://") || clean.starts_with("https://") {
        Some(clean)
    } else {
        None
    }
}

/// Extract an attribute value (case-insensitive attr name) from an HTML tag slice like `<meta ...>`.
fn extract_html_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = attr_name.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0usize;

    while let Some(rel) = lower[pos..].find(&needle) {
        let idx = pos + rel;
        let prev_ok = idx == 0 || bytes[idx - 1].is_ascii_whitespace();
        let after_name = idx + needle.len();
        if prev_ok {
            let mut j = after_name;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if bytes.get(j) == Some(&b'=') {
                j += 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(&q) = bytes.get(j) {
                    if q == b'"' || q == b'\'' {
                        if let Some(end_q) = tag[j + 1..].find(q as char) {
                            return Some(tag[j + 1..j + 1 + end_q].to_string());
                        }
                    } else {
                        let end_u = tag[j..]
                            .find(|c: char| c.is_ascii_whitespace() || c == '>')
                            .unwrap_or(tag.len() - j);
                        return Some(tag[j..j + end_u].to_string());
                    }
                }
            }
        }
        pos = after_name.max(pos + 1);
    }
    None
}

/// Extract `og:image` meta tag or first non-tiny `<img>` `src` resolved against `base_url`.
pub fn extract_recipe_image_url(html: &str, base_url: &str) -> String {
    let lower = html.to_ascii_lowercase();

    // 1. Prefer <meta property="og:image" content="..."> (or twitter:image)
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("<meta") {
        let start = pos + rel;
        let Some(gt) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + gt];
        let prop = extract_html_attr(tag, "property")
            .or_else(|| extract_html_attr(tag, "name"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        if prop == "og:image" || prop == "og:image:url" || prop == "twitter:image" {
            if let Some(content) = extract_html_attr(tag, "content") {
                if let Some(resolved) = resolve_url_against(&content, base_url) {
                    return resolved;
                }
            }
        }
        pos = start + gt + 1;
    }

    // 2. Fallback: first non-tiny <img> src (skip icons, SVGs, data URIs, < 80px images)
    pos = 0;
    while let Some(rel) = lower[pos..].find("<img") {
        let start = pos + rel;
        let Some(gt) = html[start..].find('>') else {
            break;
        };
        let tag = &html[start..=start + gt];

        let width_ok = extract_html_attr(tag, "width")
            .and_then(|w| w.trim_end_matches("px").trim().parse::<u32>().ok())
            .is_none_or(|w| w >= 80);
        let height_ok = extract_html_attr(tag, "height")
            .and_then(|h| h.trim_end_matches("px").trim().parse::<u32>().ok())
            .is_none_or(|h| h >= 80);

        if width_ok && height_ok {
            let src = extract_html_attr(tag, "src")
                .filter(|s| !s.trim().starts_with("data:"))
                .or_else(|| extract_html_attr(tag, "data-src"))
                .or_else(|| extract_html_attr(tag, "data-lazy-src"));
            if let Some(raw_src) = src {
                let s_low = raw_src.to_ascii_lowercase();
                if !s_low.ends_with(".svg")
                    && !s_low.contains("favicon")
                    && !s_low.contains("1x1")
                    && !s_low.contains("pixel")
                {
                    if let Some(resolved) = resolve_url_against(&raw_src, base_url) {
                        return resolved;
                    }
                }
            }
        }
        pos = start + gt + 1;
    }

    String::new()
}

/// Pure-Rust HTML stripper: removes `<script>`, `<style>`, `<noscript>`, `<svg>`, comments, and tags,
/// decodes common entities, collapses whitespace, and caps output at 12 KB.
pub fn strip_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut cleaned = String::with_capacity(html.len().min(MAX_STRIPPED_BYTES));
    let mut i = 0usize;

    while i < bytes.len() && cleaned.len() < MAX_STRIPPED_BYTES * 2 {
        if lower[i..].starts_with("<!--") {
            if let Some(end) = lower[i + 4..].find("-->") {
                i += 4 + end + 3;
                continue;
            } else {
                break;
            }
        }
        if bytes[i] == b'<' {
            let mut skipped_block = false;
            for tag in ["script", "style", "noscript", "svg"] {
                let open = format!("<{tag}");
                if lower[i..].starts_with(&open)
                    && lower
                        .as_bytes()
                        .get(i + open.len())
                        .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
                {
                    let close = format!("</{tag}>");
                    if let Some(end) = lower[i..].find(&close) {
                        i += end + close.len();
                    } else {
                        i = bytes.len();
                    }
                    skipped_block = true;
                    break;
                }
            }
            if skipped_block {
                cleaned.push(' ');
                continue;
            }
            if let Some(gt) = html[i..].find('>') {
                i += gt + 1;
                cleaned.push(' ');
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        cleaned.push(ch);
        i += ch.len_utf8();
    }

    let decoded = decode_html_entities(&cleaned);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_bytes(&collapsed, MAX_STRIPPED_BYTES).to_string()
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&deg;", "°")
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}
