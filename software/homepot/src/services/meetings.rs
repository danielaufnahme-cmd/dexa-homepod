//! Meeting & conversation recorder + summarizer.
//!
//! A deliberate hand gesture (or the REC pill, or the web panel) starts a silent recording. The
//! microphone audio is written to disk in 45-second WAV chunks under
//! `<data_dir>/meetings/<id>/chunks/`. Each finished chunk is sent to Deepgram nova-3 in the
//! background (speaker labels kept), so most of the transcript exists before the meeting ends.
//! Chunks that cannot be sent (Wi-Fi down) wait in `<data_dir>/meetings/pending.json` and are sent
//! when the connection is back. On stop the transcript is assembled and Claude Sonnet 5.5 writes
//! a structured summary. Kept per meeting: `meta.json`, `transcript.txt`, `summary.json`,
//! `summary.md` and (unless the privacy setting removes them) the audio chunks.

use std::collections::BTreeMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bus::{Bus, Event, MeetingBrief, MeetingDetail};
use crate::services::vision::is_safe_file_name;
use crate::services::ServiceState;

pub const SAMPLE_RATE: u32 = 16_000;
pub const CHUNK_SECONDS: u32 = 45;
/// A forgotten recording stops by itself.
const MAX_RECORDING: Duration = Duration::from_secs(4 * 3600);
/// The most transcript text sent to Claude (about 35k tokens).
const MAX_TRANSCRIPT_CHARS: usize = 140_000;
const DEEPGRAM_URL: &str =
    "https://api.deepgram.com/v1/listen?model=nova-3&language=multi&diarize=true&smart_format=true&punctuate=true";

/// True while a meeting is being recorded. The wake word is paused meanwhile.
static RECORDING: AtomicBool = AtomicBool::new(false);

pub fn recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

// ------------------------------------------------------------------ WAV chunks

fn wav_header(data_bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&SAMPLE_RATE.to_le_bytes());
    h[28..32].copy_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    h
}

/// Make the header of a chunk match its real length (after a crash mid-chunk).
pub fn repair_wav(path: &Path) -> Result<u32> {
    let len = std::fs::metadata(path)?.len();
    anyhow::ensure!(len >= 44, "not a WAV chunk");
    let data = (len - 44) as u32 & !1;
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.write_all(&wav_header(data))?;
    Ok(data / 2)
}

pub fn chunk_name(index: u32) -> String {
    format!("chunk_{index:04}.wav")
}

/// Writes microphone samples to numbered WAV files, a new one every `chunk_samples`.
/// Samples go to disk as they come, so a crash loses at most a moment of audio.
pub struct ChunkWriter {
    dir: PathBuf,
    chunk_samples: usize,
    index: u32,
    file: Option<std::fs::File>,
    in_chunk: usize,
    total: u64,
}

impl ChunkWriter {
    pub fn new(dir: PathBuf, chunk_samples: usize) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            chunk_samples: chunk_samples.max(1),
            index: 0,
            file: None,
            in_chunk: 0,
            total: 0,
        })
    }

    pub fn total_samples(&self) -> u64 {
        self.total
    }

    fn close(&mut self) -> Result<Option<PathBuf>> {
        let Some(mut f) = self.file.take() else {
            return Ok(None);
        };
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.in_chunk as u32 * 2))?;
        f.sync_all().ok();
        self.in_chunk = 0;
        Ok(Some(self.dir.join(chunk_name(self.index))))
    }

    /// Add samples. Returns the chunks that were completed by them.
    pub fn push(&mut self, mut samples: &[i16]) -> Result<Vec<PathBuf>> {
        let mut closed = Vec::new();
        while !samples.is_empty() {
            if self.file.is_none() {
                self.index += 1;
                let mut f = std::fs::File::create(self.dir.join(chunk_name(self.index)))?;
                f.write_all(&wav_header(0))?;
                self.file = Some(f);
            }
            let take = samples.len().min(self.chunk_samples - self.in_chunk);
            let bytes: Vec<u8> = samples[..take]
                .iter()
                .flat_map(|s| s.to_le_bytes())
                .collect();
            self.file
                .as_mut()
                .expect("chunk file is open")
                .write_all(&bytes)?;
            self.in_chunk += take;
            self.total += take as u64;
            samples = &samples[take..];
            if self.in_chunk >= self.chunk_samples {
                closed.extend(self.close()?);
            }
        }
        Ok(closed)
    }

    /// Close the last, partly filled chunk.
    pub fn finish(&mut self) -> Result<Option<PathBuf>> {
        self.close()
    }
}

// ------------------------------------------------------------------ transcript

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Utterance {
    /// 1-based speaker number.
    pub speaker: u32,
    pub text: String,
}

/// Speaker-tagged utterances from a Deepgram answer (words grouped by speaker).
pub fn parse_deepgram(v: &Value) -> Vec<Utterance> {
    let alt = &v["results"]["channels"][0]["alternatives"][0];
    let mut out: Vec<Utterance> = Vec::new();
    for w in alt["words"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let word = w["punctuated_word"]
            .as_str()
            .or_else(|| w["word"].as_str())
            .unwrap_or("");
        if word.is_empty() {
            continue;
        }
        let speaker = w["speaker"].as_u64().unwrap_or(0) as u32 + 1;
        match out.last_mut() {
            Some(last) if last.speaker == speaker => {
                last.text.push(' ');
                last.text.push_str(word);
            }
            _ => out.push(Utterance {
                speaker,
                text: word.to_owned(),
            }),
        }
    }
    if out.is_empty() {
        if let Some(t) = alt["transcript"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            out.push(Utterance {
                speaker: 1,
                text: t.to_owned(),
            });
        }
    }
    out
}

