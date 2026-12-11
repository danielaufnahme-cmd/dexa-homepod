//! `MeetingService`: stored meetings, settings and the shared state of a recording.

use super::*;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub id: String,
    /// "2026-12-08 14:03"
    pub date: String,
    pub duration_s: u64,
    /// Registered users the camera recognized around the meeting.
    pub participants: Vec<String>,
    /// "recording" | "stopped" (waiting for transcripts or the summary) | "done"
    pub status: String,
    pub title: String,
    /// Speaker labels renamed by the user, e.g. "Speaker 1" -> "Dad".
    pub speakers: BTreeMap<String, String>,
    pub summary_attempts: u32,
    /// "★ Important Moment" bookmarks: seconds from the start of the recording.
    pub moments: Vec<u64>,
    /// Language of this meeting's summary: "EN" | "DE" | "CS" | "ES"; "" = the default setting.
    pub summary_language: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub meeting: String,
    pub chunk: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeetingSettings {
    /// Privacy: remove the audio chunks once the summary is saved.
    pub delete_audio_after_summary: bool,
    /// Default language of new summaries: "EN" | "DE" | "CS" | "ES", whatever language was spoken.
    pub summary_language: String,
}

impl Default for MeetingSettings {
    fn default() -> Self {
        Self {
            delete_audio_after_summary: false,
            summary_language: "EN".into(),
        }
    }
}

/// "en" / "English" / "deutsch" / "CS" ... to the code `EN | DE | CS | ES`.
pub fn normalize_language(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().as_str() {
        "en" | "english" | "englisch" => Some("EN"),
        "de" | "german" | "deutsch" => Some("DE"),
        "cs" | "cz" | "czech" | "čeština" | "tschechisch" => Some("CS"),
        "es" | "spanish" | "español" | "spanisch" => Some("ES"),
        _ => None,
    }
}

pub(super) fn language_name(code: &str) -> &'static str {
    match code {
        "DE" => "German",
        "CS" => "Czech",
        "ES" => "Spanish",
        _ => "English",
    }
}

pub(super) struct Live {
    pub(super) id: String,
    pub(super) started: Instant,
    pub(super) stop: Arc<AtomicBool>,
}

pub struct MeetingService {
    bus: Bus,
    pub(super) dir: PathBuf,
    settings_path: PathBuf,
    settings: Mutex<MeetingSettings>,
    pub(super) live: Mutex<Option<Live>>,
    /// Bookmarks of the meeting that is recording now (seconds from its start).
    pub(super) moments: Mutex<Vec<u64>>,
    /// Meetings whose summary is being written right now.
    pub(super) summarizing: Mutex<Vec<String>>,
    pending_lock: Mutex<()>,
    pub(super) wake: tokio::sync::Notify,
    /// Questions and answers of the "Ask" tab per meeting, this session only (see `ask.rs`).
    pub(super) ask_history: super::ask::AskHistory,
}

pub(super) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

pub(super) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(value)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

impl MeetingService {
    pub fn new_in(bus: Bus, data_dir: &Path) -> Self {
        let settings_path = data_dir.join("state").join("meetings.toml");
        let settings = std::fs::read_to_string(&settings_path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            bus,
            dir: data_dir.join("meetings"),
            settings_path,
            settings: Mutex::new(settings),
            live: Mutex::new(None),
            moments: Mutex::new(Vec::new()),
            summarizing: Mutex::new(Vec::new()),
            pending_lock: Mutex::new(()),
            wake: tokio::sync::Notify::new(),
            ask_history: Default::default(),
        }
    }

    pub fn settings(&self) -> MeetingSettings {
        self.settings.lock().unwrap().clone()
    }

