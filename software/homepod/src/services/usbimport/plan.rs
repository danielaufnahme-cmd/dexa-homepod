//! Which files are importable videos, where each one goes in the library, and scanning a mounted drive.

use std::path::{Path, PathBuf};

use crate::services::cinema::{find_season_episode, find_show_from_name, parse_season_dir};

use super::*;

/// Does this file name have a video extension that can be imported?
pub fn is_import_video(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMPORT_EXT.contains(&e.to_ascii_lowercase().as_str()))
}

/// One folder or file name that is safe to use as a single path part, else "Unsorted".
fn safe_component(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() || t == "." || t == ".." || t.starts_with('.') || t.contains(['/', '\0']) {
        "Unsorted".into()
    } else {
        t.to_owned()
    }
}

/// Where a file of the drive goes, from its path relative to the mount: `(is_series, path below the library folder)`.
/// `TV/Show/Season 1/e.mkv` -> series `Show/Season 1/e.mkv`; `Show.S01E02.mkv` -> series `Show/Show.S01E02.mkv`;
/// anything else -> movie `name.mkv`.
pub fn plan_dest(rel: &Path) -> (bool, PathBuf) {
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let Some(file) = parts.last() else {
        return (false, PathBuf::new());
    };
    let file = safe_component(file);
    let dirs = &parts[..parts.len() - 1];
    let stem = Path::new(&file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(i) = dirs.iter().rposition(|d| parse_season_dir(d).is_some()) {
        let show = if i > 0 {
            safe_component(&dirs[i - 1])
        } else {
            safe_component(&find_show_from_name(&stem))
        };
        return (
            true,
            PathBuf::from(show)
                .join(safe_component(&dirs[i]))
                .join(file),
        );
    }
    if find_season_episode(&stem).is_some() {
        let from_name = find_show_from_name(&stem);
        let show = if from_name != "Unsorted" {
            from_name
        } else {
            dirs.last().cloned().unwrap_or(from_name)
        };
        return (true, PathBuf::from(safe_component(&show)).join(file));
    }
    (false, PathBuf::from(file))
}

/// Video files below `mount` (relative paths, sorted, with their size). Symlinks are skipped (files and folders),
/// hidden entries and the Windows system folders too; bounded in depth and count.
pub fn scan_mount(mount: &Path) -> Vec<(PathBuf, u64)> {
    fn walk(dir: &Path, rel: &Path, depth: usize, out: &mut Vec<(PathBuf, u64)>) {
        if depth > MAX_DEPTH || out.len() >= MAX_ENTRIES {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if out.len() >= MAX_ENTRIES {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.')
                || name.eq_ignore_ascii_case("System Volume Information")
                || name.eq_ignore_ascii_case("$RECYCLE.BIN")
            {
                continue;
            }
            // `file_type` of a directory entry does not follow symlinks.
            let Ok(ft) = e.file_type() else { continue };
            let rel2 = rel.join(&name);
            if ft.is_dir() {
                walk(&e.path(), &rel2, depth + 1, out);
            } else if ft.is_file() && is_import_video(&name) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((rel2, size));
            }
        }
    }
    let mut out = Vec::new();
    walk(mount, Path::new(""), 0, &mut out);
    out
}
