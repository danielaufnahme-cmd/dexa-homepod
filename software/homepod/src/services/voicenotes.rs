//! "Idea: ..." / "Note: ..." by voice becomes a clean Markdown entry in the PC's inbox folder.
//!
//! The entry goes through the PC link (`ToPc::VoiceNote`). While the PC is off it waits in
//! `<data_dir>/notes/outbox/` and is sent when the link is back (checked every 15 s); what was delivered moves to
//! `notes/sent/`. Nothing is ever deleted.
//!
//! Also here: `trim_silence`, a dead-air trimmer for recorded audio (long pauses become short ones, short pauses stay).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};

use crate::services::{link, ServiceState};

const MAX_NOTE_CHARS: usize = 4000;

/// "idea" or "note" (anything else is a note).
pub fn clean_kind(kind: &str) -> &'static str {
    if kind.trim().eq_ignore_ascii_case("idea") {
        "idea"
    } else {
        "note"
    }
}

/// Markdown for the PC inbox: a heading with the time, then the text. Spoken text is data: control
/// characters go, and a leading `#`, `>` or list marker is escaped so the note cannot fake structure.
pub fn to_markdown(kind: &str, text: &str, now: DateTime<Local>) -> Option<String> {
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c == '\n' || c == '\t' {
                c
            } else if c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned.trim().chars().take(MAX_NOTE_CHARS).collect();
    if cleaned.is_empty() {
        return None;
    }
    let body: Vec<String> = cleaned
        .lines()
        .map(|l| {
            let t = l.trim();
            if t.starts_with(['#', '>', '-', '*', '+']) || t.starts_with("```") {
                format!("\\{t}")
            } else {
                t.to_owned()
            }
        })
        .collect();
    let title = if clean_kind(kind) == "idea" {
        "Idea"
    } else {
        "Note"
    };
    Some(format!(
        "# {title} - {}\n\n{}\n",
        now.format("%Y-%m-%d %H:%M"),
        body.join("\n")
    ))
}

pub struct VoiceNotes {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl VoiceNotes {
    pub fn new_in(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("notes"),
            lock: Mutex::new(()),
        }
    }

    fn outbox(&self) -> PathBuf {
        self.dir.join("outbox")
    }
    fn sent(&self) -> PathBuf {
        self.dir.join("sent")
    }

    /// Queue a note. Returns the file name.
    pub fn queue(&self, kind: &str, text: &str, now: DateTime<Local>) -> Result<String> {
        let md = to_markdown(kind, text, now).context("There is nothing to save")?;
        let _g = self.lock.lock().unwrap();
        std::fs::create_dir_all(self.outbox())?;
        let mut n = 0;
        let name = loop {
            // the counter keeps notes of the same second in the order they were spoken
            let name = format!(
                "{}-{n:02}-{}.md",
                now.format("%Y%m%d-%H%M%S"),
                clean_kind(kind)
            );
            if !self.outbox().join(&name).exists() && !self.sent().join(&name).exists() {
                break name;
            }
            n += 1;
        };
        std::fs::write(self.outbox().join(&name), md)?;
        Ok(name)
    }

    pub fn pending(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.outbox())
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.ends_with(".md"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    pub fn sent_count(&self) -> usize {
        std::fs::read_dir(self.sent())
            .map(|d| d.flatten().count())
            .unwrap_or(0)
    }

    /// Hand every waiting note to `deliver`; the ones it accepts move to `sent/`. Stops at the first refusal
    /// (the PC went away), so the order is kept. Returns how many were delivered.
    pub fn flush(&self, mut deliver: impl FnMut(&str) -> Result<(), String>) -> usize {
        let _g = self.lock.lock().unwrap();
        let mut done = 0;
        for name in self.pending() {
            let path = self.outbox().join(&name);
            let Ok(md) = std::fs::read_to_string(&path) else {
                continue;
            };
            if deliver(&md).is_err() {
                break;
            }
            let _ = std::fs::create_dir_all(self.sent());
            if std::fs::rename(&path, self.sent().join(&name)).is_ok() {
                done += 1;
            }
        }
        done
    }

    /// Try to deliver through the PC link right now.
    pub fn flush_to_link(&self) -> usize {
        match link::hub().filter(|h| h.enabled() && h.connected()) {
            Some(h) => self.flush(|md| h.send_voice_note(md)),
            None => 0,
        }
    }

    pub fn status_json(&self) -> serde_json::Value {
        let hub = link::hub().filter(|h| h.enabled());
        serde_json::json!({
            "waiting": self.pending().len(),
            "delivered": self.sent_count(),
            "link_on": hub.is_some(),
            "pc_connected": hub.as_ref().is_some_and(|h| h.connected()),
        })
    }
}

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if !st.daily.notes.pending().is_empty() {
                let n = st.daily.notes.flush_to_link();
                if n > 0 {
                    st.bus.emit(crate::bus::Event::Toast(format!(
                        "{n} note{} sent to your PC",
                        if n == 1 { "" } else { "s" }
                    )));
                }
            }
        }
    });
}

// ------------------------------------------------------------------ dead-air trimmer

