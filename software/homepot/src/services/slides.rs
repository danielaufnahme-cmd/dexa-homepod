//! Data behind the top-level slides of the touchscreen carousel.
//!
//! - **Notification feed**: one list, newest first, at most [`FEED_MAX`] entries, kept in
//!   `<data_dir>/state/notifications.json`. Fed from `Event::UrgentAlert`, reminders that fire,
//!   parcel status changes, `Event::Notification` (PC link, Matrix, watchdog, …), price alerts and
//!   [`push`] for any other service. Toasts are not feed items.
//! - **Cheat sheets**: `.md .txt .png .jpg .jpeg` files in `<data_dir>/cheatsheets/`. Markdown is
//!   turned into simple blocks ([`parse_markdown`]) that the UI draws as styled text. Two starter sheets
//!   are written the first time the folder is created.
//! - **Stream Deck**: tiles in `<data_dir>/state/deck.json`. Wake-on-LAN is sent from here (UDP magic
//!   packet to `[desktop] pc_mac`); PC-side actions go out as `Command::PcMacro` / `Command::PcRestart`.
//! - **Markets**: FX from frankfurter.app and a watchlist (`<data_dir>/state/watchlist.json`) quoted
//!   from Yahoo Finance's chart endpoint. Quotes refresh every few minutes, and only while the slide
//!   was looked at recently; the last values (with their time) are kept in `state/quotes.json`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Command, Event, PackageItem, PackageStatus, Ringing};
use crate::config::Config;
use crate::services::ServiceState;

// =============================================================================================
// Notification feed
// =============================================================================================

/// Most entries the feed keeps (the oldest fall off).
pub const FEED_MAX: usize = 100;
const MAX_TITLE_CHARS: usize = 120;
const MAX_TEXT_CHARS: usize = 600;

/// One feed entry. `kind`: reminder | alert | urgent | package | price | matrix | call | pc | watchdog | net | info …
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedItem {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub text: String,
    pub at: DateTime<Local>,
}

fn clip_chars(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Lower-case `a-z0-9_-`, at most 16 characters; "" becomes "info".
pub fn normalize_kind(kind: &str) -> String {
    let k: String = kind
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(16)
        .collect();
    if k.is_empty() {
        "info".into()
    } else {
        k
    }
}

/// Newest-first list with a size cap, saved as JSON after every change (when it has a path).
#[derive(Debug, Default)]
pub struct NotificationFeed {
    path: Option<PathBuf>,
    items: Vec<FeedItem>,
    next_id: u64,
}

impl NotificationFeed {
    /// Load `path` (missing or broken file = empty feed).
    pub fn load(path: PathBuf) -> Self {
        let mut items: Vec<FeedItem> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        items.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
        items.truncate(FEED_MAX);
        let next_id = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        Self {
            path: Some(path),
            items,
            next_id,
        }
    }

    pub fn items(&self) -> &[FeedItem] {
        &self.items
    }

    /// Add an entry on top. Empty title and text = nothing added.
    pub fn push(
        &mut self,
        kind: &str,
        title: &str,
        text: &str,
        at: DateTime<Local>,
    ) -> Option<FeedItem> {
        let (title, text) = (
            clip_chars(title, MAX_TITLE_CHARS),
            clip_chars(text, MAX_TEXT_CHARS),
        );
        if title.is_empty() && text.is_empty() {
            return None;
        }
        let item = FeedItem {
            id: self.next_id,
            kind: normalize_kind(kind),
            title,
            text,
            at,
        };
        self.next_id += 1;
        self.items.insert(0, item.clone());
        self.items.truncate(FEED_MAX);
        self.save();
        Some(item)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.save();
    }

    /// Remove one entry; false = no such id.
    pub fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|i| i.id != id);
        let removed = self.items.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_json_atomic(path, &self.items) {
            tracing::warn!("notifications: save failed: {e:#}");
        }
    }
}

fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Put something in the notification feed from any service (no-op before the services start).
/// Public entry point for other services; nothing in this crate calls it yet.
#[allow(dead_code)]
pub fn push(kind: &str, title: &str, text: &str) {
    if let Some(st) = super::state() {
        st.slides.notify(kind, title, text);
    }
}

/// Feed entry for a parcel whose status changed (None = no change worth a notification).
pub fn package_change(prev: Option<PackageStatus>, item: &PackageItem) -> Option<(String, String)> {
    let prev = prev?;
    if prev == item.status || item.status == PackageStatus::Unknown {
        return None;
    }
    let label = if item.label.trim().is_empty() {
        item.carrier.clone()
    } else {
        item.label.clone()
    };
    let mut text = item.status.text().to_owned();
    if !item.carrier.is_empty() {
        text.push_str(" · ");
        text.push_str(&item.carrier);
    }
    Some((label, text))
}

// =============================================================================================
// Cheat sheets
// =============================================================================================

pub const CHEAT_EXTS: [&str; 5] = ["md", "txt", "png", "jpg", "jpeg"];
/// Biggest cheat sheet accepted (the web panel body limit is 6 MB; base64 adds a third).
pub const CHEAT_MAX_BYTES: usize = 4 * 1024 * 1024;
const CHEAT_MAX_NAME: usize = 80;
const STARTER_SHEETS: [(&str, &str); 2] = [
    (
        "pi5-gpio-pinout.md",
        include_str!("../../assets/cheatsheets/pi5-gpio-pinout.md"),
    ),
    (
        "desktop-mode-keys.md",
        include_str!("../../assets/cheatsheets/desktop-mode-keys.md"),
    ),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheatsheetInfo {
    /// File name in the folder, e.g. "pi5-gpio-pinout.md".
    pub name: String,
    /// First Markdown heading, else the file name without extension.
    pub title: String,
    /// "markdown" | "text" | "image"
    pub kind: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MdKind {
    Heading,
    Paragraph,
    Bullet,
    Numbered,
    Code,
    Table,
    Rule,
    Quote,
}

/// One block of a parsed Markdown file. `level`: heading level 1..=3, or list nesting depth 0..;
/// `marker`: "•" for bullets, "3." for numbered items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MdBlock {
    pub kind: MdKind,
    pub text: String,
    pub level: u8,
    pub marker: String,
}

impl MdBlock {
    fn new(kind: MdKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            level: 0,
            marker: String::new(),
        }
    }
}

/// What the viewer shows for one sheet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CheatsheetView {
    pub name: String,
    pub title: String,
    pub kind: String,
    pub blocks: Vec<MdBlock>,
    /// Absolute path of an image sheet ("" for text).
    pub image_path: String,
    /// Why it could not be opened ("" = fine).
    pub error: String,
}

pub fn cheat_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("cheatsheets")
}

fn ext_of(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    CHEAT_EXTS.contains(&ext.as_str()).then_some(ext)
}

fn kind_of(ext: &str) -> &'static str {
    match ext {
        "md" => "markdown",
        "txt" => "text",
        _ => "image",
    }
}

