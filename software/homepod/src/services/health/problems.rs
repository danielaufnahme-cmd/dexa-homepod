//! The problem log behind the Health page: a bounded in-memory ring plus a small rotating file under `<data>/health/`.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Entries kept in memory.
pub const RING_MAX: usize = 100;
/// One log file may grow to this size, then it becomes `health.log.1` (the older `.1` is overwritten): 2 x 512 KB.
pub const LOG_FILE_MAX: u64 = 512 * 1024;
pub(super) const MESSAGE_MAX: usize = 200;
/// The same problem again within this many seconds only raises the counter.
pub(super) const REPEAT_WINDOW_S: i64 = 60;

/// What kind of problem: "service", "network", "guard", "config", "restart", "update", "backup".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    /// Unix seconds.
    pub at: i64,
    pub kind: String,
    /// The part that reports it ("watchdog", "guards", "backup", ...).
    pub source: String,
    /// One plain sentence. Never holds secrets, mail or message text.
    pub message: String,
    #[serde(default = "one")]
    pub count: u32,
}

pub(super) fn one() -> u32 {
    1
}

impl Problem {
    /// "14:05" today, "09.12. 14:05" for an older day.
    pub fn when_text(&self, now: i64) -> String {
        use chrono::TimeZone;
        let Some(t) = chrono::Local.timestamp_opt(self.at, 0).single() else {
            return String::new();
        };
        let same_day = chrono::Local
            .timestamp_opt(now, 0)
            .single()
            .is_some_and(|n| n.date_naive() == t.date_naive());
        t.format(if same_day { "%H:%M" } else { "%d.%m. %H:%M" })
            .to_string()
    }
}

/// Make a problem text safe to store and show: one line, no secrets, no e-mail addresses, no long token-like
/// strings, no URL query strings, at most 200 characters. The secret check is the same one the backup uses.
pub fn sanitize(text: &str) -> String {
    if crate::services::backup::contains_secret(text) {
        return "(details hidden: they looked like a key or password)".to_owned();
    }
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let words: Vec<String> = one_line
        .split(' ')
        .map(|w| {
            let core = w.trim_matches(|c: char| ",.;:()[]\"'".contains(c));
            if core.contains('@') && core.contains('.') && !core.contains("://") {
                return "<address>".to_owned();
            }
            let w = match w.split_once('?') {
                Some((head, _)) if w.contains("://") => head.to_owned(),
                _ => w.to_owned(),
            };
            if w.len() >= 32
                && w.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || "-_+/=".contains(*c))
                    .count()
                    == w.len()
                && !w.contains("://")
                && !w.starts_with('/')
            {
                "<hidden>".to_owned()
            } else {
                w
            }
        })
        .collect();
    let joined = words.join(" ");
    if joined.chars().count() > MESSAGE_MAX {
        format!(
            "{}...",
            joined.chars().take(MESSAGE_MAX).collect::<String>()
        )
    } else {
        joined
    }
}

pub struct ProblemLog {
    ring: Mutex<VecDeque<Problem>>,
    file: Option<PathBuf>,
    file_max: u64,
}

impl ProblemLog {
    /// A log that keeps its file in `dir` (None = memory only). Entries of earlier runs are read back.
    pub fn new(dir: Option<&Path>, file_max: u64) -> Self {
        let file = dir.map(|d| d.join("health.log"));
        let mut ring = VecDeque::new();
        if let Some(f) = &file {
            let mut lines = Vec::new();
            for p in [f.with_extension("log.1"), f.clone()] {
                if let Ok(text) = std::fs::read_to_string(&p) {
                    lines.extend(
                        text.lines()
                            .filter_map(|l| serde_json::from_str::<Problem>(l).ok()),
                    );
                }
            }
            let skip = lines.len().saturating_sub(RING_MAX);
            ring.extend(lines.into_iter().skip(skip));
        }
        Self {
            ring: Mutex::new(ring),
            file,
            file_max,
        }
    }

    /// Record a problem (sanitized). The same text again within a minute only counts up.
    pub fn report_at(&self, at: i64, kind: &str, source: &str, message: &str) {
        let message = sanitize(message);
        let entry = {
            let mut ring = self.ring.lock().unwrap();
            if let Some(last) = ring.back_mut() {
                if last.source == source
                    && last.kind == kind
                    && last.message == message
                    && at - last.at <= REPEAT_WINDOW_S
                {
                    last.count += 1;
                    last.at = at;
                    return;
                }
            }
            let p = Problem {
                at,
                kind: kind.to_owned(),
                source: source.to_owned(),
                message,
                count: 1,
            };
            if ring.len() >= RING_MAX {
                ring.pop_front();
            }
            ring.push_back(p.clone());
            p
        };
        if let Err(e) = self.append(&entry) {
            tracing::debug!("health log file: {e}");
        }
    }

    fn append(&self, p: &Problem) -> std::io::Result<()> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if std::fs::metadata(path).is_ok_and(|m| m.len() >= self.file_max) {
            std::fs::rename(path, path.with_extension("log.1"))?;
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        writeln!(f, "{}", serde_json::to_string(p).unwrap_or_default())
    }

    /// The newest `n` problems, newest first.
    pub fn recent(&self, n: usize) -> Vec<Problem> {
        self.ring
            .lock()
            .unwrap()
            .iter()
            .rev()
            .take(n)
            .cloned()
            .collect()
    }
}

pub(super) static LOG: OnceLock<ProblemLog> = OnceLock::new();

/// Start the log in `<data_dir>/health/` and note the start-up. Call once.
pub fn init_log(data_dir: &Path) {
    let log = LOG.get_or_init(|| ProblemLog::new(Some(&data_dir.join("health")), LOG_FILE_MAX));
    log.report_at(
        chrono::Local::now().timestamp(),
        "restart",
        "homepod",
        "HomePod started",
    );
}

/// The one function other services call to say that something failed. Safe to call from anywhere, also
/// before `init_log` (then the entry is only kept in memory).
pub fn report(kind: &str, source: &str, message: &str) {
    LOG.get_or_init(|| ProblemLog::new(None, LOG_FILE_MAX))
        .report_at(chrono::Local::now().timestamp(), kind, source, message);
}

pub fn recent_problems(n: usize) -> Vec<Problem> {
    LOG.get().map(|l| l.recent(n)).unwrap_or_default()
}