/// Remove dead air from 16-bit mono audio. Stretches quieter than `threshold_db` (dBFS, e.g. -45) that last at
/// least `min_gap_ms` are cut down to `keep_ms` (half kept from each side, so the sound fades naturally);
/// shorter pauses are left alone, and so is everything that is not quiet. Silence at the start and the end shrinks to
/// at most `keep_ms / 2`.
pub fn trim_silence(
    samples: &[i16],
    sample_rate: u32,
    threshold_db: f32,
    min_gap_ms: u32,
    keep_ms: u32,
) -> Vec<i16> {
    if samples.is_empty() || sample_rate == 0 {
        return samples.to_vec();
    }
    let win = ((sample_rate as usize * 10) / 1000).max(1); // 10 ms windows
    let thr = 32768.0 * 10f32.powf(threshold_db / 20.0);
    let windows: Vec<(usize, usize, bool)> = samples
        .chunks(win)
        .scan(0usize, |pos, w| {
            let start = *pos;
            *pos += w.len();
            let rms = (w.iter().map(|&s| (s as f64) * (s as f64)).sum::<f64>() / w.len() as f64)
                .sqrt() as f32;
            Some((start, start + w.len(), rms < thr))
        })
        .collect();
    let min_gap = (sample_rate as usize * min_gap_ms as usize) / 1000;
    let keep = (sample_rate as usize * keep_ms as usize) / 1000;
    let half = keep / 2;
    let mut out: Vec<i16> = Vec::with_capacity(samples.len());
    let mut i = 0;
    while i < windows.len() {
        if !windows[i].2 {
            out.extend_from_slice(&samples[windows[i].0..windows[i].1]);
            i += 1;
            continue;
        }
        let mut j = i;
        while j < windows.len() && windows[j].2 {
            j += 1;
        }
        let (s, e) = (windows[i].0, windows[j - 1].1);
        let at_start = i == 0;
        let at_end = j == windows.len();
        let long = (e - s) >= min_gap.max(1) || at_start || at_end;
        if !long || (e - s) <= keep {
            out.extend_from_slice(&samples[s..e]);
        } else if at_start {
            out.extend_from_slice(&samples[e - half.min(e - s)..e]);
        } else if at_end {
            out.extend_from_slice(&samples[s..s + half.min(e - s)]);
        } else {
            out.extend_from_slice(&samples[s..s + half]);
            out.extend_from_slice(&samples[e - (keep - half)..e]);
        }
        i = j;
    }
    out
}

/// Defaults for spoken recordings: quieter than -45 dBFS for 700 ms or more becomes 300 ms.
pub const TRIM_THRESHOLD_DB: f32 = -45.0;
pub const TRIM_MIN_GAP_MS: u32 = 700;
pub const TRIM_KEEP_MS: u32 = 300;

fn wav_bytes(samples: &[i16], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + samples.len() * 2);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&s.to_le_bytes());
    }
    v
}

/// Samples and rate of a 16-bit mono PCM WAV file.
pub fn read_wav(bytes: &[u8]) -> Result<(Vec<i16>, u32)> {
    anyhow::ensure!(
        bytes.len() >= 44 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE",
        "not a WAV file"
    );
    let (mut pos, mut rate, mut ok) = (12usize, 0u32, false);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            let fmt = u16::from_le_bytes(bytes[body..body + 2].try_into().unwrap());
            let ch = u16::from_le_bytes(bytes[body + 2..body + 4].try_into().unwrap());
            rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
            let bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
            ok = fmt == 1 && ch == 1 && bits == 16;
        } else if id == b"data" {
            anyhow::ensure!(
                ok && rate > 0,
                "only 16-bit mono PCM WAV files are supported"
            );
            let end = (body + len).min(bytes.len());
            let samples = bytes[body..end]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b))
                .collect();
            return Ok((samples, rate));
        }
        pos = body + len + (len & 1);
    }
    anyhow::bail!("no audio data in the WAV file")
}

/// Trim a recorded WAV (16-bit mono PCM) and keep the result in `<data_dir>/notes/audio/`.
/// Returns (seconds before, seconds after, path). The upload is never written as it came.
pub fn save_trimmed_wav(data_dir: &Path, name: &str, wav: &[u8]) -> Result<(f32, f32, PathBuf)> {
    let (samples, rate) = read_wav(wav)?;
    let path = save_trimmed_recording(data_dir, name, &samples, rate)?;
    let after = (std::fs::metadata(&path)?.len().saturating_sub(44) / 2) as f32 / rate as f32;
    Ok((samples.len() as f32 / rate as f32, after, path))
}

/// Trim `samples` and save them as a WAV in `<data_dir>/notes/audio/`.
pub fn save_trimmed_recording(
    data_dir: &Path,
    name: &str,
    samples: &[i16],
    rate: u32,
) -> Result<PathBuf> {
    let safe: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(60)
        .collect();
    anyhow::ensure!(!safe.is_empty(), "bad file name");
    let dir = data_dir.join("notes").join("audio");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{safe}.wav"));
    let trimmed = trim_silence(
        samples,
        rate,
        TRIM_THRESHOLD_DB,
        TRIM_MIN_GAP_MS,
        TRIM_KEEP_MS,
    );
    std::fs::write(&path, wav_bytes(&trimmed, rate))?;
    Ok(path)
}

#[cfg(test)]
mod tests;
