//! The `LectureService`: sessions on disk, chunk storage and the processing flag.

use super::*;

pub struct LectureService {
    pub(super) bus: Bus,
    pub(super) root: PathBuf,
    pub(super) study_dir: PathBuf,
    pub(super) cfg: LecturesConfig,
    pub(super) slots: Vec<nt::Slot>,
    pub(super) state: Mutex<State>,
    pub(super) live: Mutex<Option<Live>>,
    pub(super) total_chunks: AtomicU32,
    pub(super) done_chunks: AtomicU32,
    pub(super) processing: AtomicBool,
    pub(super) balance: Mutex<Vec<(String, u32)>>,
    pub(super) last_calendar: Mutex<Option<Instant>>,
    pub(super) wake: tokio::sync::Notify,
}

pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub(super) fn now_unix() -> i64 {
    chrono::Local::now().timestamp()
}

/// A path below the study folder that is safe to open: `Subject/file.md`, nothing else.
pub(super) fn safe_rel(rel: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = rel.split('/').collect();
    let [dir, file] = parts.as_slice() else {
        return None;
    };
    let ok = |s: &str| {
        !s.is_empty() && !s.starts_with('.') && !s.contains(['\\', '\0', ':']) && !s.contains("..")
    };
    (ok(dir) && ok(file) && file.ends_with(".md")).then(|| ((*dir).to_owned(), (*file).to_owned()))
}

impl LectureService {
    pub fn new_in(bus: Bus, config: &Config, data_dir: &Path) -> Self {
        let cfg: LecturesConfig = config.section("lectures");
        let holder: SchoolTimetableHolder = config.section("school");
        let root = data_dir.join("lectures");
        let state = std::fs::read(root.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<State>(&b).ok())
            .unwrap_or_default();
        Self {
            bus,
            study_dir: data_dir.join("Study"),
            root,
            cfg,
            slots: nt::parse_timetable(&holder.timetable),
            state: Mutex::new(state),
            live: Mutex::new(None),
            total_chunks: AtomicU32::new(0),
            done_chunks: AtomicU32::new(0),
            processing: AtomicBool::new(false),
            balance: Mutex::new(Vec::new()),
            last_calendar: Mutex::new(None),
            wake: tokio::sync::Notify::new(),
        }
    }

    /// `<data_dir>/Study`: one folder per subject.
    pub fn study_dir(&self) -> PathBuf {
        self.study_dir.clone()
    }

    pub(super) fn session_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub(super) fn save_state(&self, st: &State) {
        match serde_json::to_vec_pretty(st) {
            Ok(b) => {
                if let Err(e) = write_atomic(&self.root.join("state.json"), &b) {
                    tracing::warn!("lectures: state not saved: {e:#}");
                }
            }
            Err(e) => tracing::warn!("lectures: state not saved: {e}"),
        }
    }

    pub(super) fn meta(&self, id: &str) -> Option<SessionMeta> {
        serde_json::from_slice(&std::fs::read(self.session_dir(id).join("meta.json")).ok()?).ok()
    }

    pub(super) fn save_meta(&self, m: &SessionMeta) -> Result<()> {
        write_atomic(
            &self.session_dir(&m.id).join("meta.json"),
            &serde_json::to_vec_pretty(m)?,
        )
    }

    /// Sessions that are not finished, oldest first.
    pub(super) fn open_sessions(&self) -> Vec<SessionMeta> {
        let mut v: Vec<SessionMeta> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| self.meta(&e.file_name().to_string_lossy()))
            .filter(|m| m.status != "done")
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Audio chunks of a session that wait for their transcript, in order.
    pub(super) fn pending_chunks(&self, id: &str) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.session_dir(id).join("audio"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                nt::is_audio_file(p)
                    && p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.starts_with("chunk_") && !s.ends_with(".dsp"))
            })
            .collect();
        v.sort();
        v
    }

    pub(super) fn text_dir(&self, id: &str) -> PathBuf {
        self.session_dir(id).join("text")
    }

    /// The transcript chunks of a session, in time order.
    pub(super) fn chunk_texts(&self, id: &str) -> Vec<ChunkText> {
        let mut v: Vec<ChunkText> = std::fs::read_dir(self.text_dir(id))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
            .collect();
        v.sort_by_key(|c: &ChunkText| c.start_s);
        v
    }

    /// Startup and after every note: delete the audio of every session whose note exists (the whole session folder),
    /// and photos nobody claimed for two days.
    pub fn purge_leftover_audio(&self) -> usize {
        let mut n = 0;
        for entry in std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if !path.is_dir() || path.file_name().is_some_and(|f| f == "inbox") {
                continue;
            }
            let id = entry.file_name().to_string_lossy().into_owned();
            let note_exists = self.meta(&id).is_some_and(|m| {
                m.status == "done" || (!m.note.is_empty() && self.study_dir.join(&m.note).is_file())
            });
            if note_exists {
                n += nt::cleanup(&path.join("audio"));
                let _ = std::fs::remove_dir_all(&path);
            }
        }
        for entry in std::fs::read_dir(self.root.join("inbox"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|e| e > Duration::from_secs(2 * 86_400));
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        n
    }

    pub(super) fn set_processing(&self, on: bool) {
        self.processing.store(on, Ordering::Relaxed);
    }
}