/// A safe file name for the cheat-sheet folder: no folders, no leading dots, only `A-Z a-z 0-9 . _ -`
/// (spaces become `-`), an allowed extension, at most 80 characters. None = refuse.
pub fn sanitize_cheat_name(raw: &str) -> Option<String> {
    // Only the last path component counts ("../../etc/passwd.md" -> "passwd.md").
    let base = raw.trim().rsplit(['/', '\\']).next().unwrap_or("").trim();
    let mut out = String::with_capacity(base.len());
    for c in base.chars() {
        let c = if c.is_whitespace() { '-' } else { c };
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            if !(c == '-' && out.ends_with('-')) {
                out.push(c);
            }
        }
    }
    let out = out.trim_start_matches(['.', '-']).to_owned();
    let ext = ext_of(&out)?;
    let stem = &out[..out.len() - ext.len() - 1];
    if stem.trim_matches(['.', '-', '_']).is_empty()
        || out.len() > CHEAT_MAX_NAME
        || out.contains("..")
    {
        return None;
    }
    // Normalise the extension to lower case.
    Some(format!("{stem}.{ext}"))
}

/// Write the starter sheets the first time the folder is created (a user who deletes them keeps it so).
pub fn seed_starter_sheets(dir: &Path) -> Result<bool> {
    if dir.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    for (name, text) in STARTER_SHEETS {
        std::fs::write(dir.join(name), text)?;
    }
    Ok(true)
}

fn title_from(name: &str, text: Option<&str>) -> String {
    if let Some(text) = text {
        if let Some(h) = text
            .lines()
            .map(str::trim)
            .find_map(|l| l.strip_prefix("# "))
        {
            let h = clean_inline(h);
            if !h.is_empty() {
                return h;
            }
        }
    }
    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
    stem.replace(['-', '_'], " ")
}

