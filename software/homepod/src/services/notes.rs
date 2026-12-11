//! Saved notes: the Markdown files in `<data_dir>/notes/` (written by the removed dictation mode, see
//! delete/removed-r5/REMOVED.md), which the Web Control Panel can still list, show, edit and delete.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::services::vision::is_safe_file_name;

/// A note file may be this large when edited from the panel.
const MAX_NOTE_BYTES: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NoteInfo {
    pub file: String,
    pub title: String,
    pub bytes: u64,
}

pub struct NotesService {
    dir: PathBuf,
}

impl NotesService {
    pub fn new_in(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("notes"),
        }
    }

    /// Saved notes, newest first.
    pub fn list(&self) -> Vec<NoteInfo> {
        let mut notes: Vec<NoteInfo> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let file = e.file_name().into_string().ok()?;
                if !file.ends_with(".md") || !is_safe_file_name(&file) {
                    return None;
                }
                let body = std::fs::read_to_string(e.path()).ok()?;
                Some(NoteInfo {
                    title: title_of(&body),
                    bytes: body.len() as u64,
                    file,
                })
            })
            .collect();
        notes.sort_by(|a, b| b.file.cmp(&a.file));
        notes
    }

    fn path_of(&self, file: &str) -> Option<PathBuf> {
        (file.ends_with(".md") && is_safe_file_name(file)).then(|| self.dir.join(file))
    }

    pub fn read(&self, file: &str) -> Option<String> {
        std::fs::read_to_string(self.path_of(file)?).ok()
    }

    /// Replace the text of an existing note (edited in the panel).
    pub fn write(&self, file: &str, text: &str) -> Result<()> {
        let path = self
            .path_of(file)
            .filter(|p| p.is_file())
            .context("No such note")?;
        anyhow::ensure!(text.len() <= MAX_NOTE_BYTES, "The note is too long");
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn remove(&self, file: &str) -> bool {
        self.path_of(file)
            .is_some_and(|p| std::fs::remove_file(p).is_ok())
    }
}

/// First words of the note body (after the "# Note …" heading) as its title.
fn title_of(body: &str) -> String {
    let first = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("Empty note");
    let short: String = first.chars().take(60).collect();
    if short.len() < first.len() {
        format!("{short}…")
    } else {
        short
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_note_is_listed_edited_and_removed() {
        let dir = std::env::temp_dir().join(format!("homepod-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let notes = NotesService::new_in(&dir);
        assert!(notes.list().is_empty());
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let file = "note-20261209-101500.md";
        std::fs::write(
            dir.join("notes").join(file),
            "# Note 2026-12-09 10:15\n\nFirst idea. Second idea.\n",
        )
        .unwrap();
        assert_eq!(notes.list()[0].title, "First idea. Second idea.");

        notes.write(file, "# Edited\n\nNew text\n").unwrap();
        assert_eq!(notes.list()[0].title, "New text");
        assert!(notes.write("../x.md", "no").is_err());
        assert!(notes.write("note-missing.md", "no").is_err());
        assert!(notes.read("../state/prefs.toml").is_none());
        assert!(notes.remove(file));
        assert!(notes.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
