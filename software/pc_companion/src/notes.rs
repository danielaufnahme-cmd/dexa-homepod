//! Voice notes: Markdown from the HomePod is appended to a dated file inside
//! the configured inbox folder. Names are sanitised; nothing leaves the folder.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use dexa_link::MAX_MARKDOWN_BYTES;

/// Keep ASCII letters, digits, `-` and `_`; everything else becomes `_`.
pub fn sanitize_component(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// `YYYY-MM-DD` from the start of an ISO-8601 string, if it really is one.
pub fn date_of(created: &str) -> Option<String> {
    let d: Vec<char> = created.chars().take(10).collect();
    let ok = d.len() == 10
        && d.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    ok.then(|| d.into_iter().collect())
}

/// `HH:MM` from `YYYY-MM-DDTHH:MM...`, if present.
pub fn time_of(created: &str) -> Option<String> {
    let t: Vec<char> = created.chars().skip(11).take(5).collect();
    let ok = t.len() == 5
        && t.iter().enumerate().all(|(i, c)| {
            if i == 2 {
                *c == ':'
            } else {
                c.is_ascii_digit()
            }
        });
    ok.then(|| t.into_iter().collect())
}

/// Today's date (UTC) as `YYYY-MM-DD`, for notes without a usable timestamp.
pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Why a note was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum NoteError {
    /// Empty markdown.
    Empty,
    /// Over [`MAX_MARKDOWN_BYTES`].
    TooLarge,
    /// The target would not be a plain file directly inside the inbox.
    OutsideInbox,
    /// I/O failure.
    Io(String),
}

impl std::fmt::Display for NoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoteError::Empty => write!(f, "empty note"),
            NoteError::TooLarge => write!(f, "note too large"),
            NoteError::OutsideInbox => write!(f, "note path is outside the inbox"),
            NoteError::Io(e) => write!(f, "{e}"),
        }
    }
}

/// True if `path` is `inbox/<one plain name>`.
pub fn is_directly_inside(inbox: &Path, path: &Path) -> bool {
    match path.strip_prefix(inbox) {
        Ok(rel) => {
            let comps: Vec<_> = rel.components().collect();
            comps.len() == 1 && matches!(comps[0], Component::Normal(_))
        }
        Err(_) => false,
    }
}

/// `inbox/voice-YYYY-MM-DD.md`. A `created` that is not a clean date falls
/// back to `today`; nothing from it is used in the path except digits and `-`.
pub fn note_path(inbox: &Path, created: &str, today: &str) -> Result<PathBuf, NoteError> {
    let date = date_of(created).unwrap_or_else(|| sanitize_component(today));
    let path = inbox.join(format!("voice-{}.md", sanitize_component(&date)));
    if is_directly_inside(inbox, &path) {
        Ok(path)
    } else {
        Err(NoteError::OutsideInbox)
    }
}

/// The text appended for one note.
pub fn format_entry(markdown: &str, created: &str) -> String {
    let heading = time_of(created).unwrap_or_else(|| "note".into());
    let body: String = markdown.chars().filter(|c| *c != '\0').collect();
    format!("## {heading}\n\n{}\n\n", body.trim())
}

/// Append a note to today's/the dated file. Returns the file path.
pub fn append_note(inbox: &Path, markdown: &str, created: &str) -> Result<PathBuf, NoteError> {
    if markdown.trim().is_empty() {
        return Err(NoteError::Empty);
    }
    if markdown.len() > MAX_MARKDOWN_BYTES {
        return Err(NoteError::TooLarge);
    }
    let path = note_path(inbox, created, &today_utc())?;
    std::fs::create_dir_all(inbox).map_err(|e| NoteError::Io(e.to_string()))?;
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(NoteError::OutsideInbox);
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| NoteError::Io(e.to_string()))?;
    f.write_all(format_entry(markdown, created).as_bytes())
        .map_err(|e| NoteError::Io(e.to_string()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitises_names() {
        assert_eq!(sanitize_component("../../etc/passwd"), "______etc_passwd");
        assert_eq!(sanitize_component("a b/c.md"), "a_b_c_md");
        assert_eq!(sanitize_component("2026-12-09"), "2026-12-09");
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(
            date_of("2026-12-09T10:15:00Z").as_deref(),
            Some("2026-12-09")
        );
        assert_eq!(date_of("../../x"), None);
        assert_eq!(date_of("2026-1-09xxxx"), None);
        assert_eq!(time_of("2026-12-09T10:15:00Z").as_deref(), Some("10:15"));
        assert_eq!(time_of("2026-12-09"), None);
    }

    #[test]
    fn civil_dates_are_right() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_431), (2025, 12, 9));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(today_utc().len(), 10);
    }

    #[test]
    fn traversal_cannot_leave_the_inbox() {
        let inbox = Path::new("/home/u/Notes/Inbox");
        for evil in [
            "../../.bashrc",
            "/etc/passwd",
            "..",
            "2026-12-09/../../x",
            "\u{0}",
        ] {
            let p = note_path(inbox, evil, "2026-12-09").unwrap();
            assert!(is_directly_inside(inbox, &p), "{evil} -> {p:?}");
            assert_eq!(p, inbox.join("voice-2026-12-09.md"));
        }
        assert!(!is_directly_inside(inbox, &inbox.join("../x.md")));
        assert!(!is_directly_inside(inbox, &inbox.join("a/b.md")));
        assert!(!is_directly_inside(inbox, Path::new("/etc/passwd")));
        assert!(!is_directly_inside(inbox, inbox));
    }

    #[test]
    fn appends_to_a_dated_file() {
        let inbox = std::env::temp_dir().join(format!("dexa-inbox-test-{}", std::process::id()));
        let p = append_note(&inbox, "# Idee\nText", "2026-12-09T10:15:00Z").unwrap();
        append_note(&inbox, "zweite", "2026-12-09T11:00:00Z").unwrap();
        assert_eq!(p, inbox.join("voice-2026-12-09.md"));
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("## 10:15\n\n# Idee\nText"));
        assert!(text.contains("## 11:00\n\nzweite"));
        assert_eq!(
            append_note(&inbox, "  ", "2026-12-09").unwrap_err(),
            NoteError::Empty
        );
        let big = "x".repeat(MAX_MARKDOWN_BYTES + 1);
        assert_eq!(
            append_note(&inbox, &big, "2026-12-09").unwrap_err(),
            NoteError::TooLarge
        );
        // A symlink in place of the note file is refused.
        let link = inbox.join("voice-2026-01-01.md");
        std::os::unix::fs::symlink("/etc/hostname", &link).unwrap();
        assert_eq!(
            append_note(&inbox, "x", "2026-01-01").unwrap_err(),
            NoteError::OutsideInbox
        );
        let _ = std::fs::remove_dir_all(&inbox);
    }
}
