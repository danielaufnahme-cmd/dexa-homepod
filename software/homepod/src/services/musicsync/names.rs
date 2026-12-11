//! Pure helpers: safe file names, eviction planning, file title splitting, free space.

use super::*;

/// A file name that cannot leave its folder: no separators, no control characters, no leading dot.
pub fn safe_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let mut out: String = trimmed.chars().take(110).collect();
    if out.is_empty() {
        out = "track".into();
    }
    out
}

/// "Artist - Title [id].ext", safe.
pub fn track_file_name(t: &Track, ext: &str) -> String {
    let ext = if AUDIO_EXT.contains(&ext) { ext } else { "m4a" };
    let base = if t.artist.trim().is_empty() {
        t.title.clone()
    } else {
        format!("{} - {}", t.artist, t.title)
    };
    format!(
        "{} [{}].{ext}",
        safe_name(&base),
        safe_name(&t.id).replace(' ', "_")
    )
}

/// True when `rel` is a relative path of plain names only (no `..`, no root, no drive).
pub fn is_safe_rel(rel: &str) -> bool {
    use std::path::Component;
    !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvictView {
    pub id: String,
    pub bytes: u64,
    pub pinned: bool,
    pub last_played: i64,
}

/// Which songs to delete so that `used + incoming <= budget`. Least recently played first; pinned and
/// `protect`ed (playing now) songs are never chosen. `fits` is false when that is not possible.
pub fn plan_eviction(
    entries: &[EvictView],
    budget: u64,
    incoming: u64,
    protect: &[String],
) -> (Vec<String>, bool) {
    if budget == 0 {
        return (vec![], true);
    }
    // The budget is for what can be evicted: pinned songs do not count against it.
    let mut used: u64 = entries
        .iter()
        .filter(|e| !e.pinned)
        .map(|e| e.bytes)
        .sum::<u64>()
        + incoming;
    let mut candidates: Vec<&EvictView> = entries
        .iter()
        .filter(|e| !e.pinned && !protect.contains(&e.id))
        .collect();
    candidates.sort_by_key(|e| (e.last_played, e.id.clone()));
    let mut out = Vec::new();
    for c in candidates {
        if used <= budget {
            break;
        }
        used = used.saturating_sub(c.bytes);
        out.push(c.id.clone());
    }
    (out, used <= budget)
}

/// "Artist - Title.mp3" or "Title.mp3" -> (artist, title).
pub fn split_file_title(stem: &str) -> (String, String) {
    let stem = stem.rsplit_once(" [").map(|(a, _)| a).unwrap_or(stem);
    match stem.split_once(" - ") {
        Some((a, t)) => (a.trim().to_owned(), t.trim().to_owned()),
        None => (String::new(), stem.trim().to_owned()),
    }
}

pub(super) fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(super) fn free_bytes(dir: &Path) -> u64 {
    let mut p = dir;
    while !p.exists() {
        match p.parent() {
            Some(x) => p = x,
            None => return u64::MAX,
        }
    }
    let Ok(c) = std::ffi::CString::new(p.to_string_lossy().as_bytes()) else {
        return u64::MAX;
    };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } == 0 {
        (s.f_bavail as u64).saturating_mul(s.f_frsize as u64)
    } else {
        u64::MAX
    }
}