/// All sheets in the folder, sorted by name (sub-folders and other files are ignored).
pub fn list_cheatsheets(dir: &Path) -> Vec<CheatsheetInfo> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<CheatsheetInfo> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let ext = ext_of(&name)?;
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            let kind = kind_of(&ext);
            let text = (kind == "markdown" && size <= CHEAT_MAX_BYTES as u64)
                .then(|| std::fs::read_to_string(e.path()).ok())
                .flatten();
            Some(CheatsheetInfo {
                title: title_from(&name, text.as_deref()),
                name,
                kind: kind.into(),
                size,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// Open one sheet. Unknown names and unreadable files come back with `error` set.
pub fn read_cheatsheet(dir: &Path, name: &str) -> CheatsheetView {
    let mut view = CheatsheetView {
        name: name.to_owned(),
        title: title_from(name, None),
        ..Default::default()
    };
    let Some(safe) = sanitize_cheat_name(name).filter(|s| s == name) else {
        view.error = "Unknown cheat sheet".into();
        return view;
    };
    let path = dir.join(&safe);
    let ext = ext_of(&safe).unwrap_or_default();
    view.kind = kind_of(&ext).into();
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() && m.len() <= CHEAT_MAX_BYTES as u64 => {}
        Ok(m) if m.is_file() => {
            view.error = "This file is too large to show".into();
            return view;
        }
        _ => {
            view.error = "This cheat sheet is gone".into();
            return view;
        }
    }
    if view.kind == "image" {
        view.image_path = path.to_string_lossy().into_owned();
        return view;
    }
    match std::fs::read_to_string(&path) {
        Ok(text) if view.kind == "markdown" => {
            view.title = title_from(&safe, Some(&text));
            view.blocks = parse_markdown(&text);
        }
        Ok(text) => {
            view.blocks = vec![MdBlock::new(
                MdKind::Code,
                text.trim_end().replace('\t', "    "),
            )]
        }
        Err(_) => view.error = "This file is not readable text".into(),
    }
    view
}

/// Store an uploaded sheet. Returns the stored file name.
pub fn save_cheatsheet(dir: &Path, raw_name: &str, bytes: &[u8]) -> Result<String> {
    let Some(name) = sanitize_cheat_name(raw_name) else {
        bail!("Use a .md, .txt, .png, .jpg or .jpeg file name");
    };
    if bytes.is_empty() {
        bail!("The file is empty");
    }
    if bytes.len() > CHEAT_MAX_BYTES {
        bail!(
            "The file is larger than {} MB",
            CHEAT_MAX_BYTES / (1024 * 1024)
        );
    }
    let ext = ext_of(&name).unwrap_or_default();
    match ext.as_str() {
        "png" if !bytes.starts_with(&[0x89, b'P', b'N', b'G']) => {
            bail!("This is not a PNG picture")
        }
        "jpg" | "jpeg" if !bytes.starts_with(&[0xFF, 0xD8]) => bail!("This is not a JPEG picture"),
        "md" | "txt" if std::str::from_utf8(bytes).is_err() => bail!("Text sheets must be UTF-8"),
        _ => {}
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, dir.join(&name))?;
    Ok(name)
}

/// Take a sheet off the slide. The file is moved to `cheatsheets/.removed/` (the last copy is kept),
/// never destroyed. False = no such sheet.
pub fn remove_cheatsheet(dir: &Path, name: &str) -> Result<bool> {
    let Some(safe) = sanitize_cheat_name(name).filter(|s| s == name) else {
        return Ok(false);
    };
    let path = dir.join(&safe);
    if !path.is_file() {
        return Ok(false);
    }
    let bin = dir.join(".removed");
    std::fs::create_dir_all(&bin)?;
    std::fs::rename(&path, bin.join(&safe))?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// Markdown -> blocks
// ---------------------------------------------------------------------------------------------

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

fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

fn table_cells(line: &str) -> Vec<String> {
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

fn is_table_separator(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.contains('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// Rows as monospace text: columns padded to the same width, a dashed line under the header.
fn format_table(rows: &[Vec<String>]) -> String {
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
fn list_item(line: &str) -> Option<(u8, String, String)> {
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

// =============================================================================================
// Stream Deck
// =============================================================================================

/// What a tile does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TileAction {
    /// A macro defined in the PC companion's config (the HomePod only names the id).
    Macro {
        id: String,
    },
    /// Wake-on-LAN magic packet to `[desktop] pc_mac`.
    Wol,
    RestartPc,
    ScreenshotQr,
    AudioSwitch,
    LockPc,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckTile {
    pub id: String,
    pub label: String,
    /// Icon name (see `DECK_ICONS`) or a short text / emoji.
    pub icon: String,
    /// "#rrggbb"
    pub color: String,
    pub action: TileAction,
}

pub const DECK_MAX_TILES: usize = 12;
/// Icon names the screen draws as vector icons.
pub const DECK_ICONS: [&str; 12] = [
    "screenshot",
    "power",
    "restart",
    "audio",
    "lock",
    "play",
    "terminal",
    "bolt",
    "moon",
    "star",
    "globe",
    "mic",
];

fn tile(id: &str, label: &str, icon: &str, color: &str, action: TileAction) -> DeckTile {
    DeckTile {
        id: id.into(),
        label: label.into(),
        icon: icon.into(),
        color: color.into(),
        action,
    }
}

/// The deck before anything was saved.
pub fn default_deck() -> Vec<DeckTile> {
    vec![
        tile(
            "screenshot",
            "Screenshot → QR",
            "screenshot",
            "#5e8fd9",
            TileAction::ScreenshotQr,
        ),
        tile("wake", "Wake PC", "power", "#6aa86a", TileAction::Wol),
        tile(
            "restart",
            "Restart PC",
            "restart",
            "#d9725e",
            TileAction::RestartPc,
        ),
        tile(
            "audio",
            "Audio Output",
            "audio",
            "#d99b5e",
            TileAction::AudioSwitch,
        ),
        tile("lock", "Lock PC", "lock", "#8f8fa8", TileAction::LockPc),
        tile(
            "media",
            "Pause Media",
            "play",
            "#4fa3a3",
            TileAction::Macro {
                id: "media_pause".into(),
            },
        ),
        tile(
            "focus",
            "Focus Mode",
            "moon",
            "#a8845e",
            TileAction::Macro {
                id: "focus_mode".into(),
            },
        ),
    ]
}

fn valid_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn valid_macro_id(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out
        .trim_end_matches('-')
        .chars()
        .take(24)
        .collect::<String>();
    if out.is_empty() {
        "tile".into()
    } else {
        out
    }
}

/// Check and tidy a deck sent by the web panel: labels 1..=24 characters, unique ids (made from the
/// label when missing), `#rrggbb` colours, macro ids `a-z 0-9 _ -`, at most 12 tiles.
pub fn validate_deck(tiles: Vec<DeckTile>) -> Result<Vec<DeckTile>> {
    if tiles.len() > DECK_MAX_TILES {
        bail!("At most {DECK_MAX_TILES} tiles");
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(tiles.len());
    for mut t in tiles {
        t.label = t.label.trim().to_owned();
        if t.label.is_empty() || t.label.chars().count() > 24 {
            bail!("Each tile needs a label of 1 to 24 characters");
        }
        if let TileAction::Macro { id } = &mut t.action {
            *id = id.trim().to_owned();
            if !valid_macro_id(id) {
                bail!(
                    "Macro ids use only letters, digits, _ and - (tile \"{}\")",
                    t.label
                );
            }
        }
        t.icon = t.icon.trim().chars().take(16).collect();
        if !valid_hex_color(&t.color) {
            t.color = "#d99b5e".into();
        }
        let mut id = if t.id.trim().is_empty() {
            slug(&t.label)
        } else {
            slug(&t.id)
        };
        let base = id.clone();
        let mut n = 2;
        while !seen.insert(id.clone()) {
            id = format!("{base}-{n}");
            n += 1;
        }
        t.id = id;
        out.push(t);
    }
    Ok(out)
}

/// `aa:bb:cc:dd:ee:ff`, `aa-bb-…` or `aabbccddeeff`.
pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.'))
        .collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut mac = [0u8; 6];
    for (i, b) in mac.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(mac)
}

/// Wake-on-LAN magic packet: six 0xFF bytes, then the MAC sixteen times.
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut p = [0xFFu8; 102];
    for rep in 0..16 {
        p[6 + rep * 6..12 + rep * 6].copy_from_slice(&mac);
    }
    p
}

/// `[desktop]` keys this module reads (the section also has Desktop Mode settings).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DesktopConfig {
    pub pc_mac: String,
    /// Where the magic packet goes (a directed broadcast like "192.168.1.255" also works).
    pub wol_broadcast: String,
    pub wol_port: u16,
}

impl Default for DesktopConfig {
    fn default() -> Self {
        Self {
            pc_mac: String::new(),
            wol_broadcast: "255.255.255.255".into(),
            wol_port: 9,
        }
    }
}

fn send_wol(cfg: &DesktopConfig) -> Result<()> {
    let Some(mac) = parse_mac(&cfg.pc_mac) else {
        bail!("Set [desktop] pc_mac in config.toml for Wake-on-LAN");
    };
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").context("open UDP socket")?;
    sock.set_broadcast(true)?;
    let packet = magic_packet(mac);
    // Two copies: a single UDP datagram on Wi-Fi is easily lost.
    for _ in 0..2 {
        sock.send_to(&packet, (cfg.wol_broadcast.as_str(), cfg.wol_port))
            .context("send magic packet")?;
    }
    Ok(())
}

// =============================================================================================
// Markets: FX + watchlist
// =============================================================================================

pub const DEFAULT_WATCHLIST: [&str; 6] = ["NVDA", "AAPL", "GOOGL", "MSFT", "AMZN", "BTC-USD"];
pub const WATCHLIST_MAX: usize = 12;
const SPARK_POINTS: usize = 32;

/// `[markets]` in config.toml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct MarketsConfig {
    /// FX pairs "BASE/QUOTE" (ECB reference rates via frankfurter.app).
    pub fx: Vec<String>,
    /// Minutes between refreshes while the slide is being looked at.
    pub refresh_minutes: u64,
}

impl Default for MarketsConfig {
    fn default() -> Self {
        Self {
            fx: vec!["EUR/USD".into(), "EUR/CZK".into()],
            refresh_minutes: 5,
        }
    }
}

/// One FX pair or ticker with its last known quote.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct QuoteRow {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    /// Change against the previous close / previous day, in percent.
    pub change_pct: f64,
    pub currency: String,
    /// Recent closes for the sparkline (oldest first).
    pub spark: Vec<f32>,
    /// Unix seconds of this quote (0 = never fetched).
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct MarketSnapshot {
    pub fx: Vec<QuoteRow>,
    pub stocks: Vec<QuoteRow>,
    /// Unix seconds of the last successful refresh (0 = never).
    pub updated: i64,
    /// The last refresh failed: values are older.
    pub stale: bool,
}

/// Upper-case ticker if it looks like one: 1..=12 of `A-Z 0-9 . - ^ =`, starting with a letter,
/// digit or `^`, not ending in `.` or `-`.
pub fn normalize_ticker(raw: &str) -> Option<String> {
    let t = raw.trim().to_ascii_uppercase();
    let first = t.chars().next()?;
    let ok = (1..=12).contains(&t.len())
        && (first.is_ascii_alphanumeric() || first == '^')
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '^' | '='))
        && !t.ends_with(['.', '-']);
    ok.then_some(t)
}

/// Thin a series to at most `SPARK_POINTS` values (keeps the last one).
fn thin(values: &[f64]) -> Vec<f32> {
    if values.len() <= SPARK_POINTS {
        return values.iter().map(|v| *v as f32).collect();
    }
    let step = (values.len() - 1) as f64 / (SPARK_POINTS - 1) as f64;
    (0..SPARK_POINTS)
        .map(|i| values[((i as f64 * step).round() as usize).min(values.len() - 1)] as f32)
        .collect()
}

/// Yahoo Finance `v8/finance/chart/<SYMBOL>?range=1d&interval=15m` answer -> quote.
pub fn parse_yahoo_chart(json: &str) -> Result<QuoteRow> {
    let v: Value = serde_json::from_str(json).context("quote answer is not JSON")?;
    let chart = &v["chart"];
    if let Some(desc) = chart["error"]["description"].as_str() {
        bail!("{desc}");
    }
    let r = chart["result"].get(0).context("no quote in the answer")?;
    let meta = &r["meta"];
    let symbol = meta["symbol"].as_str().unwrap_or("").to_owned();
    let closes: Vec<f64> = r["indicators"]["quote"][0]["close"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_f64)
                .filter(|x| x.is_finite() && *x > 0.0)
                .collect()
        })
        .unwrap_or_default();
    let price = meta["regularMarketPrice"]
        .as_f64()
        .or_else(|| closes.last().copied())
        .context("no price")?;
    if !price.is_finite() || price <= 0.0 {
        bail!("no usable price");
    }
    let prev = meta["previousClose"]
        .as_f64()
        .or_else(|| meta["chartPreviousClose"].as_f64())
        .filter(|p| *p > 0.0);
    let change_pct = prev.map(|p| (price - p) / p * 100.0).unwrap_or(0.0);
    let name = meta["shortName"]
        .as_str()
        .or_else(|| meta["longName"].as_str())
        .unwrap_or(&symbol)
        .trim()
        .to_owned();
    let mut series = closes;
    if series.is_empty() {
        series.push(price);
    }
    Ok(QuoteRow {
        symbol,
        name,
        price,
        change_pct,
        currency: meta["currency"].as_str().unwrap_or("").to_owned(),
        spark: thin(&series),
        at: meta["regularMarketTime"].as_i64().unwrap_or(0),
    })
}

