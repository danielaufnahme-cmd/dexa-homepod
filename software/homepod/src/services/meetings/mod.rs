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

pub mod ask;
mod recording;
mod search;
mod service;
mod summary;
mod transcript;
mod wav;
mod worker;

pub use self::recording::*;
pub use self::search::*;
pub use self::service::*;
pub use self::summary::*;
pub use self::transcript::*;
pub use self::wav::*;
use self::worker::*;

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

pub fn spawn(st: Arc<ServiceState>, rt: &tokio::runtime::Handle) {
    // The default summary language (a Settings row): `Command::SetSummaryLanguage`, `Event::SummaryLanguage`.
    st.bus.emit(Event::SummaryLanguage {
        default: st.meetings.settings().summary_language,
    });
    let mut cmds = st.bus.subscribe_commands();
    let st_lang = st.clone();
    rt.spawn(async move {
        use crate::bus::Command;
        while let Ok(c) = cmds.recv().await {
            match c {
                Command::SetSummaryLanguage(l) => match st_lang.meetings.set_default_language(&l) {
                    Ok(s) => st_lang.bus.emit(Event::SummaryLanguage {
                        default: s.summary_language,
                    }),
                    Err(e) => st_lang.bus.emit(Event::Toast(e.to_string())),
                },
                Command::UiReady => st_lang.bus.emit(Event::SummaryLanguage {
                    default: st_lang.meetings.settings().summary_language,
                }),
                _ => {}
            }
        }
    });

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

#[cfg(test)]
mod tests;