    /// Default summary language for new summaries.
    pub fn set_default_language(&self, code: &str) -> Result<MeetingSettings> {
        let code = normalize_language(code).context("Languages: EN, DE, CS, ES")?;
        let mut s = self.settings.lock().unwrap();
        s.summary_language = code.into();
        if let Some(dir) = self.settings_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.settings_path, toml::to_string(&*s)?)?;
        Ok(s.clone())
    }

    /// Language of one meeting's summary ("" = back to the default). Takes effect when the summary is (re)written.
    pub fn set_meeting_language(&self, id: &str, code: &str) -> Result<()> {
        let code = if code.trim().is_empty() {
            ""
        } else {
            normalize_language(code).context("Languages: EN, DE, CS, ES")?
        };
        let mut meta = self.meta(id).context("No such meeting")?;
        meta.summary_language = code.into();
        self.save_meta(&meta)
    }

    pub fn set_delete_audio(&self, on: bool) -> Result<MeetingSettings> {
        let mut s = self.settings.lock().unwrap();
        s.delete_audio_after_summary = on;
        if let Some(dir) = self.settings_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.settings_path, toml::to_string(&*s)?)?;
        Ok(s.clone())
    }

    /// The folder of a meeting, only for a well-formed id of an existing meeting.
    pub fn meeting_dir(&self, id: &str) -> Option<PathBuf> {
        if !is_safe_file_name(id) || id == "pending.json" {
            return None;
        }
        let dir = self.dir.join(id);
        dir.join("meta.json").is_file().then_some(dir)
    }

    pub fn meta(&self, id: &str) -> Option<Meta> {
        read_json(&self.meeting_dir(id)?.join("meta.json"))
    }

    pub(super) fn save_meta(&self, meta: &Meta) -> Result<()> {
        let dir = self.dir.join(&meta.id);
        std::fs::create_dir_all(&dir)?;
        write_json(&dir.join("meta.json"), meta)
    }

    pub fn summary(&self, id: &str) -> Option<Summary> {
        read_json(&self.meeting_dir(id)?.join("summary.json"))
    }

    pub fn transcript(&self, id: &str) -> String {
        self.meeting_dir(id)
            .and_then(|d| std::fs::read_to_string(d.join("transcript.txt")).ok())
            .unwrap_or_default()
    }

    /// Every meeting, newest first (ids start with the date and time).
    pub fn all(&self) -> Vec<Meta> {
        let mut metas: Vec<Meta> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| read_json(&e.path().join("meta.json")))
            .collect();
        metas.sort_by(|a, b| b.id.cmp(&a.id));
        metas
    }

    /// Finished summaries, newest first. With `query`: only those where every word of it occurs
    /// in the title, the summary or the transcript.
    pub fn list(&self, query: &str) -> Vec<MeetingBrief> {
        let words: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        self.all()
            .into_iter()
            .filter(|m| m.status == "done")
            .filter(|m| {
                if words.is_empty() {
                    return true;
                }
                let hay = format!(
                    "{}\n{}\n{}",
                    m.title,
                    self.meeting_dir(&m.id)
                        .and_then(|d| std::fs::read_to_string(d.join("summary.md")).ok())
                        .unwrap_or_default(),
                    self.transcript(&m.id)
                )
                .to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .map(|m| MeetingBrief {
                id: m.id,
                title: m.title,
                date: m.date,
                duration_s: m.duration_s,
            })
            .collect()
    }

    pub fn detail(&self, id: &str) -> Option<MeetingDetail> {
        let (meta, s) = (self.meta(id)?, self.summary(id)?);
        Some(MeetingDetail {
            id: meta.id,
            title: s.title,
            date: meta.date,
            duration_s: meta.duration_s,
            key_points: s.key_points,
            decisions: s.decisions,
            action_items: s.action_items,
            transcript: self.transcript(id),
        })
    }

    pub fn summary_md(&self, id: &str) -> String {
        self.meeting_dir(id)
            .and_then(|d| std::fs::read_to_string(d.join("summary.md")).ok())
            .unwrap_or_default()
    }

    pub fn emit_list(&self) {
        self.bus.emit(Event::MeetingsUpdated);
        self.bus.emit(Event::MeetingList(self.list("")));
    }

    /// Knob switch: bookmark "now" in the running recording. Returns its time in seconds, or None when
    /// nothing is recording. Stored with the meeting right away.
    pub fn add_moment(&self) -> Option<u64> {
        let (id, at) = {
            let live = self.live.lock().unwrap();
            let l = live.as_ref()?;
            (l.id.clone(), l.started.elapsed().as_secs())
        };
        self.moments.lock().unwrap().push(at);
        if let Some(mut meta) = self.meta(&id) {
            meta.moments = self.moments.lock().unwrap().clone();
            let _ = self.save_meta(&meta);
        }
        Some(at)
    }

    pub fn state(&self) -> (bool, bool, u64) {
        let live = self.live.lock().unwrap();
        let elapsed = live.as_ref().map_or(0, |l| l.started.elapsed().as_secs());
        (
            live.is_some(),
            !self.summarizing.lock().unwrap().is_empty(),
            elapsed,
        )
    }

    pub fn emit_state(&self) {
        let (recording, summarizing, elapsed_s) = self.state();
        self.bus.emit(Event::MeetingState {
            recording,
            summarizing,
            elapsed_s,
        });
    }

    /// Rename a speaker in the transcript and the summary of one meeting.
    pub fn rename_speaker(&self, id: &str, from: &str, to: &str) -> Result<()> {
        let dir = self.meeting_dir(id).context("No such meeting")?;
        let (from, to) = (from.trim(), to.trim());
        anyhow::ensure!(
            !from.is_empty() && !to.is_empty(),
            "Give the old and the new name"
        );
        anyhow::ensure!(
            to.chars().count() <= 40 && !to.contains(['\n', ':']),
            "The new name must be short, without a colon"
        );
        anyhow::ensure!(
            self.transcript(id).contains(from),
            "\"{from}\" does not occur in this meeting"
        );
        for file in ["transcript.txt", "summary.md", "summary.json"] {
            let path = dir.join(file);
            if let Ok(text) = std::fs::read_to_string(&path) {
                // In JSON the name sits inside strings: keep it valid.
                let safe_to = if file.ends_with(".json") {
                    to.replace(['"', '\\'], "")
                } else {
                    to.to_owned()
                };
                std::fs::write(&path, rename_in(&text, from, &safe_to))?;
            }
        }
        if let Some(mut meta) = self.meta(id) {
            // Remember it under the original "Speaker N" label.
            let original = meta
                .speakers
                .iter()
                .find(|(_, v)| v.as_str() == from)
                .map(|(k, _)| k.clone())
                .unwrap_or_else(|| from.to_owned());
            meta.speakers.insert(original, to.to_owned());
            if let Some(s) = self.summary(id) {
                meta.title = s.title;
            }
            self.save_meta(&meta)?;
        }
        self.emit_list();
        Ok(())
    }

    /// Remove a meeting with everything in its folder.
    pub fn delete(&self, id: &str) -> Result<bool> {
        if self
            .live
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|l| l.id == id)
        {
            anyhow::bail!("This meeting is still recording");
        }
        let Some(dir) = self.meeting_dir(id) else {
            return Ok(false);
        };
        self.update_pending(|p| p.retain(|x| x.meeting != id))?;
        std::fs::remove_dir_all(dir)?;
        self.emit_list();
        Ok(true)
    }

    // ---- pending chunk queue

    fn pending_path(&self) -> PathBuf {
        self.dir.join("pending.json")
    }

    pub fn pending(&self) -> Vec<Pending> {
        read_json(&self.pending_path()).unwrap_or_default()
    }

    pub(super) fn update_pending(&self, change: impl FnOnce(&mut Vec<Pending>)) -> Result<()> {
        let _guard = self.pending_lock.lock().unwrap();
        let mut list = self.pending();
        change(&mut list);
        std::fs::create_dir_all(&self.dir)?;
        write_json(&self.pending_path(), &list)
    }

    pub(super) fn enqueue(&self, meeting: &str, chunk_path: &Path) -> Result<()> {
        let chunk = chunk_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.update_pending(|p| {
            if !p.iter().any(|x| x.meeting == meeting && x.chunk == chunk) {
                p.push(Pending {
                    meeting: meeting.to_owned(),
                    chunk,
                });
            }
        })?;
        self.wake.notify_one();
        Ok(())
    }

    pub(super) fn chunk_transcript_path(&self, meeting: &str, chunk: &str) -> PathBuf {
        self.dir
            .join(meeting)
            .join("chunks")
            .join(chunk)
            .with_extension("json")
    }

    /// The transcripts of all chunks of a meeting, in order.
    pub(super) fn chunk_transcripts(&self, meeting: &str) -> Vec<Vec<Utterance>> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.dir.join(meeting).join("chunks"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        files
            .iter()
            .map(|p| read_json(p).unwrap_or_default())
            .collect()
    }
}
