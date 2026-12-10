//! Dictation / brainstorm notepad (#18).
//!
//! "Take a voice note" (or "brainstorm mode") starts continuous listening: everything said is
//! added to the note and shown live on the screen until "finish note" or the Save button.
//! Notes are timestamped Markdown files in `<data_dir>/notes/`, which the Web Control Panel can
//! show, edit and send to Telegram.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::bus::{Bus, Event};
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
    bus: Bus,
    dir: PathBuf,
    /// The note being dictated (None = not dictating).
    draft: Mutex<Option<String>>,
}

/// What a sentence heard during dictation means.
#[derive(Debug, Clone, PartialEq)]
pub enum Dictated {
    /// More text for the note.
    Text(String),
    /// "finish note": text said before the phrase (may be empty), and whether to send to Telegram.
    Finish {
        text: String,
        telegram: bool,
    },
    Cancel,
}

const FINISH: [&str; 9] = [
    "finish note",
    "finish the note",
    "end note",
    "save note",
    "save the note",
    "stop dictation",
    "notiz beenden",
    "notiz speichern",
    "ukonci poznamku",
];
const CANCEL: [&str; 4] = [
    "cancel note",
    "discard note",
    "delete note",
    "notiz verwerfen",
];

fn plain(text: &str) -> String {
    let lower: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    lower.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn classify(heard: &str) -> Dictated {
    let p = plain(heard);
    if CANCEL.iter().any(|c| p == *c) {
        return Dictated::Cancel;
    }
    for phrase in FINISH {
        if let Some(at) = p.rfind(phrase) {
            // Only at the end of what was said: "…and then finish note [and send it to telegram]".
            let tail = p[at + phrase.len()..].trim();
            let telegram = tail.contains("telegram");
            if tail.is_empty() || telegram {
                // Cut the same number of words from the original, to keep its capitals and commas.
                let keep = p[..at].split_whitespace().count();
                let text = heard
                    .split_whitespace()
                    .take(keep)
                    .collect::<Vec<_>>()
                    .join(" ");
                return Dictated::Finish { text, telegram };
            }
        }
    }
    Dictated::Text(heard.trim().to_owned())
}

/// The phrases that start dictation.
pub fn is_start_phrase(clean: &str) -> bool {
    [
        "take a voice note",
        "take a note",
        "voice note",
        "brainstorm mode",
        "start dictation",
        "dictation mode",
        "notiz aufnehmen",
        "diktiermodus",
        "zapis poznamku",
    ]
    .iter()
    .any(|p| clean == *p || (clean.split_whitespace().count() <= 6 && clean.contains(p)))
}

impl NotesService {
    pub fn new_in(bus: Bus, data_dir: &Path) -> Self {
        Self {
            bus,
            dir: data_dir.join("notes"),
            draft: Mutex::new(None),
        }
    }

    pub fn is_active(&self) -> bool {
        self.draft.lock().unwrap().is_some()
    }

    pub fn draft(&self) -> Option<String> {
        self.draft.lock().unwrap().clone()
    }

    pub fn emit(&self) {
        let d = self.draft();
        self.bus.emit(Event::Dictation {
            active: d.is_some(),
            text: d.unwrap_or_default(),
        });
    }

    pub fn start(&self) {
        self.draft.lock().unwrap().get_or_insert_with(String::new);
        self.bus.emit(Event::WakeScreen);
        self.emit();
    }

    pub fn append(&self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if let Some(d) = self.draft.lock().unwrap().as_mut() {
            if !d.is_empty() {
                d.push(' ');
            }
            d.push_str(text);
        }
        self.emit();
    }

    pub fn cancel(&self) {
        *self.draft.lock().unwrap() = None;
        self.emit();
    }

    /// End dictation and save the note. `Ok(None)` when nothing was said.
    pub fn finish(&self) -> Result<Option<NoteInfo>> {
        let text = self.draft.lock().unwrap().take().unwrap_or_default();
        self.emit();
        if text.trim().is_empty() {
            return Ok(None);
        }
        let now = chrono::Local::now();
        let file = format!("note-{}.md", now.format("%Y%m%d-%H%M%S"));
        let body = format!(
            "# Note {}\n\n{}\n",
            now.format("%Y-%m-%d %H:%M"),
            text.trim()
        );
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.dir.join(&file), &body)?;
        Ok(Some(NoteInfo {
            title: title_of(&body),
            bytes: body.len() as u64,
            file,
        }))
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
    fn dictation_phrases() {
        assert_eq!(
            classify("Buy more solder."),
            Dictated::Text("Buy more solder.".into())
        );
        assert_eq!(
            classify("Finish note."),
            Dictated::Finish {
                text: String::new(),
                telegram: false
            }
        );
        assert_eq!(
            classify("Order the display, then finish note"),
            Dictated::Finish {
                text: "Order the display, then".into(),
                telegram: false
            }
        );
        assert_eq!(
            classify("save the note and send it to Telegram"),
            Dictated::Finish {
                text: String::new(),
                telegram: true
            }
        );
        // The phrase in the middle of a sentence is just text.
        assert!(matches!(
            classify("I will finish note taking later today"),
            Dictated::Text(_)
        ));
        assert_eq!(classify("cancel note"), Dictated::Cancel);
        assert!(is_start_phrase("take a voice note"));
        assert!(is_start_phrase("please start brainstorm mode"));
        assert!(!is_start_phrase(
            "what is a voice note and how do people use them in everyday life"
        ));
    }

    #[test]
    fn a_note_is_dictated_saved_edited_and_removed() {
        let dir = std::env::temp_dir().join(format!("homepot-notes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let notes = NotesService::new_in(bus, &dir);

        notes.append("ignored while not dictating");
        assert!(notes.finish().unwrap().is_none());
        while rx.try_recv().is_ok() {}

        notes.start();
        notes.append("First idea.");
        notes.append("  Second idea.  ");
        let mut last = None;
        while let Ok(ev) = rx.try_recv() {
            last = Some(ev);
        }
        assert_eq!(
            last,
            Some(Event::Dictation {
                active: true,
                text: "First idea. Second idea.".into()
            })
        );

        let saved = notes.finish().unwrap().unwrap();
        assert!(!notes.is_active());
        assert_eq!(saved.title, "First idea. Second idea.");
        let body = notes.read(&saved.file).unwrap();
        assert!(body.starts_with("# Note 20") && body.ends_with("First idea. Second idea.\n"));

        notes.write(&saved.file, "# Edited\n\nNew text\n").unwrap();
        assert_eq!(notes.list()[0].title, "New text");
        assert!(notes.write("../x.md", "no").is_err());
        assert!(notes.write("note-missing.md", "no").is_err());
        assert!(notes.read("../state/prefs.toml").is_none());
        assert!(notes.remove(&saved.file));
        assert!(notes.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