/// Split "EUR/USD" into ("EUR", "USD").
pub fn parse_pair(pair: &str) -> Option<(String, String)> {
    let (a, b) = pair.trim().split_once(['/', '-'])?;
    let ok = |s: &str| s.len() == 3 && s.chars().all(|c| c.is_ascii_alphabetic());
    (ok(a) && ok(b) && !a.eq_ignore_ascii_case(b))
        .then(|| (a.to_ascii_uppercase(), b.to_ascii_uppercase()))
}

/// frankfurter.app time series (`/<start>..?from=EUR&to=USD,CZK`) -> one row per target currency.
/// Price = last day, change = against the day before, sparkline = every day in the answer.
pub fn parse_frankfurter_series(json: &str) -> Result<Vec<QuoteRow>> {
    let v: Value = serde_json::from_str(json).context("FX answer is not JSON")?;
    let base = v["base"]
        .as_str()
        .context("FX answer has no base")?
        .to_owned();
    let rates = v["rates"].as_object().context("FX answer has no rates")?;
    let mut days: Vec<(&String, &Value)> = rates.iter().collect();
    days.sort_by(|a, b| a.0.cmp(b.0));
    let mut series: std::collections::BTreeMap<String, Vec<f64>> = Default::default();
    for (_, day) in &days {
        if let Some(obj) = day.as_object() {
            for (cur, rate) in obj {
                if let Some(r) = rate.as_f64().filter(|r| *r > 0.0) {
                    series.entry(cur.clone()).or_default().push(r);
                }
            }
        }
    }
    let last_day = days
        .last()
        .and_then(|(d, _)| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let at = last_day
        .and_then(|d| d.and_hms_opt(16, 0, 0))
        .and_then(|dt| Local.from_local_datetime(&dt).earliest())
        .map(|t| t.timestamp())
        .unwrap_or(0);
    let rows: Vec<QuoteRow> = series
        .into_iter()
        .filter(|(_, s)| !s.is_empty())
        .map(|(cur, s)| {
            let price = *s.last().unwrap_or(&0.0);
            let change_pct = if s.len() >= 2 {
                (price - s[s.len() - 2]) / s[s.len() - 2] * 100.0
            } else {
                0.0
            };
            QuoteRow {
                symbol: format!("{base}/{cur}"),
                name: format!("{base} in {cur}"),
                price,
                change_pct,
                currency: cur,
                spark: thin(&s),
                at,
            }
        })
        .collect();
    if rows.is_empty() {
        bail!("FX answer has no rates");
    }
    Ok(rows)
}

fn load_watchlist(path: &Path) -> Vec<String> {
    let list: Option<Vec<String>> = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    match list {
        Some(l) => l
            .iter()
            .filter_map(|t| normalize_ticker(t))
            .take(WATCHLIST_MAX)
            .collect(),
        None => DEFAULT_WATCHLIST.iter().map(|s| s.to_string()).collect(),
    }
}

#[derive(Default)]
struct MarketState {
    last_shown: Option<Instant>,
    last_fetch: Option<Instant>,
    updated: i64,
    stale: bool,
    /// Symbols that already raised a price alert today.
    alerted: HashMap<String, NaiveDate>,
}

// =============================================================================================
// Service
// =============================================================================================

/// How long after the markets slide was last shown quotes keep refreshing.
const MARKETS_WATCH_FOR: Duration = Duration::from_secs(10 * 60);
/// Day move that raises a price alert (once per symbol and day).
const PRICE_ALERT_PCT: f64 = 5.0;
/// `Command::SlideShown` value for the Markets tool (not a carousel slide: those are 0..=5).
pub const SLIDE_MARKETS: u32 = 100;

pub struct SlidesService {
    bus: Bus,
    data_dir: PathBuf,
    feed: Mutex<NotificationFeed>,
    deck: Mutex<Vec<DeckTile>>,
    watchlist: Mutex<Vec<String>>,
    quotes: Mutex<HashMap<String, QuoteRow>>,
    market: Mutex<MarketState>,
    wake: tokio::sync::Notify,
    package_status: Mutex<Option<HashMap<u64, PackageStatus>>>,
    pub desktop: DesktopConfig,
    pub markets_cfg: MarketsConfig,
}

impl SlidesService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path) -> Self {
        let state = data_dir.join("state");
        let deck = std::fs::read_to_string(state.join("deck.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<DeckTile>>(&s).ok())
            .and_then(|d| validate_deck(d).ok())
            .unwrap_or_else(default_deck);
        let quotes: HashMap<String, QuoteRow> = std::fs::read_to_string(state.join("quotes.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<QuoteRow>>(&s).ok())
            .map(|v| v.into_iter().map(|q| (q.symbol.clone(), q)).collect())
            .unwrap_or_default();
        let updated = quotes.values().map(|q| q.at).max().unwrap_or(0);
        Self {
            bus,
            data_dir: data_dir.to_path_buf(),
            feed: Mutex::new(NotificationFeed::load(state.join("notifications.json"))),
            deck: Mutex::new(deck),
            watchlist: Mutex::new(load_watchlist(&state.join("watchlist.json"))),
            quotes: Mutex::new(quotes),
            market: Mutex::new(MarketState {
                updated,
                stale: updated > 0,
                ..Default::default()
            }),
            wake: tokio::sync::Notify::new(),
            package_status: Mutex::new(None),
            desktop: config.section("desktop"),
            markets_cfg: config.section("markets"),
        }
    }

    fn state_path(&self, name: &str) -> PathBuf {
        self.data_dir.join("state").join(name)
    }

    pub fn cheat_dir(&self) -> PathBuf {
        cheat_dir(&self.data_dir)
    }

    // ---- feed

    pub fn notifications(&self) -> Vec<FeedItem> {
        self.feed.lock().unwrap().items().to_vec()
    }

    pub fn notify(&self, kind: &str, title: &str, text: &str) {
        let added = self
            .feed
            .lock()
            .unwrap()
            .push(kind, title, text, Local::now())
            .is_some();
        if added {
            self.emit_feed();
        }
    }

    pub fn clear_notifications(&self) {
        self.feed.lock().unwrap().clear();
        self.emit_feed();
    }

    pub fn remove_notification(&self, id: u64) -> bool {
        let removed = self.feed.lock().unwrap().remove(id);
        if removed {
            self.emit_feed();
        }
        removed
    }

    fn emit_feed(&self) {
        self.bus
            .emit(Event::NotificationsUpdated(self.notifications()));
    }

    fn on_packages(&self, items: &[PackageItem]) {
        let mut guard = self.package_status.lock().unwrap();
        let first = guard.is_none();
        let known = guard.get_or_insert_with(HashMap::new);
        let mut changes = Vec::new();
        for item in items {
            let prev = known.insert(item.id, item.status);
            if !first {
                if let Some(change) = package_change(prev, item) {
                    changes.push(change);
                }
            }
        }
        drop(guard);
        for (title, text) in changes {
            self.notify("package", &title, &text);
        }
    }

    // ---- cheat sheets

    pub fn emit_cheatsheets(&self) {
        self.bus.emit(Event::CheatsheetsUpdated(list_cheatsheets(
            &self.cheat_dir(),
        )));
    }

    // ---- deck

    pub fn deck(&self) -> Vec<DeckTile> {
        self.deck.lock().unwrap().clone()
    }

    pub fn set_deck(&self, tiles: Vec<DeckTile>) -> Result<Vec<DeckTile>> {
        let tiles = validate_deck(tiles)?;
        write_json_atomic(&self.state_path("deck.json"), &tiles)?;
        *self.deck.lock().unwrap() = tiles.clone();
        self.bus.emit(Event::DeckUpdated(tiles.clone()));
        Ok(tiles)
    }

    /// Run a tapped tile. Returns the toast text.
    pub fn run_tile(&self, tile_id: &str) -> String {
        let Some(t) = self.deck().into_iter().find(|t| t.id == tile_id) else {
            return "That tile is gone".into();
        };
        // Every PC tile goes through `Command::PcMacro` / `PcRestart`, which the link refuses while the privacy
        // lock is closed (macros area; only the PC screen lock is exempt). Say so here instead of "sent".
        let locked = !crate::services::lock::allowed(crate::services::lock::Area::Macros);
        let pc = |id: &str| {
            if locked && crate::services::link::macro_needs_unlock(id) {
                return format!("{}: the privacy lock is closed", t.label);
            }
            self.bus.send(Command::PcMacro { id: id.into() });
            format!("{}: sent to the PC", t.label)
        };
        match &t.action {
            TileAction::Wol => match send_wol(&self.desktop) {
                Ok(()) => "Wake-on-LAN sent".into(),
                Err(e) => {
                    tracing::warn!("deck: {e:#}");
                    format!("{e}")
                }
            },
            TileAction::RestartPc if locked => {
                "Restart not sent: the privacy lock is closed".into()
            }
            TileAction::RestartPc => {
                self.bus.send(Command::PcRestart);
                "Restart sent to the PC".into()
            }
            TileAction::Macro { id } => pc(id),
            TileAction::ScreenshotQr => pc("screenshot_to_qr"),
            TileAction::AudioSwitch => pc("audio_switch"),
            TileAction::LockPc => pc("lock"),
        }
    }

    // ---- markets

    pub fn watchlist(&self) -> Vec<String> {
        self.watchlist.lock().unwrap().clone()
    }

    fn save_watchlist(&self, list: &[String]) -> Result<()> {
        write_json_atomic(&self.state_path("watchlist.json"), list)
    }

    pub fn watch_add(&self, raw: &str) -> Result<Vec<String>> {
        let Some(t) = normalize_ticker(raw) else {
            bail!("\"{}\" is not a ticker", raw.trim())
        };
        let list = {
            let mut list = self.watchlist.lock().unwrap();
            if list.contains(&t) {
                return Ok(list.clone());
            }
            if list.len() >= WATCHLIST_MAX {
                bail!("The watchlist holds {WATCHLIST_MAX} tickers");
            }
            list.push(t);
            list.clone()
        };
        self.save_watchlist(&list)?;
        self.emit_markets();
        self.wake.notify_one();
        Ok(list)
    }

    pub fn watch_remove(&self, raw: &str) -> Result<bool> {
        let t = normalize_ticker(raw).unwrap_or_default();
        let list = {
            let mut list = self.watchlist.lock().unwrap();
            let before = list.len();
            list.retain(|s| *s != t);
            if list.len() == before {
                return Ok(false);
            }
            list.clone()
        };
        self.save_watchlist(&list)?;
        self.emit_markets();
        Ok(true)
    }

    fn fx_pairs(&self) -> Vec<(String, String)> {
        self.markets_cfg
            .fx
            .iter()
            .filter_map(|p| parse_pair(p))
            .collect()
    }

    pub fn market_snapshot(&self) -> MarketSnapshot {
        let quotes = self.quotes.lock().unwrap();
        let m = self.market.lock().unwrap();
        let row = |sym: &str| {
            quotes.get(sym).cloned().unwrap_or_else(|| QuoteRow {
                symbol: sym.into(),
                ..Default::default()
            })
        };
        MarketSnapshot {
            fx: self
                .fx_pairs()
                .iter()
                .map(|(a, b)| row(&format!("{a}/{b}")))
                .collect(),
            stocks: self.watchlist().iter().map(|s| row(s)).collect(),
            updated: m.updated,
            stale: m.stale,
        }
    }

    pub fn emit_markets(&self) {
        self.bus.emit(Event::MarketsUpdated(self.market_snapshot()));
    }

    fn slide_shown(&self, index: u32) {
        if index != SLIDE_MARKETS {
            return;
        }
        let due = {
            let mut m = self.market.lock().unwrap();
            m.last_shown = Some(Instant::now());
            m.last_fetch
                .is_none_or(|t| t.elapsed() >= self.refresh_every())
        };
        if due {
            self.wake.notify_one();
        }
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.markets_cfg.refresh_minutes.clamp(1, 120) * 60)
    }

    /// Fetch FX and every ticker. Keeps old values of anything that fails.
    async fn refresh_markets(&self, http: &reqwest::Client) {
        let mut fresh: Vec<QuoteRow> = Vec::new();
        let mut failures = 0usize;
        // FX: one request per base currency.
        let mut by_base: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (a, b) in self.fx_pairs() {
            by_base.entry(a).or_default().push(b);
        }
        let start = (Local::now().date_naive() - chrono::Duration::days(21)).format("%Y-%m-%d");
        for (base, targets) in by_base {
            let url = format!(
                "https://api.frankfurter.app/{start}..?from={base}&to={}",
                targets.join(",")
            );
            match fetch_text(http, &url)
                .await
                .and_then(|t| parse_frankfurter_series(&t))
            {
                Ok(rows) => fresh.extend(rows),
                Err(e) => {
                    failures += 1;
                    tracing::warn!("markets: FX {base}: {e:#}");
                }
            }
        }
        for sym in self.watchlist() {
            let url = format!(
                "https://query1.finance.yahoo.com/v8/finance/chart/{}?range=1d&interval=15m",
                url::form_urlencoded::byte_serialize(sym.as_bytes()).collect::<String>()
            );
            match fetch_text(http, &url)
                .await
                .and_then(|t| parse_yahoo_chart(&t))
            {
                Ok(mut q) => {
                    q.symbol = sym.clone();
                    fresh.push(q);
                }
                Err(e) => {
                    failures += 1;
                    tracing::warn!("markets: {sym}: {e:#}");
                }
            }
        }
        let now = Local::now();
        let mut alerts = Vec::new();
        {
            let mut quotes = self.quotes.lock().unwrap();
            let mut m = self.market.lock().unwrap();
            for q in &fresh {
                if q.change_pct.abs() >= PRICE_ALERT_PCT
                    && !q.symbol.contains('/')
                    && m.alerted.get(&q.symbol) != Some(&now.date_naive())
                {
                    m.alerted.insert(q.symbol.clone(), now.date_naive());
                    let dir = if q.change_pct > 0.0 { "up" } else { "down" };
                    alerts.push((
                        q.symbol.clone(),
                        format!(
                            "{dir} {:.1}% today at {:.2} {}",
                            q.change_pct.abs(),
                            q.price,
                            q.currency
                        ),
                    ));
                }
                let mut q = q.clone();
                if q.at == 0 {
                    q.at = now.timestamp();
                }
                quotes.insert(q.symbol.clone(), q);
            }
            m.last_fetch = Some(Instant::now());
            if !fresh.is_empty() {
                m.updated = now.timestamp();
            }
            m.stale = failures > 0;
            let all: Vec<QuoteRow> = quotes.values().cloned().collect();
            if let Err(e) = write_json_atomic(&self.state_path("quotes.json"), &all) {
                tracing::warn!("markets: cache save failed: {e:#}");
            }
        }
        for (sym, text) in alerts {
            self.notify("price", &sym, &text);
        }
        self.emit_markets();
    }

    pub fn emit(&self) {
        self.emit_feed();
        self.emit_cheatsheets();
        self.bus.emit(Event::DeckUpdated(self.deck()));
        self.emit_markets();
    }
}

async fn fetch_text(http: &reqwest::Client, url: &str) -> Result<String> {
    let resp = http.get(url).send().await.context("request failed")?;
    let status = resp.status();
    let text = resp.text().await.context("read answer")?;
    if !status.is_success() && !text.trim_start().starts_with('{') {
        bail!("HTTP {status}");
    }
    Ok(text)
}

/// Seed the cheat sheets, listen for feed sources and slide commands, refresh quotes while watched.
pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    let svc = st.slides.clone();
    match seed_starter_sheets(&svc.cheat_dir()) {
        Ok(true) => tracing::info!("cheat sheets: wrote the starter sheets"),
        Ok(false) => {}
        Err(e) => tracing::warn!("cheat sheets: {e:#}"),
    }

    // Feed sources
    {
        let svc = svc.clone();
        let mut rx = st.bus.subscribe();
        rt.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match rx.recv().await {
                    Ok(Event::UrgentAlert { title, body }) => svc.notify("urgent", &title, &body),
                    Ok(Event::Ringing(Some(Ringing::Reminder { text, .. }))) => {
                        svc.notify("reminder", "Reminder", &text)
                    }
                    Ok(Event::PackagesUpdated(items)) => svc.on_packages(&items),
                    Ok(Event::Notification { kind, title, text }) => {
                        svc.notify(&kind, &title, &text)
                    }
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    // Slide commands
    {
        let svc = svc.clone();
        let mut rx = st.bus.subscribe_commands();
        rt.spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                match rx.recv().await {
                    Ok(Command::DeckAction { tile_id }) => {
                        let svc = svc.clone();
                        // Wake-on-LAN does blocking socket work.
                        let toast = tokio::task::spawn_blocking(move || svc.run_tile(&tile_id))
                            .await
                            .unwrap_or_default();
                        if !toast.is_empty() {
                            st.bus.emit(Event::Toast(toast));
                        }
                    }
                    Ok(Command::NotificationsClear) => svc.clear_notifications(),
                    Ok(Command::OpenCheatsheet(name)) => {
                        let dir = svc.cheat_dir();
                        let view =
                            tokio::task::spawn_blocking(move || read_cheatsheet(&dir, &name))
                                .await
                                .unwrap_or_default();
                        st.bus.emit(Event::CheatsheetOpened(view));
                    }
                    Ok(Command::WatchlistAdd(t)) => {
                        if let Err(e) = svc.watch_add(&t) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::WatchlistRemove(t)) => {
                        if let Err(e) = svc.watch_remove(&t) {
                            st.bus.emit(Event::Toast(e.to_string()));
                        }
                    }
                    Ok(Command::SlideShown(i)) => svc.slide_shown(i),
                    Ok(_) | Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
    }

    // Quotes: only while the markets slide was shown in the last 10 minutes.
    rt.spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent("Mozilla/5.0 (X11; Linux aarch64) dexa-homepot/0.1")
            .build()
            .unwrap_or_default();
        loop {
            tokio::select! {
                _ = svc.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(30)) => {}
            }
            let due = {
                let m = svc.market.lock().unwrap();
                let watched = m
                    .last_shown
                    .is_some_and(|t| t.elapsed() < MARKETS_WATCH_FOR);
                let old = !crate::services::power_save::frozen()
                    && m.last_fetch.is_none_or(|t| {
                        t.elapsed() >= crate::services::power_save::poll_delay(svc.refresh_every())
                    });
                watched && old
            };
            // A ticker added on screen or in the panel is fetched right away.
            let missing = svc
                .watchlist()
                .iter()
                .any(|s| !svc.quotes.lock().unwrap().contains_key(s));
            let watched = svc
                .market
                .lock()
                .unwrap()
                .last_shown
                .is_some_and(|t| t.elapsed() < MARKETS_WATCH_FOR);
            if due || (missing && watched) {
                svc.refresh_markets(&http).await;
            }
        }
    });
}

// =============================================================================================
// Tests
// =============================================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "homepot-slides-{tag}-{}-{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn feed_is_newest_first_capped_and_persisted() {
        let dir = tmp("feed");
        let path = dir.join("state/notifications.json");
        let mut feed = NotificationFeed::load(path.clone());
        let t0 = Local::now();
        for i in 0..(FEED_MAX + 5) {
            feed.push(
                "Reminder",
                &format!("n{i}"),
                "",
                t0 + chrono::Duration::seconds(i as i64),
            );
        }
        assert_eq!(feed.items().len(), FEED_MAX);
        assert_eq!(
            feed.items()[0].title,
            format!("n{}", FEED_MAX + 4),
            "newest on top"
        );
        assert_eq!(
            feed.items()[FEED_MAX - 1].title,
            "n5",
            "the oldest fell off"
        );
        assert_eq!(feed.items()[0].kind, "reminder");
        assert!(
            feed.push("x", "  ", "", t0).is_none(),
            "empty entries are refused"
        );