/// "Speaker 1: …" lines; neighbours by the same speaker are joined.
pub fn assemble_transcript(chunks: &[Vec<Utterance>], names: &BTreeMap<String, String>) -> String {
    let mut lines: Vec<(u32, String)> = Vec::new();
    for u in chunks.iter().flatten() {
        match lines.last_mut() {
            Some((speaker, text)) if *speaker == u.speaker => {
                text.push(' ');
                text.push_str(&u.text);
            }
            _ => lines.push((u.speaker, u.text.clone())),
        }
    }
    lines
        .into_iter()
        .map(|(speaker, text)| {
            let label = format!("Speaker {speaker}");
            format!("{}: {text}", names.get(&label).unwrap_or(&label))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Replace a speaker label everywhere in `text`, whole labels only ("Speaker 1" is not "Speaker 10").
pub fn rename_in(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let before_ok = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let after_ok = after.chars().next().is_none_or(|c| !c.is_alphanumeric());
        out.push_str(&rest[..at]);
        out.push_str(if before_ok && after_ok { to } else { from });
        rest = after;
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------------ summary

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub title: String,
    pub language: String,
    pub key_points: Vec<String>,
    pub decisions: Vec<String>,
    pub action_items: Vec<String>,
}

const SUMMARY_SYSTEM: &str = "You summarize recorded meetings and conversations from a speaker-tagged transcript. \
Use only what was said; never invent names, numbers, dates or decisions. Speaker numbers restart about every \
45 seconds of audio, so the same person may appear under different numbers: rely on what is said, not on the number. \
Write in the main language of the conversation.";

/// "12:05" style time of a bookmark.
fn moment_clock(s: u64) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

fn summary_prompt(
    transcript: &str,
    participants: &[String],
    moments: &[u64],
    language: &str,
) -> String {
    let mut hint = if participants.is_empty() {
        String::new()
    } else {
        format!(
            "People seen by the camera during the meeting: {}.\n\n",
            participants.join(", ")
        )
    };
    if !moments.is_empty() {
        let times: Vec<String> = moments.iter().map(|&m| moment_clock(m)).collect();
        hint.push_str(&format!(
            "The user marked these moments (minutes:seconds from the start of the recording) as \"Important Moment\": {}. \
             List what was said or decided around each of these moments FIRST in key_points, each starting with \"★ \" and its time.\n\n",
            times.join(", ")
        ));
    }
    format!(
        "{hint}Transcript:\n{transcript}\n\nAnswer with ONE JSON object and nothing else:\n\
         {{\"title\": \"Short descriptive title\", \"language\": \"en|de|cs\", \"key_points\": [\"...\"], \
         \"decisions\": [\"...\"], \"action_items\": [\"...\"]}}\n\
         Use at most 8 key points. An action item names who does what (and by when, if said). \
         Use empty lists when there were no decisions or action items.\n\
         Write the summary in {lang}: the title, every key point, decision and action item, regardless of the spoken language.",
        lang = language_name(language)
    )
}

/// Read Claude's answer: the JSON object, with or without a code fence or words around it.
pub fn parse_summary(answer: &str) -> Result<Summary> {
    let (start, end) = (
        answer.find('{').context("no JSON in the answer")?,
        answer.rfind('}').context("no JSON in the answer")?,
    );
    anyhow::ensure!(end > start, "no JSON in the answer");
    let v: Value =
        serde_json::from_str(&answer[start..=end]).context("the summary is not valid JSON")?;
    let list = |key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };
    let title = v["title"].as_str().unwrap_or("").trim().to_owned();
    anyhow::ensure!(!title.is_empty(), "the summary has no title");
    Ok(Summary {
        title,
        language: v["language"].as_str().unwrap_or("").trim().to_lowercase(),
        key_points: list("key_points"),
        decisions: list("decisions"),
        action_items: list("action_items"),
    })
}

pub fn format_duration(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn summary_markdown(meta: &Meta, s: &Summary) -> String {
    let mut md = format!(
        "# {}\n\n- Date: {}\n- Duration: {}\n",
        s.title,
        meta.date,
        format_duration(meta.duration_s)
    );
    if !meta.participants.is_empty() {
        md.push_str(&format!(
            "- Participants: {}\n",
            meta.participants.join(", ")
        ));
    }
    for (heading, items) in [
        ("Key points", &s.key_points),
        ("Decisions", &s.decisions),
        ("Action items", &s.action_items),
    ] {
        md.push_str(&format!("\n## {heading}\n\n"));
        if items.is_empty() {
            md.push_str("None.\n");
        }
        for item in items {
            md.push_str(&format!(
                "- {}{item}\n",
                if heading == "Action items" {
                    "[ ] "
                } else {
                    ""
                }
            ));
        }
    }
    md
}

// ------------------------------------------------------------------ store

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

fn language_name(code: &str) -> &'static str {
    match code {
        "DE" => "German",
        "CS" => "Czech",
        "ES" => "Spanish",
        _ => "English",
    }
}

struct Live {
    id: String,
    started: Instant,
    stop: Arc<AtomicBool>,
}

pub struct MeetingService {
    bus: Bus,
    dir: PathBuf,
    settings_path: PathBuf,
    settings: Mutex<MeetingSettings>,
    live: Mutex<Option<Live>>,
    /// Bookmarks of the meeting that is recording now (seconds from its start).
    moments: Mutex<Vec<u64>>,
    /// Meetings whose summary is being written right now.
    summarizing: Mutex<Vec<String>>,
    pending_lock: Mutex<()>,
    wake: tokio::sync::Notify,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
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

    fn save_meta(&self, meta: &Meta) -> Result<()> {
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

    fn update_pending(&self, change: impl FnOnce(&mut Vec<Pending>)) -> Result<()> {
        let _guard = self.pending_lock.lock().unwrap();
        let mut list = self.pending();
        change(&mut list);
        std::fs::create_dir_all(&self.dir)?;
        write_json(&self.pending_path(), &list)
    }

    fn enqueue(&self, meeting: &str, chunk_path: &Path) -> Result<()> {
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

    fn chunk_transcript_path(&self, meeting: &str, chunk: &str) -> PathBuf {
        self.dir
            .join(meeting)
            .join("chunks")
            .join(chunk)
            .with_extension("json")
    }

    /// The transcripts of all chunks of a meeting, in order.
    fn chunk_transcripts(&self, meeting: &str) -> Vec<Vec<Utterance>> {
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

// ------------------------------------------------------------------ recording

fn new_id(now: chrono::DateTime<chrono::Local>) -> String {
    now.format("%Y%m%d-%H%M%S").to_string()
}

/// Start recording, or stop and summarize. Returns the new recording state.
pub fn toggle(st: &Arc<ServiceState>) -> Result<bool> {
    let live = st
        .meetings
        .live
        .lock()
        .unwrap()
        .as_ref()
        .map(|l| l.stop.clone());
    match live {
        Some(stop) => {
            stop.store(true, Ordering::Relaxed);
            Ok(false)
        }
        None => start(st).map(|_| true),
    }
}

fn start(st: &Arc<ServiceState>) -> Result<String> {
    let mic = crate::voice::mic_handle();
    let fake = std::env::var("HOMEPOT_FAKE_MIC").is_ok();
    anyhow::ensure!(
        mic.is_some() || fake,
        "No microphone: recording works on the device only"
    );

    let now = chrono::Local::now();
    let id = new_id(now);
    let dir = st.meetings.dir.join(&id);
    let mut writer = ChunkWriter::new(dir.join("chunks"), (SAMPLE_RATE * CHUNK_SECONDS) as usize)?;
    let mut meta = Meta {
        id: id.clone(),
        date: now.format("%Y-%m-%d %H:%M").to_string(),
        status: "recording".into(),
        ..Default::default()
    };
    meta.participants.extend(st.vision.recent_face_name());
    st.meetings.save_meta(&meta)?;

    let stop = Arc::new(AtomicBool::new(false));
    st.meetings.moments.lock().unwrap().clear();
    *st.meetings.live.lock().unwrap() = Some(Live {
        id: id.clone(),
        started: Instant::now(),
        stop: stop.clone(),
    });
    RECORDING.store(true, Ordering::Relaxed);
    st.meetings.emit_state();

    let st = st.clone();
    let started_id = id.clone();
    st.rt.clone().spawn(async move {
        let mut mic_rx = mic.map(|m| m.subscribe());
        let started = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        let silence = [0i16; 160];
        let mut failed = None;
        while !stop.load(Ordering::Relaxed) && started.elapsed() < MAX_RECORDING {
            let closed = tokio::select! {
                frame = async { match mic_rx.as_mut() { Some(rx) => rx.recv().await, None => std::future::pending().await } } => match frame {
                    Ok(frame) => writer.push(&frame[..]),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Ok(Vec::new()),
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = tick.tick() => {
                    st.meetings.emit_state();
                    // Who is in the room? (Face ID hints for the summary)
                    if let Some(name) = st.vision.recent_face_name().filter(|n| !meta.participants.contains(n)) {
                        meta.participants.push(name);
                        meta.moments = st.meetings.moments.lock().unwrap().clone();
                        let _ = st.meetings.save_meta(&meta);
                    }
                    // Test microphone: one second of silence per second.
                    if mic_rx.is_none() {
                        let mut all = Vec::new();
                        let mut result = Ok(());
                        for _ in 0..100 {
                            match writer.push(&silence) {
                                Ok(c) => all.extend(c),
                                Err(e) => { result = Err(e); break; }
                            }
                        }
                        result.map(|()| all)
                    } else {
                        Ok(Vec::new())
                    }
                }
            };
            match closed {
                Ok(chunks) => {
                    for chunk in chunks {
                        if let Err(e) = st.meetings.enqueue(&id, &chunk) {
                            tracing::warn!("meeting: queue failed: {e:#}");
                        }
                    }
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        if let Some(e) = failed {
            tracing::warn!("meeting: recording stopped, disk write failed: {e:#}");
            st.bus.emit(Event::Toast("Recording stopped: the disk could not be written".into()));
        }
        // Stop: flush the last chunk, then the worker finishes transcripts and the summary.
        match writer.finish() {
            Ok(Some(chunk)) => {
                let _ = st.meetings.enqueue(&id, &chunk);
            }
            Ok(None) => {}
            Err(e) => tracing::warn!("meeting: closing the last chunk failed: {e:#}"),
        }
        meta.duration_s = writer.total_samples() / SAMPLE_RATE as u64;
        meta.status = "stopped".into();
        meta.moments = st.meetings.moments.lock().unwrap().clone();
        let _ = st.meetings.save_meta(&meta);
        st.meetings.summarizing.lock().unwrap().push(id.clone());
        *st.meetings.live.lock().unwrap() = None;
        RECORDING.store(false, Ordering::Relaxed);
        st.meetings.emit_state();
        st.meetings.wake.notify_one();
    });
    Ok(started_id)
}

// ------------------------------------------------------------------ background worker

async fn deepgram(http: &reqwest::Client, key: &str, wav: Vec<u8>) -> Result<Vec<Utterance>> {
    let resp = http
        .post(DEEPGRAM_URL)
        .header("Authorization", format!("Token {key}"))
        .header("Content-Type", "audio/wav")
        .body(wav)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!(
            "Deepgram HTTP {status}: {}",
            resp.text()
                .await
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>()
        );
    }
    Ok(parse_deepgram(&resp.json::<Value>().await?))
}

/// A failure worth trying again later (no connection, server trouble), as opposed to a refusal.
fn is_retryable(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        c.downcast_ref::<reqwest::Error>()
            .is_some_and(|r| r.is_connect() || r.is_timeout() || r.is_request() || r.is_body())
    }) || {
        let m = e.to_string();
        m.contains("HTTP 5") || m.contains("HTTP 429")
    }
}

/// Transcribe one queued chunk. `Ok(false)` = try again later.
async fn transcribe_one(
    st: &Arc<ServiceState>,
    http: &reqwest::Client,
    item: &Pending,
) -> Result<bool> {
    let wav_path = st
        .meetings
        .dir
        .join(&item.meeting)
        .join("chunks")
        .join(&item.chunk);
    let out = st
        .meetings
        .chunk_transcript_path(&item.meeting, &item.chunk);
    let utterances = match tokio::fs::read(&wav_path).await {
        // Under a quarter of a second: nothing to hear.
        Ok(wav) if wav.len() < 44 + 8_000 => Vec::new(),
        Ok(wav) => match st
            .config
            .secret("DEEPGRAM_API_KEY")
            .filter(|k| !k.trim().is_empty())
        {
            Some(key) => match deepgram(http, key.trim(), wav).await {
                Ok(u) => u,
                Err(e) if is_retryable(&e) => {
                    tracing::info!(
                        "meeting: chunk {} waits for the connection ({e})",
                        item.chunk
                    );
                    return Ok(false);
                }
                Err(e) => {
                    tracing::warn!("meeting: chunk {} was refused: {e:#}", item.chunk);
                    Vec::new()
                }
            },
            None => {
                tracing::warn!(
                    "meeting: DEEPGRAM_API_KEY is not configured, chunk {} has no transcript",
                    item.chunk
                );
                Vec::new()
            }
        },
        // The audio is gone (meeting deleted): nothing to do.
        Err(_) => return Ok(true),
    };
    if out.parent().is_some_and(Path::is_dir) {
        write_json(&out, &utterances)?;
    }
    Ok(true)
}

/// Write `transcript.txt`, ask Claude for the summary and save it. `Ok(false)` = try again later.
async fn summarize(st: &Arc<ServiceState>, http: &reqwest::Client, id: &str) -> Result<bool> {
    let svc = &st.meetings;
    let Some(mut meta) = svc.meta(id) else {
        return Ok(true);
    };
    let dir = svc.dir.join(id);
    let transcript = assemble_transcript(&svc.chunk_transcripts(id), &meta.speakers);
    std::fs::write(dir.join("transcript.txt"), &transcript)?;

    let summary = if transcript.trim().is_empty() {
        Summary {
            title: format!("Recording {}", meta.date),
            key_points: vec!["No speech was transcribed.".into()],
            ..Default::default()
        }
    } else {
        let vcfg: crate::voice::VoiceConfig = st.config.section("voice");
        let text: String = transcript.chars().take(MAX_TRANSCRIPT_CHARS).collect();
        let default_language = svc.settings().summary_language;
        let answer = crate::voice::claude::simple_text(
            http,
            &st.config,
            &vcfg,
            SUMMARY_SYSTEM,
            &summary_prompt(
                &text,
                &meta.participants,
                &meta.moments,
                if meta.summary_language.is_empty() {
                    &default_language
                } else {
                    &meta.summary_language
                },
            ),
            1500,
        )
        .await;
        match answer.and_then(|a| parse_summary(&a)) {
            Ok(s) => s,
            Err(e) => {
                meta.summary_attempts += 1;
                svc.save_meta(&meta)?;
                if meta.summary_attempts < 3 || is_retryable(&e) {
                    tracing::warn!("meeting: summary failed, will try again: {e:#}");
                    return Ok(false);
                }
                tracing::warn!("meeting: summary failed for good: {e:#}");
                Summary {
                    title: format!("Meeting {}", meta.date),
                    key_points: vec![
                        "The summary could not be written. The transcript is saved.".into()
                    ],
                    ..Default::default()
                }
            }
        }
    };
    write_json(&dir.join("summary.json"), &summary)?;
    meta.title = summary.title.clone();
    meta.status = "done".into();
    std::fs::write(dir.join("summary.md"), summary_markdown(&meta, &summary))?;
    svc.save_meta(&meta)?;

    if svc.settings().delete_audio_after_summary {
        for entry in std::fs::read_dir(dir.join("chunks"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if entry.path().extension().is_some_and(|x| x == "wav") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    svc.summarizing.lock().unwrap().retain(|x| x != id);
    svc.emit_state();
    svc.emit_list();
    st.bus.emit(Event::WakeScreen);
    st.bus.emit(Event::MeetingSummaryReady {
        id: id.to_owned(),
        title: summary.title,
        duration_s: meta.duration_s,
    });
    Ok(true)
}

/// After a crash or power loss: close open chunks and queue what was never transcribed.
fn recover(svc: &MeetingService) {
    for mut meta in svc.all().into_iter().filter(|m| m.status != "done") {
        let chunks = svc.dir.join(&meta.id).join("chunks");
        let mut samples = 0u64;
        let mut wavs: Vec<PathBuf> = std::fs::read_dir(&chunks)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "wav"))
            .collect();
        wavs.sort();
        for wav in &wavs {
            samples += repair_wav(wav).unwrap_or(0) as u64;
            if !wav.with_extension("json").is_file() {
                let _ = svc.enqueue(&meta.id, wav);
            }
        }
        if meta.status == "recording" {
            meta.duration_s = samples / SAMPLE_RATE as u64;
            meta.status = "stopped".into();
            let _ = svc.save_meta(&meta);
        }
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // Connection back: try the waiting chunks right away.
    let mut rx = st.bus.subscribe();
    let st_ev = st.clone();
    rt.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Event::Offline(false)) => st_ev.meetings.wake.notify_one(),
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    rt.spawn(async move {
        let svc = &st.meetings;
        recover(svc);
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_default();
        loop {
            let mut waiting = false;
            // 1. Transcribe queued chunks, oldest first.
            for item in svc.pending() {
                match transcribe_one(&st, &http, &item).await {
                    Ok(true) => {
                        let _ = svc.update_pending(|p| p.retain(|x| x != &item));
                    }
                    Ok(false) => {
                        waiting = true;
                        break;
                    }
                    Err(e) => {
                        tracing::warn!("meeting: {e:#}");
                        waiting = true;
                        break;
                    }
                }
            }
            // 2. Summarize every stopped meeting whose chunks are all transcribed.
            let pending = svc.pending();
            for meta in svc.all().into_iter().filter(|m| m.status == "stopped") {
                if pending.iter().any(|p| p.meeting == meta.id) {
                    continue;
                }
                if !svc.summarizing.lock().unwrap().contains(&meta.id) {
                    svc.summarizing.lock().unwrap().push(meta.id.clone());
                    svc.emit_state();
                }
                match summarize(&st, &http, &meta.id).await {
                    Ok(true) => {}
                    Ok(false) => waiting = true,
                    Err(e) => {
                        tracing::warn!("meeting: summary could not be saved: {e:#}");
                        waiting = true;
                    }
                }
            }
            if waiting {
                // No connection: the pill goes back to normal; the work resumes later by itself.
                let stuck: Vec<String> = svc.summarizing.lock().unwrap().drain(..).collect();
                if !stuck.is_empty() {
                    svc.emit_state();
                    st.bus.emit(Event::Toast(
                        "Summary waits for the internet connection".into(),
                    ));
                }
            }
            let nap = if waiting {
                Duration::from_secs(30)
            } else {
                Duration::from_secs(3600)
            };
            let _ = tokio::time::timeout(nap, svc.wake.notified()).await;
        }
    });
}

// ------------------------------------------------------------------ search (voice tools)

const STOP_WORDS: [&str; 30] = [
    "the", "and", "what", "did", "say", "said", "about", "last", "week", "was", "were", "that",
    "this", "with", "from", "have", "has", "who", "when", "where", "how", "why", "meeting", "our",
    "you", "for", "der", "die", "das", "und",
];

fn search_words(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 && !STOP_WORDS.contains(w))
        .map(str::to_owned)
        .collect()
}

/// Text for Claude: the meetings that match `query` best, each with its summary and the transcript
/// lines around the matches.
pub fn search_text(svc: &MeetingService, query: &str, limit: usize) -> String {
    let words = search_words(query);
    if words.is_empty() {
        return "Give some words to search for (a name, a topic).".into();
    }
    let mut hits: Vec<(usize, String)> = Vec::new();
    for meta in svc.all().into_iter().filter(|m| m.status == "done") {
        let md = svc.summary_md(&meta.id);
        let transcript = svc.transcript(&meta.id);
        let lines: Vec<&str> = transcript.lines().collect();
        let count = |hay: &str| {
            let h = hay.to_lowercase();
            words.iter().filter(|w| h.contains(w.as_str())).count()
        };
        let score = 3 * count(&md) + lines.iter().map(|l| count(l)).sum::<usize>();
        if score == 0 {
            continue;
        }
        // The best matching transcript lines, each with the line before and after it.
        let mut ranked: Vec<(usize, usize)> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| (count(l), i))
            .filter(|(c, _)| *c > 0)
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut picked: Vec<usize> = ranked
            .iter()
            .take(4)
            .flat_map(|(_, i)| i.saturating_sub(1)..=(*i + 1).min(lines.len().saturating_sub(1)))
            .collect();
        picked.sort_unstable();
        picked.dedup();
        let quotes: String = picked
            .iter()
            .map(|i| lines[*i].chars().take(400).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        hits.push((
            score,
            format!(
                "=== Meeting {} (id {}) ===\n{}\nTranscript excerpts:\n{}\n",
                meta.date,
                meta.id,
                md.trim(),
                if quotes.is_empty() {
                    "(no matching lines)"
                } else {
                    &quotes
                }
            ),
        ));
    }
    if hits.is_empty() {
        return format!("No saved meeting mentions: {}.", words.join(", "));
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0));
    hits.into_iter()
        .take(limit.max(1))
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Text for Claude: the newest meeting summary (with the start of its transcript).
pub fn latest_text(svc: &MeetingService) -> String {
    match svc.all().into_iter().find(|m| m.status == "done") {
        Some(meta) => {
            let transcript: String = svc.transcript(&meta.id).chars().take(3000).collect();
            format!(
                "=== Latest meeting {} (id {}) ===\n{}\nTranscript (start):\n{}",
                meta.date,
                meta.id,
                svc.summary_md(&meta.id).trim(),
                transcript
            )
        }
        None => "There are no saved meeting summaries yet.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("homepot-meet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A finished meeting on disk, as the worker leaves it.
    fn save_done(svc: &MeetingService, id: &str, title: &str, transcript: &str, key_point: &str) {
        let meta = Meta {
            id: id.into(),
            date: "2026-12-01 10:00".into(),
            duration_s: 754,
            status: "done".into(),
            title: title.into(),
            ..Default::default()
        };
        svc.save_meta(&meta).unwrap();
        let s = Summary {
            title: title.into(),
            language: "en".into(),
            key_points: vec![key_point.into()],
            decisions: vec![],
            action_items: vec!["Speaker 1 sends the offer".into()],
        };
        let dir = svc.dir.join(id);
        write_json(&dir.join("summary.json"), &s).unwrap();
        std::fs::write(dir.join("summary.md"), summary_markdown(&meta, &s)).unwrap();
        std::fs::write(dir.join("transcript.txt"), transcript).unwrap();
    }

    #[test]
    fn audio_is_cut_into_45_second_wav_chunks() {
        let dir = temp("chunks");
        let per_chunk = (SAMPLE_RATE * CHUNK_SECONDS) as usize;
        assert_eq!(per_chunk, 720_000);
        let mut w = ChunkWriter::new(dir.clone(), per_chunk).unwrap();
        // 100 seconds in 10 ms frames, like the microphone delivers them.
        let frame = [1000i16; 160];
        let mut closed = Vec::new();
        for _ in 0..10_000 {
            closed.extend(w.push(&frame).unwrap());
        }
        assert_eq!(
            closed,
            [dir.join("chunk_0001.wav"), dir.join("chunk_0002.wav")]
        );
        // The open third chunk is already on disk (crash-safe), its header not yet final.
        assert_eq!(
            std::fs::metadata(dir.join("chunk_0003.wav")).unwrap().len(),
            44 + 160_000 * 2
        );
        assert_eq!(repair_wav(&dir.join("chunk_0003.wav")).unwrap(), 160_000);
        assert_eq!(w.finish().unwrap(), Some(dir.join("chunk_0003.wav")));
        assert_eq!(w.finish().unwrap(), None);
        assert_eq!(w.total_samples(), 1_600_000);

        let first = std::fs::read(dir.join("chunk_0001.wav")).unwrap();
        assert_eq!(first.len(), 44 + per_chunk * 2);
        assert_eq!(&first[..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(first[24..28].try_into().unwrap()),
            16_000
        );
        assert_eq!(
            u32::from_le_bytes(first[40..44].try_into().unwrap()) as usize,
            per_chunk * 2
        );
        assert_eq!(i16::from_le_bytes([first[44], first[45]]), 1000);
        let last = std::fs::read(dir.join("chunk_0003.wav")).unwrap();
        assert_eq!(
            u32::from_le_bytes(last[40..44].try_into().unwrap()),
            160_000 * 2
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_chunks_survive_a_restart_and_leave_the_queue_one_by_one() {
        let dir = temp("pending");
        let svc = MeetingService::new_in(Bus::new(), &dir);
        assert!(svc.pending().is_empty());
        svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0001.wav"))
            .unwrap();
        svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0002.wav"))
            .unwrap();
        svc.enqueue("20261208-100000", Path::new("/x/chunks/chunk_0002.wav"))
            .unwrap();

        // "Wi-Fi dropped, the device restarted": the queue is still there.
        let again = MeetingService::new_in(Bus::new(), &dir);
        let queue = again.pending();
        assert_eq!(queue.len(), 2);
        assert_eq!(
            queue[0],
            Pending {
                meeting: "20261208-100000".into(),
                chunk: "chunk_0001.wav".into()
            }
        );
        again
            .update_pending(|p| p.retain(|x| x != &queue[0]))
            .unwrap();
        assert_eq!(
            MeetingService::new_in(Bus::new(), &dir).pending(),
            [queue[1].clone()]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crash_recovery_queues_untranscribed_chunks() {
        let dir = temp("recover");
        let svc = MeetingService::new_in(Bus::new(), &dir);
        let id = "20261208-110000";
        svc.save_meta(&Meta {
            id: id.into(),
            status: "recording".into(),
            ..Default::default()
        })
        .unwrap();
        let mut w = ChunkWriter::new(svc.dir.join(id).join("chunks"), 16_000).unwrap();
        w.push(&vec![5i16; 16_000 + 8_000]).unwrap(); // one full chunk, half of the next, then "power loss"
        drop(w);
        write_json(
            &svc.chunk_transcript_path(id, "chunk_0001.wav"),
            &vec![Utterance {
                speaker: 1,
                text: "Hi".into(),
            }],
        )
        .unwrap();

        recover(&svc);
        assert_eq!(
            svc.pending(),
            [Pending {
                meeting: id.into(),
                chunk: "chunk_0002.wav".into()
            }]
        );
        let meta = svc.meta(id).unwrap();
        assert_eq!((meta.status.as_str(), meta.duration_s), ("stopped", 1));
        let fixed = std::fs::read(svc.dir.join(id).join("chunks").join("chunk_0002.wav")).unwrap();
        assert_eq!(
            u32::from_le_bytes(fixed[40..44].try_into().unwrap()),
            16_000
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deepgram_words_become_speaker_lines() {
        let word =
            |w: &str, s: u64| json!({"word": w.to_lowercase(), "punctuated_word": w, "speaker": s});
        let v = json!({"results": {"channels": [{"alternatives": [{"transcript": "x", "words": [
            word("Hello", 0), word("there.", 0), word("Hi!", 1), word("The", 0), word("deadline", 0), word("is", 0), word("Friday.", 0)
        ]}]}]}});
        let first = parse_deepgram(&v);
        assert_eq!(first.len(), 3);
        assert_eq!(
            first[1],
            Utterance {
                speaker: 2,
                text: "Hi!".into()
            }
        );
        let second = vec![Utterance {
            speaker: 1,
            text: "Agreed.".into(),
        }];
        let names = BTreeMap::from([("Speaker 2".to_string(), "Dad".to_string())]);
        assert_eq!(
            assemble_transcript(&[first, second], &names),
            "Speaker 1: Hello there.\nDad: Hi!\nSpeaker 1: The deadline is Friday. Agreed."
        );
        // No word list: the plain transcript is used. Nothing at all: empty.
        let plain =
            json!({"results": {"channels": [{"alternatives": [{"transcript": "Just text"}]}]}});
        assert_eq!(
            parse_deepgram(&plain),
            [Utterance {
                speaker: 1,
                text: "Just text".into()
            }]
        );
        assert!(parse_deepgram(&json!({})).is_empty());
    }

    #[test]
    fn claude_summaries_are_parsed_plain_fenced_or_wrapped() {
        let json = r#"{"title": "Roof repair plan", "language": "EN", "key_points": ["Leak above the kitchen", "  "],
                       "decisions": ["Hire Novak"], "action_items": ["Dad calls Novak by Friday"]}"#;
        let plain = parse_summary(json).unwrap();
        assert_eq!(plain.title, "Roof repair plan");
        assert_eq!(plain.language, "en");
        assert_eq!(plain.key_points, ["Leak above the kitchen"]);
        assert_eq!(plain.action_items, ["Dad calls Novak by Friday"]);
        assert_eq!(
            parse_summary(&format!("```json\n{json}\n```")).unwrap(),
            plain
        );
        assert_eq!(
            parse_summary(&format!("Here is the summary:\n{json}\nHope it helps.")).unwrap(),
            plain
        );
        // Missing lists are empty; no title or no JSON is an error.
        assert!(parse_summary(r#"{"title": "T"}"#)
            .unwrap()
            .decisions
            .is_empty());
        assert!(parse_summary(r#"{"key_points": []}"#).is_err());
        assert!(parse_summary("I could not read the transcript.").is_err());
        assert!(parse_summary("{broken").is_err());

        let meta = Meta {
            date: "2026-12-08 14:03".into(),
            duration_s: 3725,
            participants: vec!["Daniel".into()],
            ..Default::default()
        };
        let md = summary_markdown(&meta, &plain);
        assert!(md.starts_with("# Roof repair plan\n\n- Date: 2026-12-08 14:03\n- Duration: 1:02:05\n- Participants: Daniel\n"));
        assert!(md.contains("## Action items\n\n- [ ] Dad calls Novak by Friday\n"));
        assert_eq!(format_duration(252), "4:12");
    }

    #[test]
    fn speakers_are_renamed_in_transcript_and_summary() {
        assert_eq!(
            rename_in(
                "Speaker 1: hi\nSpeaker 10: yo\nSpeaker 1 agreed",
                "Speaker 1",
                "Dad"
            ),
            "Dad: hi\nSpeaker 10: yo\nDad agreed"
        );
        assert_eq!(rename_in("abc", "", "x"), "abc");

        let dir = temp("rename");
        let svc = MeetingService::new_in(Bus::new(), &dir);
        let id = "20261201-100000";
        save_done(
            &svc,
            id,
            "Offer",
            "Speaker 1: I will send the offer.\nSpeaker 2: Good.",
            "Speaker 1 prepares the offer",
        );
        svc.rename_speaker(id, "Speaker 1", "Dad").unwrap();
        assert_eq!(
            svc.transcript(id),
            "Dad: I will send the offer.\nSpeaker 2: Good."
        );
        let d = svc.detail(id).unwrap();
        assert_eq!(d.key_points, ["Dad prepares the offer"]);
        assert_eq!(d.action_items, ["Dad sends the offer"]);
        assert!(svc.summary_md(id).contains("- Dad prepares the offer"));
        // Renaming again keeps the link to the original label.
        svc.rename_speaker(id, "Dad", "Father \"Jan\"").unwrap();
        assert_eq!(
            svc.meta(id)
                .unwrap()
                .speakers
                .get("Speaker 1")
                .map(String::as_str),
            Some("Father \"Jan\"")
        );
        assert!(svc.summary(id).is_some(), "summary.json stays valid JSON");
        assert!(svc.rename_speaker(id, "Speaker 9", "X").is_err());
        assert!(svc.rename_speaker(id, "Speaker 2", "a:b").is_err());
        assert!(svc.rename_speaker("../state", "a", "b").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn meetings_are_listed_searched_and_deleted() {
        let dir = temp("search");
        let svc = MeetingService::new_in(Bus::new(), &dir);
        assert_eq!(
            latest_text(&svc),
            "There are no saved meeting summaries yet."
        );
        save_done(&svc, "20261201-100000", "Roof repair", "Speaker 1: The roof leaks.\nDad: The deadline for the offer is Friday.\nSpeaker 1: Fine.", "Roof leaks above the kitchen");
        save_done(
            &svc,
            "20261205-090000",
            "Holiday plans",
            "Speaker 1: Let us go to Brno in July.",
            "Trip to Brno",
        );
        svc.save_meta(&Meta {
            id: "20261207-080000".into(),
            status: "stopped".into(),
            ..Default::default()
        })
        .unwrap();

        // Newest first, unfinished ones are not listed; the filter needs every word.
        assert_eq!(
            svc.list("")
                .iter()
                .map(|m| m.title.as_str())
                .collect::<Vec<_>>(),
            ["Holiday plans", "Roof repair"]
        );
        assert_eq!(svc.list("DEADLINE friday")[0].id, "20261201-100000");
        assert!(svc.list("deadline brno").is_empty());
        assert_eq!(svc.list("")[0].duration_s, 754);

        // The voice tool: "What did my father say about the deadline last week?"
        let found = search_text(&svc, "What did Dad say about the deadline last week?", 3);
        assert!(
            found.contains("id 20261201-100000") && !found.contains("Holiday plans"),
            "{found}"
        );
        assert!(found.contains("Dad: The deadline for the offer is Friday."));
        assert!(
            found.contains("Speaker 1: The roof leaks."),
            "the line before the match gives context"
        );
        assert!(search_text(&svc, "budget", 3).starts_with("No saved meeting mentions"));
        assert!(search_text(&svc, "what did the", 3).starts_with("Give some words"));
        assert!(
            latest_text(&svc).contains("Holiday plans")
                && latest_text(&svc).contains("Brno in July")
        );

        // Delete: only real meetings, never a path outside the folder.
        std::fs::create_dir_all(dir.join("state")).unwrap();
        assert!(!svc.delete("../state").unwrap());
        assert!(!svc.delete("pending.json").unwrap());
        assert!(dir.join("state").is_dir());
        assert!(svc.delete("20261205-090000").unwrap());
        assert!(!svc.delete("20261205-090000").unwrap());
        assert_eq!(svc.list("").len(), 1);
        assert!(svc.detail("20261205-090000").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn privacy_setting_is_saved() {
        let dir = temp("settings");
        let svc = MeetingService::new_in(Bus::new(), &dir);
        assert!(!svc.settings().delete_audio_after_summary);
        svc.set_delete_audio(true).unwrap();
        assert!(
            MeetingService::new_in(Bus::new(), &dir)
                .settings()
                .delete_audio_after_summary
        );
        assert_eq!(svc.state(), (false, false, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn summary_language_is_asked_for_whatever_was_spoken() {
        for (code, name) in [
            ("EN", "English"),
            ("DE", "German"),
            ("CS", "Czech"),
            ("ES", "Spanish"),
        ] {
            let p = summary_prompt("Hallo zusammen", &[], &[], code);
            assert!(
                p.contains(&format!("Write the summary in {name}")),
                "{code}"
            );
            assert!(p.contains("regardless of the spoken language"));
        }
        assert_eq!(normalize_language("Deutsch"), Some("DE"));
        assert_eq!(normalize_language(" es "), Some("ES"));
        assert_eq!(normalize_language("fr"), None);
        assert_eq!(MeetingSettings::default().summary_language, "EN");
    }
}