        let again = NotificationFeed::load(path.clone());
        assert_eq!(again.items(), feed.items(), "survives a restart");
        let top = again.items()[0].id;
        let mut again = again;
        let n = again
            .push("alert", "after restart", "", Local::now())
            .unwrap();
        assert!(n.id > top, "ids keep counting up");
        assert!(again.remove(n.id));
        assert!(!again.remove(n.id));
        again.clear();
        assert!(NotificationFeed::load(path).items().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn package_changes_only_notify_real_moves() {
        let mut item = PackageItem {
            id: 1,
            carrier: "DHL".into(),
            tracking: "JD0001".into(),
            label: "Raspberry Pi 5".into(),
            status: PackageStatus::OutForDelivery,
            source: "manual".into(),
            updated: Local::now(),
            note: String::new(),
        };
        assert_eq!(
            package_change(None, &item),
            None,
            "first sight is not a change"
        );
        assert_eq!(
            package_change(Some(PackageStatus::OutForDelivery), &item),
            None
        );
        assert_eq!(
            package_change(Some(PackageStatus::InTransit), &item),
            Some((
                "Raspberry Pi 5".into(),
                "Out for Delivery Today · DHL".into()
            ))
        );
        item.status = PackageStatus::Unknown;
        assert_eq!(package_change(Some(PackageStatus::InTransit), &item), None);
    }

    #[test]
    fn cheat_names_are_sanitised() {
        assert_eq!(
            sanitize_cheat_name("GPIO pinout.md").as_deref(),
            Some("GPIO-pinout.md")
        );
        assert_eq!(
            sanitize_cheat_name("../../etc/passwd.md").as_deref(),
            Some("passwd.md")
        );
        assert_eq!(
            sanitize_cheat_name("C:\\Users\\x\\keys.TXT").as_deref(),
            Some("keys.txt")
        );
        assert_eq!(
            sanitize_cheat_name("photo.JPEG").as_deref(),
            Some("photo.jpeg")
        );
        assert_eq!(
            sanitize_cheat_name(".hidden.md").as_deref(),
            Some("hidden.md")
        );
        assert_eq!(
            sanitize_cheat_name("naïve résumé.md").as_deref(),
            Some("nave-rsum.md")
        );
        for bad in [
            "",
            "notes",
            "evil.sh",
            "x.md.exe",
            ".md",
            "...md",
            "../",
            "a..b.md",
            &format!("{}.md", "a".repeat(90)),
        ] {
            assert_eq!(sanitize_cheat_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn cheat_sheets_seed_list_save_read_and_remove() {
        let data = tmp("cheats");
        let dir = cheat_dir(&data);
        assert!(seed_starter_sheets(&dir).unwrap());
        assert!(!seed_starter_sheets(&dir).unwrap(), "only the first time");
        let list = list_cheatsheets(&dir);
        assert_eq!(
            list.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["desktop-mode-keys.md", "pi5-gpio-pinout.md"]
        );
        assert_eq!(list[1].title, "Pi 5 GPIO pinout");
        let v = read_cheatsheet(&dir, "pi5-gpio-pinout.md");
        assert!(v.error.is_empty());
        let table = v.blocks.iter().find(|b| b.kind == MdKind::Table).unwrap();
        let row = table
            .text
            .lines()
            .find(|l| l.starts_with("17 "))
            .unwrap_or_default();
        assert!(
            row.contains(" 11 ")
                && row.contains("POWER button")
                && row.ends_with("[buttons] power"),
            "{}",
            table.text
        );

        assert!(save_cheatsheet(&dir, "x.png", b"not a png").is_err());
        assert!(save_cheatsheet(&dir, "x.md", &[0xff, 0xfe]).is_err());
        assert!(save_cheatsheet(&dir, "x.md", &vec![b'a'; CHEAT_MAX_BYTES + 1]).is_err());
        assert!(save_cheatsheet(&dir, "x.exe", b"hi").is_err());
        let png = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        assert_eq!(
            save_cheatsheet(&dir, "My Board.PNG", &png).unwrap(),
            "My-Board.png"
        );
        let img = read_cheatsheet(&dir, "My-Board.png");
        assert_eq!(img.kind, "image");
        assert!(img.image_path.ends_with("cheatsheets/My-Board.png"));
        assert_eq!(
            read_cheatsheet(&dir, "../state/deck.json").error,
            "Unknown cheat sheet"
        );
        assert_eq!(
            read_cheatsheet(&dir, "gone.md").error,
            "This cheat sheet is gone"
        );

        assert!(remove_cheatsheet(&dir, "My-Board.png").unwrap());
        assert!(!remove_cheatsheet(&dir, "My-Board.png").unwrap());
        assert!(
            dir.join(".removed/My-Board.png").is_file(),
            "kept aside, not destroyed"
        );
        assert_eq!(list_cheatsheets(&dir).len(), 2, "the bin is not listed");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn markdown_blocks_parse() {
        let md = "# Title\n\nSome **bold** and `code` with [a link](http://x).\nSecond line.\n\n## Lists\n- one\n- two\n  continued\n  - nested\n1. first\n2) second\n\n```sh\nls -la\n  indented\n```\n\n| Key | Action |\n|-----|:------:|\n| SUPER + Q | Close |\n| F | Full \\| screen |\n\n---\n> quoted\n> more\n#### Deep\n";
        let b = parse_markdown(md);
        let kinds: Vec<MdKind> = b.iter().map(|b| b.kind).collect();
        use MdKind::*;
        assert_eq!(
            kinds,
            [
                Heading, Paragraph, Heading, Bullet, Bullet, Bullet, Numbered, Numbered, Code,
                Table, Rule, Quote, Heading
            ]
        );
        assert_eq!((b[0].text.as_str(), b[0].level), ("Title", 1));
        assert_eq!(b[1].text, "Some bold and code with a link. Second line.");
        assert_eq!(b[4].text, "two continued");
        assert_eq!((b[5].level, b[5].marker.as_str()), (1, "•"));
        assert_eq!((b[7].marker.as_str(), b[7].text.as_str()), ("2.", "second"));
        assert_eq!(b[8].text, "ls -la\n  indented");
        assert_eq!(b[9].text, "Key        Action\n------------------------\nSUPER + Q  Close\nF          Full | screen");
        assert_eq!(b[11].text, "quoted more");
        assert_eq!(b[12].level, 3, "levels above 3 count as 3");
        assert!(parse_markdown("").is_empty());
        assert_eq!(parse_markdown("```\nunclosed").len(), 1);
    }

    #[test]
    fn deck_defaults_validate_and_wol_packet() {
        let d = default_deck();
        let actions: Vec<&TileAction> = d.iter().map(|t| &t.action).collect();
        for want in [
            TileAction::ScreenshotQr,
            TileAction::Wol,
            TileAction::RestartPc,
            TileAction::AudioSwitch,
            TileAction::LockPc,
        ] {
            assert!(actions.contains(&&want), "{want:?}");
        }
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(a, TileAction::Macro { .. }))
                .count(),
            2
        );
        assert_eq!(
            validate_deck(d.clone()).unwrap(),
            d,
            "defaults are valid as they are"
        );
        let json = serde_json::to_value(&d[5]).unwrap();
        assert_eq!(
            json["action"],
            serde_json::json!({"kind": "macro", "id": "media_pause"})
        );

        let mut two = vec![d[0].clone(), d[0].clone()];
        two[1].id = String::new();
        two[1].color = "red".into();
        let v = validate_deck(two).unwrap();
        assert_eq!(v[1].id, "screenshot-qr");
        assert_eq!(v[1].color, "#d99b5e");
        let mut bad = d[5].clone();
        bad.action = TileAction::Macro {
            id: "rm -rf /".into(),
        };
        assert!(validate_deck(vec![bad]).is_err());
        assert!(validate_deck(vec![d[0].clone(); DECK_MAX_TILES + 1]).is_err());

        assert_eq!(
            parse_mac("AA:bb:cc:dd:ee:0f"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x0f])
        );
        assert_eq!(parse_mac("aa-bb-cc-dd-ee-0f"), parse_mac("aabbccddee0f"));
        assert_eq!(parse_mac("aa:bb:cc"), None);
        assert_eq!(parse_mac("zz:bb:cc:dd:ee:ff"), None);
        let p = magic_packet([1, 2, 3, 4, 5, 6]);
        assert_eq!(&p[..6], &[0xff; 6]);
        for rep in 0..16 {
            assert_eq!(&p[6 + rep * 6..12 + rep * 6], &[1, 2, 3, 4, 5, 6]);
        }
        assert!(
            send_wol(&DesktopConfig::default()).is_err(),
            "no MAC configured"
        );
    }

    #[test]
    fn tickers_validate() {
        assert_eq!(normalize_ticker(" nvda ").as_deref(), Some("NVDA"));
        for ok in ["BTC-USD", "BRK.B", "^GSPC", "EURUSD=X", "7203.T"] {
            assert!(normalize_ticker(ok).is_some(), "{ok}");
        }
        for bad in [
            "",
            "-NVDA",
            "NVDA-",
            "AB CD",
            "TOOLONGTICKER1",
            "A/B",
            "<script>",
        ] {
            assert_eq!(normalize_ticker(bad), None, "{bad:?}");
        }
        assert_eq!(parse_pair("eur/usd"), Some(("EUR".into(), "USD".into())));
        assert_eq!(parse_pair("EUR/EUR"), None);
        assert_eq!(parse_pair("EURO/USD"), None);
    }

    #[test]
    fn yahoo_chart_parses_defensively() {
        let ok = r#"{"chart":{"result":[{"meta":{"currency":"USD","symbol":"NVDA","regularMarketPrice":181.5,
            "chartPreviousClose":175.0,"previousClose":176.0,"regularMarketTime":1765300000,"shortName":"NVIDIA Corporation"},
            "timestamp":[1,2,3,4],"indicators":{"quote":[{"close":[176.5,null,180.25,181.5]}]}}],"error":null}}"#;
        let q = parse_yahoo_chart(ok).unwrap();
        assert_eq!(
            (q.symbol.as_str(), q.name.as_str(), q.currency.as_str()),
            ("NVDA", "NVIDIA Corporation", "USD")
        );
        assert_eq!(q.price, 181.5);
        assert!(
            (q.change_pct - (181.5 - 176.0) / 176.0 * 100.0).abs() < 1e-9,
            "previousClose wins"
        );
        assert_eq!(q.spark, vec![176.5, 180.25, 181.5], "nulls are skipped");
        assert_eq!(q.at, 1_765_300_000);

        let no_prev = r#"{"chart":{"result":[{"meta":{"symbol":"X","regularMarketPrice":2.0},"indicators":{"quote":[{}]}}]}}"#;
        let q = parse_yahoo_chart(no_prev).unwrap();
        assert_eq!((q.change_pct, q.spark.clone()), (0.0, vec![2.0]));
        let long: Vec<String> = (1..=100).map(|i| i.to_string()).collect();
        let many = format!(
            r#"{{"chart":{{"result":[{{"meta":{{"symbol":"X","regularMarketPrice":100}},"indicators":{{"quote":[{{"close":[{}]}}]}}}}]}}}}"#,
            long.join(",")
        );
        let q = parse_yahoo_chart(&many).unwrap();
        assert_eq!(q.spark.len(), SPARK_POINTS);
        assert_eq!((q.spark[0], *q.spark.last().unwrap()), (1.0, 100.0));

        let err = r#"{"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}"#;
        assert!(parse_yahoo_chart(err)
            .unwrap_err()
            .to_string()
            .contains("delisted"));
        assert!(parse_yahoo_chart("<html>429</html>").is_err());
        assert!(
            parse_yahoo_chart(r#"{"chart":{"result":[{"meta":{"regularMarketPrice":0}}]}}"#)
                .is_err()
        );
    }

    #[test]
    fn frankfurter_series_parses() {
        let json = r#"{"amount":1.0,"base":"EUR","start_date":"2026-12-01","end_date":"2026-12-08",
            "rates":{"2026-12-08":{"CZK":25.0,"USD":1.06},"2026-12-01":{"CZK":25.4,"USD":1.04},"2026-12-05":{"CZK":25.2,"USD":1.05}}}"#;
        let rows = parse_frankfurter_series(json).unwrap();
        assert_eq!(rows.len(), 2);
        let czk = &rows[0];
        assert_eq!(
            (czk.symbol.as_str(), czk.currency.as_str(), czk.price),
            ("EUR/CZK", "CZK", 25.0)
        );
        assert_eq!(
            czk.spark,
            vec![25.4, 25.2, 25.0],
            "dates sorted oldest first"
        );
        assert!((czk.change_pct - (25.0 - 25.2) / 25.2 * 100.0).abs() < 1e-9);
        assert_eq!(rows[1].symbol, "EUR/USD");
        assert!(rows[1].at > 0);
        assert!(parse_frankfurter_series(r#"{"base":"EUR","rates":{}}"#).is_err());
        assert!(parse_frankfurter_series(r#"{"message":"not found"}"#).is_err());
    }

    #[test]
    fn watchlist_add_remove_persist() {
        let data = tmp("watch");
        let bus = Bus::new();
        let svc = SlidesService::new_in(bus.clone(), &Config::default(), &data);
        assert_eq!(
            svc.watchlist(),
            DEFAULT_WATCHLIST.map(String::from).to_vec()
        );
        assert!(svc.watch_add("bad ticker").is_err());
        let l = svc.watch_add("tsla").unwrap();
        assert_eq!(l.last().map(String::as_str), Some("TSLA"));
        assert_eq!(svc.watch_add("TSLA").unwrap().len(), 7, "no duplicates");
        assert!(svc.watch_remove("nvda").unwrap());
        assert!(!svc.watch_remove("nvda").unwrap());
        let again = SlidesService::new_in(bus, &Config::default(), &data);
        assert_eq!(
            again.watchlist(),
            ["AAPL", "GOOGL", "MSFT", "AMZN", "BTC-USD", "TSLA"]
        );
        for t in ["A", "B", "C", "D", "E", "F"] {
            let _ = again.watch_add(t);
        }
        assert!(again.watch_add("G").is_err(), "capped at {WATCHLIST_MAX}");
        let snap = again.market_snapshot();
        assert_eq!(
            snap.fx
                .iter()
                .map(|q| q.symbol.as_str())
                .collect::<Vec<_>>(),
            ["EUR/USD", "EUR/CZK"]
        );
        assert_eq!(snap.stocks.len(), WATCHLIST_MAX);
        assert_eq!(snap.stocks[0].at, 0, "never fetched");
        let _ = std::fs::remove_dir_all(data);
    }
}
